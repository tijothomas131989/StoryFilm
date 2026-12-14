//! The whole film job, end to end, with fake adapters.
//!
//! Set STORYFILM_TEST_OUTPUT to a folder to also save, for each language,
//! the shot script, the job log and a storyboard picture (PNG).

use std::path::PathBuf;

use storyfilm_adapter_fake::{
    FakeOptions, FakeWorld, MemoryStore, contact_sheet, fake_ports, png, samples,
};
use storyfilm_application::job::{FilmSummary, keys};
use storyfilm_application::picture_film;
use storyfilm_application::{
    JobError, JobEvent, JobOutcome, JobQueue, ProjectStore, StopSignal, run_job,
};
use storyfilm_domain::{Language, Project, Source, Step, VideoSettings};

/// Small frames keep the tests fast; the logic is the same as 720p.
const SMALL: VideoSettings = VideoSettings {
    width: 64,
    height: 36,
    fps: 10,
};

fn new_project(store: &mut MemoryStore, id: &str, language: Language, text: &str) {
    let mut p = Project::new(
        id,
        samples::title(language),
        language,
        Source::PastedText { text: text.into() },
    );
    p.video = SMALL;
    store.save_project(&p).unwrap();
}

fn sample_project(store: &mut MemoryStore, id: &str, language: Language) {
    new_project(store, id, language, samples::chapter(language));
}

/// Runs the job and returns its outcome and every event.
fn run(
    id: &str,
    store: &mut MemoryStore,
    world: &FakeWorld,
    options: FakeOptions,
    stop: &StopSignal,
    mut on_event: impl FnMut(&JobEvent),
) -> (Result<JobOutcome, JobError>, Vec<JobEvent>) {
    let mut ports = fake_ports(world, options);
    let mut events = Vec::new();
    let result = run_job(id, &mut ports, store, stop, &mut |e| {
        on_event(&e);
        events.push(e);
    });
    (result, events)
}

fn film_bytes(store: &MemoryStore, id: &str) -> Vec<u8> {
    let summary: FilmSummary =
        serde_json::from_slice(&store.get(id, keys::FILM_SUMMARY).unwrap().unwrap()).unwrap();
    store.get(id, &summary.file).unwrap().unwrap()
}

/// One clean run, start to finish, for comparing with resumed runs.
fn reference_film(language: Language) -> Vec<u8> {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "ref", language);
    let (result, _) = run(
        "ref",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    assert!(matches!(result, Ok(JobOutcome::Finished(_))), "{result:?}");
    film_bytes(&store, "ref")
}

fn started_steps(events: &[JobEvent]) -> Vec<Step> {
    events
        .iter()
        .filter_map(|e| match e {
            JobEvent::Started(s) => Some(*s),
            _ => None,
        })
        .collect()
}

fn skipped_steps(events: &[JobEvent]) -> Vec<Step> {
    events
        .iter()
        .filter_map(|e| match e {
            JobEvent::Skipped(s) => Some(*s),
            _ => None,
        })
        .collect()
}

#[test]
fn full_run_makes_a_film_in_every_language() {
    for language in Language::ALL {
        let mut store = MemoryStore::new();
        let world = FakeWorld::new();
        sample_project(&mut store, "p1", language);
        let (result, events) = run(
            "p1",
            &mut store,
            &world,
            FakeOptions::default(),
            &StopSignal::new(),
            |_| {},
        );

        let Ok(JobOutcome::Finished(summary)) = result else {
            panic!("{language:?}: {result:?}");
        };
        // 6 sentences in each sample: 6 shots.
        assert_eq!(summary.shots, 6, "{language:?}");
        assert!(summary.duration_ms > 6 * 2_000 && summary.duration_ms <= 60_000);
        assert_eq!(summary.frames, SMALL.frames_for_shots(&store, "p1"));
        // Every step ran once, in order.
        assert_eq!(started_steps(&events), Step::ALL.to_vec());
        // Narration is in the chosen language.
        assert_eq!(world.count(&format!("voice.speak {}", language.code())), 6);
        // Never two models in memory, and none left loaded.
        assert_eq!(world.max_loaded(), 1, "{:?}", world.calls());
        assert!(world.loaded_now().is_empty());
        // Voice before pictures.
        let calls = world.calls();
        let first_paint = calls
            .iter()
            .position(|c| c.starts_with("image.paint"))
            .unwrap();
        let last_voice = calls
            .iter()
            .rposition(|c| c.starts_with("voice.speak"))
            .unwrap();
        assert!(last_voice < first_paint);
        assert!(store.load_project("p1").unwrap().unwrap().is_finished());
        save_outputs(language, &store, &events);
    }
}

