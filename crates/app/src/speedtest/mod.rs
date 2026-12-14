//! Stage 1 speed test: downloads the chosen models, runs each director on
//! the Malayalam sample story (reader, story keeper, director: the real
//! film job, stopped after the shot script), then paints three shots with
//! each picture model. Saves results after every model.

pub mod measure;
pub mod plan;
pub mod results;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use storyfilm_adapter_engines::director::LlmLanguageModel;
use storyfilm_adapter_engines::painter::{PictureFiles, SdImageModel};
use storyfilm_adapter_engines::{image as image_engine, llm as llm_engine};
use storyfilm_adapter_fake::{FakeOptions, FakeWorld, fake_ports, samples};
use storyfilm_adapter_fs::FileStore;
use storyfilm_application::job::keys;
use storyfilm_application::media::Image;
use storyfilm_application::ports::{ImageModel, Model, PaintRequest};
use storyfilm_application::{JobEvent, JobOutcome, ProjectStore, StopSignal, run_job};
use storyfilm_domain::models::{self, Candidate, CandidateKind, ChatFormat, PictureSetup};
use storyfilm_domain::shotscript::{
    CameraMove, CastInShot, Framing, Line, Mood, Pose, ShotCamera, StagePosition, TimeOfDay,
    Weather,
};
use storyfilm_domain::{
    Character, Language, Project, SetDef, Shot, ShotScript, Source, Step, StoryBible,
};

use crate::platform::{Heat, Platform};
use measure::{CpuInfo, MemoryWatch};
use plan::{Plan, gb};
use results::{
    CallResult, DirectorResult, DownloadResult, PictureResult, PictureShot, Results, StepTime,
};

/// The story every director is tested on.
pub const LANGUAGE: Language = Language::Malayalam;
/// Pictures per picture model.
pub const PICTURES: usize = 3;

/// Where the speed test keeps its files.
#[derive(Clone, Debug)]
pub struct Paths {
    pub models: PathBuf,
    pub dir: PathBuf,
}

impl Paths {
    /// `root` is the app's files folder.
    pub fn new(root: &Path) -> Self {
        Self {
            models: root.join("models"),
            dir: root.join("speedtest"),
        }
    }
    pub fn results(&self) -> PathBuf {
        self.dir.join("results.json")
    }
    fn projects(&self) -> PathBuf {
        self.dir.join("projects")
    }
    pub fn picture(&self, file: &str) -> PathBuf {
        self.dir.join("pictures").join(file)
    }
}

/// Something to show on the screen.
#[derive(Clone, Debug)]
pub enum Update {
    /// What is happening, in a few words.
    Status(String),
    /// 0.0 to 1.0, or below 0 for "working, length unknown"; and a detail.
    Progress(f32, String),
    /// Results changed (a model finished).
    Results(Box<Results>),
}

pub type Sink = Arc<dyn Fn(Update) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    Stopped,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn project_id(candidate: &str) -> String {
    format!("speedtest_{candidate}")
}