/// Small helper so the test above reads clearly.
trait FramesForShots {
    fn frames_for_shots(&self, store: &MemoryStore, id: &str) -> u32;
}

impl FramesForShots for VideoSettings {
    fn frames_for_shots(&self, store: &MemoryStore, id: &str) -> u32 {
        let timing: storyfilm_application::job::Timing =
            serde_json::from_slice(&store.get(id, keys::TIMING).unwrap().unwrap()).unwrap();
        timing.shot_ms.iter().map(|&ms| self.frames_for(ms)).sum()
    }
}

#[test]
fn stopped_job_resumes_where_it_left_off() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "p1", Language::Malayalam);

    // First run: stop after the second picture is painted.
    let stop = StopSignal::new();
    let world1 = FakeWorld::new();
    let stopper = stop.clone();
    let (result, events) = run(
        "p1",
        &mut store,
        &world1,
        FakeOptions::default(),
        &stop,
        |e| {
            if *e
                == (JobEvent::Progress {
                    step: Step::PaintImages,
                    done: 2,
                    total: 6,
                })
            {
                stopper.request();
            }
        },
    );
    assert!(
        matches!(
            result,
            Ok(JobOutcome::Stopped {
                at: Step::PaintImages
            })
        ),
        "{result:?}"
    );
    assert_eq!(events.last(), Some(&JobEvent::Stopped(Step::PaintImages)));
    assert!(world1.loaded_now().is_empty(), "model memory freed on stop");
    let saved = store.load_project("p1").unwrap().unwrap();
    assert!(saved.progress.is_done(Step::Narrate));
    assert!(!saved.progress.is_done(Step::PaintImages));
    assert_eq!(saved.progress.shots_done(Step::PaintImages), 2);

    // Second run, like after an app restart: new adapters, same store.
    stop.reset();
    let world2 = FakeWorld::new();
    let (result, events) = run(
        "p1",
        &mut store,
        &world2,
        FakeOptions::default(),
        &stop,
        |_| {},
    );
    assert!(matches!(result, Ok(JobOutcome::Finished(_))), "{result:?}");
    assert_eq!(skipped_steps(&events), Step::ALL[..6].to_vec());
    assert_eq!(world2.count("language.generate"), 0, "no step redone");
    assert_eq!(world2.count("voice.speak"), 0);
    assert_eq!(
        world2.count("image.paint"),
        4,
        "only the 4 missing pictures"
    );
    assert!(world2.count("image.paint 1") == 0 && world2.count("image.paint 2") == 0);

    // Same film as one uninterrupted run.
    assert_eq!(
        film_bytes(&store, "p1"),
        reference_film(Language::Malayalam)
    );
}

#[test]
fn stop_in_the_middle_of_rendering_a_shot() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "p1", Language::Hindi);
    let stop = StopSignal::new();
    let options = FakeOptions {
        stop_while_rendering: Some((3, 5, stop.clone())),
        ..FakeOptions::default()
    };
    let (result, _) = run("p1", &mut store, &FakeWorld::new(), options, &stop, |_| {});
    assert!(
        matches!(
            result,
            Ok(JobOutcome::Stopped {
                at: Step::RenderClips
            })
        ),
        "{result:?}"
    );
    let saved = store.load_project("p1").unwrap().unwrap();
    assert_eq!(
        saved.progress.shots_done(Step::RenderClips),
        2,
        "half shot 3 thrown away"
    );
    assert!(!store.keys("p1").contains(&keys::clip(3)));

    stop.reset();
    let world = FakeWorld::new();
    let (result, _) = run(
        "p1",
        &mut store,
        &world,
        FakeOptions::default(),
        &stop,
        |_| {},
    );
    assert!(matches!(result, Ok(JobOutcome::Finished(_))), "{result:?}");
    assert_eq!(world.count("render.shot"), 4, "shots 3 to 6");
    assert_eq!(film_bytes(&store, "p1"), reference_film(Language::Hindi));
}