/// Deletes all speed test results and pictures. Downloaded models stay.
pub fn start_over(paths: &Paths) -> std::io::Result<()> {
    match std::fs::remove_dir_all(&paths.dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Runs (or carries on with) the speed test for the `selected` candidates.
/// Models tested earlier are kept; untested ones run now.
pub fn run(
    paths: &Paths,
    platform: &dyn Platform,
    selected: &[&'static str],
    stop: &StopSignal,
    sink: &Sink,
) -> Result<Outcome, String> {
    std::fs::create_dir_all(paths.dir.join("pictures"))
        .and_then(|()| std::fs::create_dir_all(&paths.models))
        .map_err(|e| format!("Could not make the app's folders: {e}"))?;
    let save = |r: &Results| -> Result<(), String> {
        r.save(&paths.results())
            .map_err(|e| format!("Could not save the results: {e}"))?;
        sink(Update::Results(Box::new(r.clone())));
        Ok(())
    };

    let mut r = Results::load(&paths.results()).unwrap_or_default();
    let device = platform
        .device()
        .map_err(|e| format!("Could not read the phone: {e}"))?;
    if r.device.is_none() {
        r.app_version = env!("CARGO_PKG_VERSION").into();
        r.started_unix = now_unix();
        r.cpu = CpuInfo::read();
        r.threads = r.cpu.engine_threads();
        r.llm_engine = llm_engine::version().unwrap_or_else(|e| format!("not loaded: {e}"));
        r.image_engine = image_engine::version().unwrap_or_else(|e| format!("not loaded: {e}"));
        r.device = Some(device.clone());
        r.heat_start = Some(platform.heat());
    }
    r.finished = false;
    save(&r)?;

    let todo: Vec<&'static Candidate> = models::CANDIDATES
        .iter()
        .filter(|c| selected.contains(&c.id))
        .filter(|c| !r.has_director(c.id) && !r.has_picture(c.id))
        .collect();
    if todo.is_empty() {
        r.finished = true;
        save(&r)?;
        sink(Update::Status(
            "All ticked models are tested. Press Start over to test again.".into(),
        ));
        return Ok(Outcome::Finished);
    }

    // 1. Downloads (only what the untested models need).
    let ids: Vec<&'static str> = todo.iter().map(|c| c.id).collect();
    let plan = Plan::new(&paths.models, &ids, device.storage_free_bytes);
    if !plan.fits() {
        return Err(plan.summary());
    }
    for f in plan.files.iter().filter(|f| !f.is_ready()) {
        if stop.is_requested() {
            return Ok(Outcome::Stopped);
        }
        match download(platform, f, stop, sink)? {
            Some(d) => {
                r.downloads.push(d);
                save(&r)?;
            }
            None => return Ok(Outcome::Stopped),
        }
    }

    // 2. Directors, then 3. picture models. One model in memory at a time.
    for c in todo.iter().filter(|c| c.is_director()) {
        cool_down(platform, stop, sink);
        if stop.is_requested() {
            return Ok(Outcome::Stopped);
        }
        let CandidateKind::Director { file, format } = c.kind else {
            continue;
        };
        let path = paths.models.join(
            models::file(file)
                .map(|f| f.local_name())
                .unwrap_or_default(),
        );
        match run_director(paths, platform, c, &path, format, r.threads, stop, sink) {
            Some(d) => {
                r.directors.push(d);
                save(&r)?;
            }
            None => return Ok(Outcome::Stopped),
        }
    }
    for c in todo.iter().filter(|c| !c.is_director()) {
        cool_down(platform, stop, sink);
        if stop.is_requested() {
            return Ok(Outcome::Stopped);
        }
        let CandidateKind::Picture(setup) = c.kind else {
            continue;
        };
        match run_pictures(paths, platform, c, setup, &r, stop, sink) {
            Some(p) => {
                r.pictures.push(p);
                save(&r)?;
            }
            None => return Ok(Outcome::Stopped),
        }
    }

    r.heat_end = Some(platform.heat());
    r.finished = true;
    save(&r)?;
    sink(Update::Status(
        "Done. Press Copy results and send them to Claude.".into(),
    ));
    Ok(Outcome::Finished)
}

/// Downloads one file. `Ok(None)` when stopped.
fn download(
    platform: &dyn Platform,
    f: &plan::FilePlan,
    stop: &StopSignal,
    sink: &Sink,
) -> Result<Option<DownloadResult>, String> {
    let name = f.file.path.rsplit('/').next().unwrap_or(f.file.id);
    sink(Update::Status(format!(
        "Downloading {name} ({})",
        gb(f.file.bytes)
    )));
    let started = Instant::now();
    let fail = |e: String| {
        format!(
            "Download of {name} failed: {e} Press Run to try again; what is downloaded is kept."
        )
    };
    let mut status = platform.download_start(f.file, &f.path).map_err(fail)?;
    let (mut last_bytes, mut last_time) = (status.done, Instant::now());
    let mut speed = 0.0f64;
    while !status.is_finished() {
        if stop.is_requested() {
            platform.download_cancel(f.file.id);
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(500));
        status = platform.download_status(f.file.id).map_err(fail)?;
        let dt = last_time.elapsed().as_secs_f64();
        if dt >= 2.0 {
            speed = (status.done.saturating_sub(last_bytes)) as f64 / dt;
            (last_bytes, last_time) = (status.done, Instant::now());
        }
        let what = match status.state.as_str() {
            "checking" => "checking the part downloaded before",
            "verifying" => "checking the file",
            _ => "downloading",
        };
        sink(Update::Progress(
            status.done as f32 / f.file.bytes.max(1) as f32,
            format!(
                "{what}: {} of {}{}",
                gb(status.done),
                gb(f.file.bytes),
                if speed > 0.0 {
                    format!(", {:.1} MB/s", speed / 1e6)
                } else {
                    String::new()
                }
            ),
        ));
    }
    match status.state.as_str() {
        "done" => Ok(Some(DownloadResult {
            id: f.file.id.into(),
            bytes: f.file.bytes - f.have,
            seconds: started.elapsed().as_secs_f64(),
        })),
        "cancelled" => Ok(None),
        _ => Err(fail(
            status.error.unwrap_or_else(|| "unknown problem.".into()),
        )),
    }
}

/// Waits (up to 2 minutes) while the phone is very hot, so one model's
/// heat does not slow the next one down.
fn cool_down(platform: &dyn Platform, stop: &StopSignal, sink: &Sink) {
    let started = Instant::now();
    while platform.heat().thermal_status.unwrap_or(0) >= 3
        && started.elapsed() < Duration::from_secs(120)
        && !stop.is_requested()
    {
        sink(Update::Status(
            "The phone is very hot. Waiting for it to cool down…".into(),
        ));
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn step_name(step: Step) -> &'static str {
    match step {
        Step::ReadScenes => "reader",
        Step::BuildStoryBible => "story keeper",
        Step::DirectShots => "director",
        _ => step.label(),
    }
}

/// Runs the film job with the real language model up to the shot script.
/// `None` when stopped.
#[allow(clippy::too_many_arguments)]
fn run_director(
    paths: &Paths,
    platform: &dyn Platform,
    c: &Candidate,
    model: &Path,
    format: ChatFormat,
    threads: u32,
    stop: &StopSignal,
    sink: &Sink,
) -> Option<DirectorResult> {
    let mut result = DirectorResult {
        id: c.id.into(),
        name: c.name.into(),
        heat_before: platform.heat(),
        ..DirectorResult::default()
    };
    let fail = |mut res: DirectorResult, e: String| {
        res.error = Some(e);
        res.heat_after = platform.heat();
        Some(res)
    };
    let id = project_id(c.id);
    let mut store = match FileStore::open(paths.projects()) {
        Ok(s) => s,
        Err(e) => return fail(result, e.to_string()),
    };
    // Always from the start, so the times are complete.
    let _ = store.delete_project(&id);
    let project = Project::new(
        id.clone(),
        samples::title(LANGUAGE),
        LANGUAGE,
        Source::PastedText {
            text: samples::chapter(LANGUAGE).into(),
        },
    );
    if let Err(e) = store.save_project(&project) {
        return fail(result, e.to_string());
    }

    let name = c.name.trim_end_matches(" (director)").to_string();
    let llm = LlmLanguageModel::new(
        model.to_path_buf(),
        name.clone(),
        format,
        threads,
        stop.clone(),
    )
    .with_progress({
        let (sink, name) = (sink.clone(), name.clone());
        Box::new(move |role, n| {
            sink(Update::Progress(
                -1.0,
                format!("{name} · {}: {n} tokens written", role.id()),
            ));
        })
    });
    let log = llm.log();
    let mut ports = fake_ports(&FakeWorld::new(), FakeOptions::default());
    ports.language = Box::new(llm);

    sink(Update::Status(format!(
        "Testing {name} on the Malayalam story"
    )));
    let watch = MemoryWatch::start();
    let started = Instant::now();
    let job_stop = StopSignal::new();
    let mut step_started = Instant::now();
    let mut tries = 1;
    let outcome = run_job(&id, &mut ports, &mut store, &job_stop, &mut |event| {
        if stop.is_requested() {
            job_stop.request();
        }
        match event {
            JobEvent::Started(step) => {
                step_started = Instant::now();
                tries = 1;
                if matches!(
                    step,
                    Step::ReadScenes | Step::BuildStoryBible | Step::DirectShots
                ) {
                    sink(Update::Status(format!("{name}: {}", step.label())));
                }
            }
            JobEvent::Retrying { .. } => tries += 1,
            JobEvent::Finished { step, .. } => {
                if matches!(
                    step,
                    Step::ReadScenes | Step::BuildStoryBible | Step::DirectShots
                ) {
                    result.steps.push(StepTime {
                        step: step_name(step).into(),
                        ms: step_started.elapsed().as_millis() as u64,
                        tries,
                    });
                }
                if step == Step::DirectShots {
                    job_stop.request();
                }
            }
            _ => {}
        }
    });
    drop(ports); // frees the model
    result.total_ms = started.elapsed().as_millis() as u64;
    result.peak_memory = watch.finish();
    if let Ok(log) = log.lock() {
        result.load_ms = log.load_ms.first().copied().unwrap_or(0);
        result.calls = log
            .calls
            .iter()
            .map(|call| CallResult {
                role: step_label_for_role(call.role.id()),
                prompt_tokens: call.stats.prompt_tokens,
                answer_tokens: call.stats.generated_tokens,
                read_tps: call.stats.prompt_tps(),
                write_tps: call.stats.generate_tps(),
            })
            .collect();
    }
    if stop.is_requested() {
        return None;
    }
    result.heat_after = platform.heat();
    match outcome {
        Ok(JobOutcome::Stopped { .. } | JobOutcome::Finished(_)) => {
            match (load_bible(&store, &id), load_script(&store, &id)) {
                (Some(bible), Some(script)) => {
                    result.ok = true;
                    result.shots = script.shots.len() as u32;
                    result.script_text = readable_script(&bible, &script);
                }
                _ => result.error = Some("no shot script was saved".into()),
            }
        }
        Err(e) => result.error = Some(e.to_string()),
    }
    Some(result)
}

fn step_label_for_role(role: &str) -> String {
    role.replace('_', " ")
}

fn load_bible(store: &FileStore, id: &str) -> Option<StoryBible> {
    serde_json::from_slice(&store.get(id, keys::BIBLE).ok()??).ok()
}

fn load_script(store: &FileStore, id: &str) -> Option<ShotScript> {
    let bytes = store.get(id, keys::SHOT_SCRIPT).ok()??;
    ShotScript::parse_shape(std::str::from_utf8(&bytes).ok()?).ok()
}

/// The bible and shot script as plain text, for the screen.
pub fn readable_script(bible: &StoryBible, script: &ShotScript) -> String {
    let mut t = String::from("Characters:\n");
    for c in &bible.characters {
        t.push_str(&format!("  {} ({}): {}\n", c.name, c.id, c.look));
    }
    t.push_str("Places:\n");
    for s in &bible.sets {
        t.push_str(&format!("  {} ({}): {}\n", s.name, s.id, s.look));
    }
    t.push_str("Shots:\n");
    for s in &script.shots {
        t.push_str(&format!(
            "  {}. scene {} · {} · {}, {} · {}, {}\n",
            s.shot,
            s.scene,
            s.set,
            s.time.word(),
            s.weather.word(),
            s.camera.framing.word(),
            s.camera.movement.word().replace('_', " ")
        ));
        for c in &s.cast {
            t.push_str(&format!(
                "     {}: {}, {}, {}\n",
                c.id,
                c.pose.word(),
                c.mood.word(),
                c.from.word()
            ));
        }
        if let Some(line) = &s.line {
            t.push_str(&format!("     “{}”\n", line.text));
        }
    }
    t
}

/// Up to [`PICTURES`] shots to paint: from the first director that wrote
/// a good shot script, or a built-in fallback.
fn picture_requests(
    paths: &Paths,
    results: &Results,
    width: u32,
    height: u32,
) -> (String, Vec<PaintRequest>) {
    if let Ok(store) = FileStore::open(paths.projects()) {
        for d in results.directors.iter().filter(|d| d.ok) {
            let id = project_id(&d.id);
            let (Some(bible), Some(script)) = (load_bible(&store, &id), load_script(&store, &id))
            else {
                continue;
            };
            let requests = requests_from(&bible, &script, width, height);
            if !requests.is_empty() {
                return (d.name.clone(), requests);
            }
        }
    }
    let (bible, script) = fallback_script();
    (String::new(), requests_from(&bible, &script, width, height))
}

fn requests_from(
    bible: &StoryBible,
    script: &ShotScript,
    width: u32,
    height: u32,
) -> Vec<PaintRequest> {
    script
        .shots
        .iter()
        .filter_map(|shot| {
            let set = bible.set(&shot.set)?.clone();
            let cast = shot
                .cast
                .iter()
                .map(|c| bible.character(&c.id).cloned())
                .collect::<Option<Vec<_>>>()?;
            Some(PaintRequest {
                shot: shot.clone(),
                set,
                cast,
                width,
                height,
                seed: 1000 + u64::from(shot.shot),
            })
        })
        .take(PICTURES)
        .collect()
}

/// Three shots of the sample story, written by hand, for when no director
/// produced a usable script.
pub fn fallback_script() -> (StoryBible, ShotScript) {
    let bible = StoryBible {
        characters: vec![
            Character {
                id: "ammu".into(),
                name: "Ammu".into(),
                look: "a 9-year-old Indian girl with two black braids, wearing a red cotton dress"
                    .into(),
            },
            Character {
                id: "appu".into(),
                name: "Appu".into(),
                look: "a 12-year-old Indian boy with short black hair, white shirt and blue shorts"
                    .into(),
            },
        ],
        sets: vec![
            SetDef {
                id: "village_road".into(),
                name: "Village road".into(),
                look: "a narrow red mud road through a green Kerala village with coconut palms"
                    .into(),
            },
            SetDef {
                id: "river".into(),
                name: "River".into(),
                look: "a wide calm river in Kerala with green banks and palm trees".into(),
            },
            SetDef {
                id: "home".into(),
                name: "Home".into(),
                look: "inside a small Kerala village house at night, lit by a brass oil lamp"
                    .into(),
            },
        ],
    };
    let shot = |n: u32, set: &str, time, weather, cast: Vec<CastInShot>, framing| Shot {
        shot: n,
        scene: n,
        set: set.into(),
        time,
        weather,
        cast,
        camera: ShotCamera {
            movement: CameraMove::SlowPush,
            framing,
        },
        line: Some(Line {
            speaker: "narrator".into(),
            lang: LANGUAGE,
            text: String::new(),
        }),
    };
    let who = |id: &str, pose, mood, from| CastInShot {
        id: id.into(),
        pose,
        from,
        mood,
    };
    let script = ShotScript {
        version: 1,
        shots: vec![
            shot(
                1,
                "village_road",
                TimeOfDay::Evening,
                Weather::Clear,
                vec![who("ammu", Pose::Run, Mood::Happy, StagePosition::Center)],
                Framing::Wide,
            ),
            shot(
                2,
                "river",
                TimeOfDay::Afternoon,
                Weather::Storm,
                vec![who("ammu", Pose::Look, Mood::Worried, StagePosition::Left)],
                Framing::Medium,
            ),
            shot(
                3,
                "home",
                TimeOfDay::Night,
                Weather::Clear,
                vec![
                    who("ammu", Pose::Sit, Mood::Happy, StagePosition::Left),
                    who("appu", Pose::Sit, Mood::Calm, StagePosition::Right),
                ],
                Framing::Medium,
            ),
        ],
    };
    (bible, script)
}

fn picture_files(paths: &Paths, setup: &PictureSetup) -> Option<PictureFiles> {
    let path = |id: &str| models::file(id).map(|f| paths.models.join(f.local_name()));
    Some(PictureFiles {
        diffusion: path(setup.diffusion)?,
        llm: setup.llm.and_then(path),
        vae: setup.vae.and_then(path),
        lora: setup.lora.and_then(path),
    })
}

/// Paints the test shots with one picture model. `None` when stopped.
fn run_pictures(
    paths: &Paths,
    platform: &dyn Platform,
    c: &Candidate,
    setup: PictureSetup,
    results: &Results,
    stop: &StopSignal,
    sink: &Sink,
) -> Option<PictureResult> {
    let name = c.name.trim_end_matches(" (pictures)").to_string();
    let (script_from, requests) = picture_requests(paths, results, setup.width, setup.height);
    let mut result = PictureResult {
        id: c.id.into(),
        name: c.name.into(),
        script_from,
        width: setup.width,
        height: setup.height,
        heat_before: platform.heat(),
        ..PictureResult::default()
    };
    let Some(files) = picture_files(paths, &setup) else {
        result.error = Some("a model file is missing from the list".into());
        return Some(result);
    };
    sink(Update::Status(format!("Painting with {name}")));
    let watch = MemoryWatch::start();
    let current = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    let total = requests.len();
    let mut model = SdImageModel::new(name.clone(), setup, files, results.threads, stop.clone())
        .with_progress({
            let (sink, name, current) = (sink.clone(), name.clone(), current.clone());
            Box::new(move |done, steps| {
                let pic = current.load(std::sync::atomic::Ordering::Relaxed);
                sink(Update::Progress(
                    ((pic - 1) as f32 + done as f32 / steps.max(1) as f32) / total.max(1) as f32,
                    format!("{name}: picture {pic} of {total}, step {done} of {steps}"),
                ));
            })
        });
    let log = model.log();
    let loaded = model.load();
    if let Err(e) = loaded {
        result.error = Some(e.to_string());
    } else {
        for (i, request) in requests.iter().enumerate() {
            current.store(i + 1, std::sync::atomic::Ordering::Relaxed);
            sink(Update::Progress(
                i as f32 / total.max(1) as f32,
                format!(
                    "{name}: picture {} of {total} (the first one also loads the model)",
                    i + 1
                ),
            ));
            match model.paint(request) {
                Ok(image) => {
                    let file = format!("{}_{}.img", c.id, request.shot.shot);
                    if let Err(e) = std::fs::write(paths.picture(&file), image.to_bytes()) {
                        result.error = Some(format!("could not save a picture: {e}"));
                        break;
                    }
                    if let Some(rec) = log.lock().ok().and_then(|l| l.pictures.last().cloned()) {
                        result.shots.push(PictureShot {
                            shot: rec.shot,
                            prompt: rec.prompt,
                            first_step_ms: rec.first_step_ms,
                            total_ms: rec.total_ms,
                            steps: rec.steps,
                            file,
                        });
                    }
                }
                Err(e) => {
                    if stop.is_requested() {
                        break;
                    }
                    result.error = Some(e.to_string());
                    break;
                }
            }
        }
    }
    model.unload();
    drop(model);
    result.peak_memory = watch.finish();
    if stop.is_requested() {
        return None;
    }
    result.ok = result.error.is_none() && result.shots.len() == requests.len();
    result.heat_after = platform.heat();
    Some(result)
}

/// Reads a saved test picture.
pub fn load_picture(paths: &Paths, file: &str) -> Option<Image> {
    Image::from_bytes(&std::fs::read(paths.picture(file)).ok()?).ok()
}

/// Heat as words, for the screen.
pub fn heat_words(h: &Heat) -> String {
    h.summary()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::HostPlatform;
    use storyfilm_adapter_engines::painter::picture_prompt;

    fn temp(name: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("sf-speed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Paths::new(&root)
    }

    #[test]
    fn fallback_prompts_are_english_and_complete() {
        let (bible, script) = fallback_script();
        let requests = requests_from(&bible, &script, 768, 448);
        assert_eq!(requests.len(), 3);
        let p = picture_prompt(&requests[2]);
        assert!(p.starts_with("medium shot, night, clear sky."), "{p}");
        assert!(p.contains("two black braids"), "{p}");
        assert!(p.contains("on the right"), "{p}");
    }

    #[test]
    fn no_downloads_on_the_build_machine_is_a_clear_error() {
        let paths = temp("dl");
        let stop = StopSignal::new();
        let sink: Sink = Arc::new(|_| {});
        let e = run(&paths, &HostPlatform, &["gemma4_e2b"], &stop, &sink).unwrap_err();
        assert!(e.contains("Downloads work on the phone only."), "{e}");
        // The device part is saved already.
        let r = Results::load(&paths.results()).unwrap();
        assert!(r.device.is_some() && !r.finished);
        start_over(&paths).unwrap();
        assert!(Results::load(&paths.results()).is_none());
    }

    /// Runs the real engines through the speed test paths. Needs
    /// STORYFILM_NATIVE_DIR and STORYFILM_TEST_LLM (CI sets both).
    #[test]
    fn real_engines_report_instead_of_crashing() {
        let (Some(_), Some(tiny)) = (
            std::env::var_os("STORYFILM_NATIVE_DIR"),
            std::env::var_os("STORYFILM_TEST_LLM"),
        ) else {
            eprintln!("skipped: engines or test model not set");
            return;
        };
        let paths = temp("real");
        let stop = StopSignal::new();
        let sink: Sink = Arc::new(|u| eprintln!("{u:?}"));
        let tiny_director = Candidate {
            id: "tiny",
            name: "Tiny test model (director)",
            kind: CandidateKind::Director {
                file: "tiny",
                format: ChatFormat::Qwen3,
            },
            default_on: false,
            note: "",
        };
        // A 260K-parameter model cannot write a valid shot script, so this
        // must end as a failure with numbers, not a crash.
        let d = run_director(
            &paths,
            &HostPlatform,
            &tiny_director,
            Path::new(&tiny),
            ChatFormat::Qwen3,
            2,
            &stop,
            &sink,
        )
        .unwrap();
        eprintln!("{d:?}");
        assert!(!d.ok);
        assert!(d.error.is_some());
        assert!(d.load_ms > 0 || !d.calls.is_empty());
        assert!(!d.calls.is_empty(), "the model was asked at least once");
        assert!(d.calls[0].prompt_tokens > 0);

        // A picture model whose files are missing: a clear error.
        let c = models::candidate("realistic_vision_lcm").unwrap();
        let CandidateKind::Picture(setup) = c.kind else {
            unreachable!()
        };
        let results = Results {
            threads: 2,
            ..Results::default()
        };
        std::fs::create_dir_all(paths.dir.join("pictures")).unwrap();
        let p = run_pictures(&paths, &HostPlatform, c, setup, &results, &stop, &sink).unwrap();
        eprintln!("{p:?}");
        assert!(!p.ok);
        assert!(p.error.is_some());
        start_over(&paths).unwrap();
    }
}