#[test]
fn crash_then_resume() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "p1", Language::English);
    let stop = StopSignal::new();
    let options = FakeOptions {
        fail_paint_on_shot: Some(3),
        ..FakeOptions::default()
    };
    let world = FakeWorld::new();
    let (result, events) = run("p1", &mut store, &world, options, &stop, |_| {});
    match result {
        Err(JobError::Port {
            step: Step::PaintImages,
            source,
        }) => {
            assert!(source.message.contains("shot 3"));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        events.last(),
        Some(JobEvent::Failed {
            step: Step::PaintImages,
            ..
        })
    ));
    assert!(world.loaded_now().is_empty(), "model memory freed on error");

    let world = FakeWorld::new();
    let (result, _) = run(
        "p1",
        &mut store,
        &world,
        FakeOptions::default(),
        &stop,
        |_| {},
    );
    assert!(matches!(result, Ok(JobOutcome::Finished(_))), "{result:?}");
    assert_eq!(world.count("image.paint"), 4);
    assert_eq!(film_bytes(&store, "p1"), reference_film(Language::English));
}

#[test]
fn wrong_director_answer_is_sent_back_and_fixed() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "p1", Language::English);
    let world = FakeWorld::new();
    let options = FakeOptions {
        bad_director_answers: 1,
        ..FakeOptions::default()
    };
    let (result, events) = run(
        "p1",
        &mut store,
        &world,
        options,
        &StopSignal::new(),
        |_| {},
    );
    assert!(matches!(result, Ok(JobOutcome::Finished(_))), "{result:?}");
    let retry = events
        .iter()
        .find_map(|e| match e {
            JobEvent::Retrying {
                step: Step::DirectShots,
                attempt: 2,
                problems,
            } => Some(problems),
            _ => None,
        })
        .expect("a retry event");
    assert!(
        retry.contains("shots[0].camera.move") && retry.contains("crash_zoom"),
        "{retry}"
    );
    assert_eq!(world.count("language.generate director"), 2);
}

#[test]
fn director_that_never_learns_fails_after_three_tries() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "p1", Language::English);
    let world = FakeWorld::new();
    let options = FakeOptions {
        bad_director_answers: 10,
        ..FakeOptions::default()
    };
    let (result, _) = run(
        "p1",
        &mut store,
        &world,
        options,
        &StopSignal::new(),
        |_| {},
    );
    match result {
        Err(JobError::BadModelOutput {
            step: Step::DirectShots,
            attempts: 3,
            issues,
        }) => {
            assert!(
                issues.iter().any(|i| i.message.contains("moon_base")),
                "{issues:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(world.count("language.generate director"), 3);
}

#[test]
fn chapter_too_long_for_one_minute_is_refused() {
    let mut store = MemoryStore::new();
    let long_sentence =
        "The rain fell on the long red road and nobody came home for a very long time that night. ";
    new_project(
        &mut store,
        "p1",
        Language::English,
        &long_sentence.repeat(12),
    );
    let (result, _) = run(
        "p1",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    assert!(
        matches!(result, Err(JobError::TooLong { ms }) if ms > 60_000),
        "{result:?}"
    );
}

#[test]
fn empty_text_and_pdf_give_clear_errors() {
    let mut store = MemoryStore::new();
    new_project(&mut store, "empty", Language::English, "   \n ");
    let (result, _) = run(
        "empty",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    assert!(matches!(result, Err(JobError::EmptyText)), "{result:?}");

    let mut p = Project::new(
        "pdf",
        "PDF",
        Language::Hindi,
        Source::Pdf {
            file: "a.pdf".into(),
        },
    );
    p.video = SMALL;
    store.save_project(&p).unwrap();
    let (result, _) = run(
        "pdf",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    let err = result.unwrap_err();
    assert_eq!(err.step(), Some(Step::ExtractText));
    assert!(err.to_string().contains("PDF"), "{err}");

    let (result, _) = run(
        "nope",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    assert!(matches!(result, Err(JobError::ProjectNotFound(_))));
}

#[test]
fn damaged_save_file_is_reported_not_a_panic() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "p1", Language::English);
    let stop = StopSignal::new();
    let stopper = stop.clone();
    let (first, _) = run(
        "p1",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &stop,
        |e| {
            if matches!(
                e,
                JobEvent::Finished {
                    step: Step::PaintImages,
                    ..
                }
            ) {
                stopper.request();
            }
        },
    );
    assert!(matches!(
        first,
        Ok(JobOutcome::Stopped {
            at: Step::EstimateDepth
        })
    ));
    store.put("p1", &keys::image(2), b"garbage").unwrap();
    stop.reset();
    let (result, _) = run(
        "p1",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &stop,
        |_| {},
    );
    match result {
        Err(JobError::Damaged {
            step: Step::EstimateDepth,
            key,
            ..
        }) => assert_eq!(key, "image/002.bin"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn finished_project_runs_again_without_work() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "p1", Language::English);
    let stop = StopSignal::new();
    let (first, _) = run(
        "p1",
        &mut store,
        &FakeWorld::new(),
        FakeOptions::default(),
        &stop,
        |_| {},
    );
    let world = FakeWorld::new();
    let (again, events) = run(
        "p1",
        &mut store,
        &world,
        FakeOptions::default(),
        &stop,
        |_| {},
    );
    assert_eq!(first.unwrap(), again.unwrap());
    assert_eq!(skipped_steps(&events), Step::ALL.to_vec());
    assert!(world.calls().is_empty(), "{:?}", world.calls());
}

#[test]
fn queue_runs_films_one_after_another_and_keeps_stopped_ones() {
    let mut store = MemoryStore::new();
    sample_project(&mut store, "a", Language::English);
    sample_project(&mut store, "b", Language::Hindi);
    JobQueue::enqueue(&mut store, "a").unwrap();
    JobQueue::enqueue(&mut store, "b").unwrap();
    JobQueue::enqueue(&mut store, "a").unwrap();
    assert_eq!(JobQueue::pending(&store).unwrap(), vec!["a", "b"]);

    let world = FakeWorld::new();
    let mut ports = fake_ports(&world, FakeOptions::default());
    let stop = StopSignal::new();
    stop.request();
    let run = JobQueue::run_next(&mut ports, &mut store, &stop, &mut |_| {})
        .unwrap()
        .unwrap();
    assert_eq!(run.project_id, "a");
    assert!(matches!(run.result, Ok(JobOutcome::Stopped { .. })));
    assert_eq!(
        JobQueue::pending(&store).unwrap(),
        vec!["a", "b"],
        "stopped job stays first"
    );

    stop.reset();
    for want in ["a", "b"] {
        let run = JobQueue::run_next(&mut ports, &mut store, &stop, &mut |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(run.project_id, want);
        assert!(
            matches!(run.result, Ok(JobOutcome::Finished(_))),
            "{:?}",
            run.result
        );
    }
    assert!(JobQueue::pending(&store).unwrap().is_empty());
    assert!(
        JobQueue::run_next(&mut ports, &mut store, &stop, &mut |_| {})
            .unwrap()
            .is_none()
    );
    assert_eq!(world.max_loaded(), 1);
}

/// Saves the shot script, the job log and a storyboard picture, when
/// STORYFILM_TEST_OUTPUT is set (CI uploads them).
fn save_outputs(language: Language, store: &MemoryStore, events: &[JobEvent]) {
    let Some(dir) = std::env::var_os("STORYFILM_TEST_OUTPUT") else {
        return;
    };
    let dir = PathBuf::from(dir).join(language.code());
    std::fs::create_dir_all(&dir).unwrap();
    let script = store.get("p1", keys::SHOT_SCRIPT).unwrap().unwrap();
    std::fs::write(dir.join("shotscript.json"), script).unwrap();
    let log: String = events.iter().map(|e| format!("{e:?}\n")).collect();
    std::fs::write(dir.join("job-log.txt"), log).unwrap();
    // A bigger film for a clearer storyboard.
    let mut big = MemoryStore::new();
    let mut p = Project::new(
        "big",
        samples::title(language),
        language,
        Source::PastedText {
            text: samples::chapter(language).into(),
        },
    );
    p.video = VideoSettings {
        width: 320,
        height: 180,
        fps: 10,
    };
    big.save_project(&p).unwrap();
    let (result, _) = run(
        "big",
        &mut big,
        &FakeWorld::new(),
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    assert!(result.is_ok());
    let sheet = contact_sheet(&film_bytes(&big, "big")).expect("storyboard");
    std::fs::write(dir.join("storyboard.png"), png::encode(&sheet)).unwrap();
}

/// Three picked pictures of different sizes, like a gallery gives.
fn picked_pictures() -> Vec<storyfilm_application::media::Image> {
    [(80, 50), (40, 60), (64, 36)]
        .iter()
        .enumerate()
        .map(|(i, &(w, h))| storyfilm_application::media::Image {
            width: w,
            height: h,
            rgb: (0..w * h * 3)
                .map(|p| ((p as usize * 7 + i * 50) % 251) as u8)
                .collect(),
        })
        .collect()
}

fn picked_shots() -> Vec<picture_film::PictureShot> {
    use storyfilm_domain::{CameraMove, TimeOfDay, Weather};
    vec![
        picture_film::PictureShot {
            camera: CameraMove::SlowPush,
            weather: Weather::Rain,
            time: TimeOfDay::Evening,
            ms: 2_000,
            caption: "അമ്മു മഴയത്ത് ഓടി.".into(),
            focus: None,
        },
        picture_film::PictureShot {
            camera: CameraMove::PanLeft,
            weather: Weather::Fog,
            time: TimeOfDay::Dawn,
            ms: 1_500,
            caption: String::new(),
            focus: None,
        },
        picture_film::PictureShot {
            camera: CameraMove::Drift,
            weather: Weather::Clear,
            time: TimeOfDay::Night,
            ms: 3_000,
            caption: "Home at last.".into(),
            focus: Some(storyfilm_domain::Focus {
                left: 300,
                top: 100,
                right: 600,
                bottom: 450,
            }),
        },
    ]
}

fn picture_project(store: &mut MemoryStore) {
    let script = picture_film::script(Language::Malayalam, &picked_shots());
    picture_film::prepare(
        store,
        "pics",
        "Picked pictures",
        Language::Malayalam,
        SMALL,
        &script,
        &picked_pictures(),
    )
    .unwrap();
}

#[test]
fn picked_pictures_make_a_film_with_script_lengths() {
    let mut store = MemoryStore::new();
    let world = FakeWorld::new();
    picture_project(&mut store);
    let (result, events) = run(
        "pics",
        &mut store,
        &world,
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    let Ok(JobOutcome::Finished(summary)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(summary.shots, 3);
    // Shot length comes from the script: 2 + 1.5 + 3 s at 10 fps.
    assert_eq!(summary.duration_ms, 6_500);
    assert_eq!(summary.frames, 20 + 15 + 30);
    // No AI model was used, and only rendering and joining ran.
    assert_eq!(world.max_loaded(), 0, "{:?}", world.calls());
    assert_eq!(
        started_steps(&events),
        vec![Step::RenderClips, Step::JoinVideo]
    );
    // Captions were painted only for shots that have one.
    assert_eq!(world.count("caption.paint"), 2);
    assert!(!film_bytes(&store, "pics").is_empty());
}

#[test]
fn picture_film_stopped_while_rendering_resumes_to_the_same_film() {
    let mut clean = MemoryStore::new();
    picture_project(&mut clean);
    let (result, _) = run(
        "pics",
        &mut clean,
        &FakeWorld::new(),
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    assert!(matches!(result, Ok(JobOutcome::Finished(_))));

    let mut store = MemoryStore::new();
    picture_project(&mut store);
    let stop = StopSignal::new();
    let options = FakeOptions {
        stop_while_rendering: Some((2, 5, stop.clone())),
        ..FakeOptions::default()
    };
    let (result, _) = run(
        "pics",
        &mut store,
        &FakeWorld::new(),
        options,
        &stop,
        |_| {},
    );
    assert!(
        matches!(result, Ok(JobOutcome::Stopped { .. })),
        "{result:?}"
    );
    // Shot 1 is saved; shot 2 is not.
    assert!(store.get("pics", &keys::clip(1)).unwrap().is_some());
    assert!(store.get("pics", &keys::clip(2)).unwrap().is_none());

    let world = FakeWorld::new();
    let (result, _) = run(
        "pics",
        &mut store,
        &world,
        FakeOptions::default(),
        &StopSignal::new(),
        |_| {},
    );
    assert!(matches!(result, Ok(JobOutcome::Finished(_))));
    assert_eq!(world.count("render.shot 1"), 0);
    assert_eq!(film_bytes(&store, "pics"), film_bytes(&clean, "pics"));
}

#[test]
fn picture_film_refuses_bad_input_in_plain_words() {
    let mut store = MemoryStore::new();
    let shots = picked_shots();
    let script = picture_film::script(Language::English, &shots);
    let pictures = picked_pictures();
    let prepare = |store: &mut MemoryStore, script, pictures: &[_]| {
        picture_film::prepare(store, "x", "x", Language::English, SMALL, script, pictures)
            .unwrap_err()
            .to_string()
    };
    assert!(prepare(&mut store, &script, &pictures[..2]).contains("one shot for each picture"));
    assert!(prepare(&mut store, &script, &[]).contains("pick 1 to 12 pictures"));
    let mut short = shots.clone();
    short[0].ms = 500;
    let short = picture_film::script(Language::English, &short);
    assert!(prepare(&mut store, &short, &pictures).contains("1.5 to 12 seconds"));
    let mut broken = pictures.clone();
    broken[1].rgb.pop();
    assert!(prepare(&mut store, &script, &broken).contains("damaged"));
    assert!(store.load_project("x").unwrap().is_none());
}
