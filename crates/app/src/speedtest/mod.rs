//! Stage 1 speed test: downloads the chosen models, runs each director on
//! the Malayalam sample story (reader, story keeper, director: the real
//! film job, stopped after the shot script), then paints three shots with
//! each picture model. Saves results after every model.

pub mod measure;
pub mod plan;
pub mod results;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use storyfilm_adapter_engines::director::{DirectorProgress, LlmLanguageModel};
use storyfilm_adapter_engines::image::ImageStage;
use storyfilm_adapter_engines::painter::SdImageModel;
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

use crate::models::store::{EngineFile, Store};
use crate::platform::{ExitInfo, ExitKind, Heat, Platform};
use measure::{CpuInfo, MemoryWatch};
use plan::{Plan, gb};
use results::{
    CallResult, DirectorResult, DownloadResult, PictureResult, PictureShot, Results, Running,
    StepTime, duration,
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
    /// The running model's live record (see [`Live`]).
    pub fn live(&self) -> PathBuf {
        self.dir.join("live.json")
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
    /// The running model's live record; `None` when no model runs.
    Live(Option<Box<Running>>),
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
    store: &Store,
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
    if let Some(msg) = recover(&mut r, platform, take_live(paths)) {
        sink(Update::Status(msg));
    }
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

    let todo = test_order(selected, &r);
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
    // Only one AI model in memory at a time.
    if let Some(old) = crate::models::resident::unload() {
        sink(Update::Status(format!("Freed {old} from memory")));
    }
    let plan = Plan::new(store, &store.scan(), &ids, device.storage_free_bytes);
    if !plan.fits() {
        return Err(plan.summary());
    }
    for f in plan.files.iter().filter(|f| !f.is_ready()) {
        if stop.is_requested() {
            return Ok(Outcome::Stopped);
        }
        match download(platform, f, stop, sink)? {
            Some(d) => {
                store.downloaded(f.file)?;
                r.downloads.push(d);
                save(&r)?;
            }
            None => return Ok(Outcome::Stopped),
        }
    }

    // 2. Each model, lightest first. One model in memory at a time. A mark
    // is saved before each model, so if Android kills the app the next
    // start knows which model it was (see `recover`).
    for c in todo {
        cool_down(platform, stop, sink);
        if stop.is_requested() {
            return Ok(Outcome::Stopped);
        }
        sink(Update::Progress(-1.0, String::new()));
        let live = Live::start(
            paths,
            Running {
                id: c.id.into(),
                started_ms: now_ms(),
                name: c.name.into(),
                ..Running::default()
            },
            sink,
        );
        r.current = Some(live.snapshot());
        save(&r)?;
        let done = match c.kind {
            CandidateKind::Director { file, format } => {
                match open_checked(store, file, stop, sink) {
                    Ok(Some(f)) => run_director(
                        paths, platform, c, &f.path, format, r.threads, stop, sink, &live,
                    )
                    .map(|d| {
                        r.directors.push(d);
                    }),
                    Ok(None) => None,
                    Err(e) => {
                        r.directors.push(DirectorResult {
                            id: c.id.into(),
                            name: c.name.into(),
                            error: Some(e),
                            ..DirectorResult::default()
                        });
                        Some(())
                    }
                }
            }
            CandidateKind::Picture(setup) => {
                let inputs = picture_requests(paths, &r, setup.width, setup.height);
                let threads = r.threads;
                let mut save_picture = |p: &PictureResult| {
                    put_picture(&mut r, p.clone());
                    if let Err(e) = save(&r) {
                        log::error!("{e}");
                    }
                };
                run_pictures(
                    paths,
                    store,
                    platform,
                    c,
                    setup,
                    inputs,
                    threads,
                    stop,
                    sink,
                    &live,
                    &mut save_picture,
                )
                .map(|p| put_picture(&mut r, p))
            }
            // Not in the test order (see `in_speed_test`).
            CandidateKind::Motion { .. } => Some(()),
        };
        r.current = None;
        save(&r)?;
        live.finish();
        if done.is_none() {
            return Ok(Outcome::Stopped);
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// About how much memory a model needs: the size of its files.
fn weight(c: &Candidate) -> u64 {
    c.file_ids()
        .into_iter()
        .filter_map(models::file)
        .map(|f| f.bytes)
        .sum()
}

/// The models still to test, in test order: directors first (the picture
/// prompts come from their shot script), then picture models; lightest
/// first within each, so the heaviest (FLUX.2 klein) runs last.
pub fn test_order(selected: &[&str], r: &Results) -> Vec<&'static Candidate> {
    let mut todo: Vec<&'static Candidate> = models::CANDIDATES
        .iter()
        .filter(|c| selected.contains(&c.id) && c.in_speed_test())
        .filter(|c| !r.has_director(c.id) && !r.has_picture(c.id))
        .collect();
    todo.sort_by_key(|c| (!c.is_director(), weight(c)));
    todo
}

/// Adds or replaces a picture model's result.
fn put_picture(r: &mut Results, p: PictureResult) {
    match r.pictures.iter_mut().find(|o| o.id == p.id) {
        Some(o) => *o = p,
        None => r.pictures.push(p),
    }
}

/// Times a model may be cut short by the person closing the app before
/// it counts as failed.
const MAX_CLOSED: u32 = 2;

/// If the app ended while a model was being tested, decides what that
/// means. Out of memory (or no reason known) and crashes mark the model
/// failed, so it is skipped from now on and never retried in a loop.
/// Closed by the person: it runs again, but only once more.
/// `live` is the model's last live record ([`take_live`]), if any, so the
/// message says where it was. Returns a message for the screen.
pub fn recover(r: &mut Results, platform: &dyn Platform, live: Option<Running>) -> Option<String> {
    let mut running = r.current.take()?;
    if let Some(l) = live.filter(|l| l.id == running.id && l.started_ms == running.started_ms) {
        running = l;
    }
    let id = running.id.clone();
    let name = models::candidate(&id).map_or(id.clone(), |c| c.name.to_string());
    let exit = platform.last_exit();
    // An exit from before this model started says nothing about it.
    let exit = if exit.timestamp_ms == 0 || exit.timestamp_ms >= running.started_ms {
        exit
    } else {
        ExitInfo::default()
    };
    let count = r.interruptions.entry(id.clone()).or_default();
    *count += 1;
    let mut used = match exit.rss_kb.max(exit.pss_kb) {
        0 => String::new(),
        kb => format!(" It was using {}.", gb(kb * 1024)),
    };
    used.push_str(&last_seen(&running));
    let error = match exit.kind() {
        ExitKind::Memory => format!(
            "failed: memory. Android closed StoryFilm while this model was running, most likely because the phone ran out of memory.{used}"
        ),
        ExitKind::Crash => format!(
            "failed: crashed ({}).{used}",
            if exit.description.is_empty() {
                "no reason given"
            } else {
                &exit.description
            }
        ),
        ExitKind::Closed if *count < MAX_CLOSED => {
            return Some(format!(
                "The app was closed while testing {name}. Press Run to test it again."
            ));
        }
        ExitKind::Closed => "failed: the app was closed twice while this model was running.".into(),
    };
    log::warn!("speed test: {id} {error} (exit {exit:?})");
    match models::candidate(&id) {
        Some(c) if c.is_director() => r.directors.push(DirectorResult {
            id: id.clone(),
            name: c.name.into(),
            error: Some(error.clone()),
            ..DirectorResult::default()
        }),
        Some(c) => {
            let mut p = r
                .pictures
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .unwrap_or_else(|| PictureResult {
                    id: id.clone(),
                    name: c.name.into(),
                    ..PictureResult::default()
                });
            p.ok = false;
            p.error = Some(error.clone());
            put_picture(r, p);
        }
        None => {}
    }
    Some(format!("{name} {error} It will be skipped."))
}

/// Where a model was when it was last seen: " Last seen: director:
/// writing the answer, 412 tokens · 7.9 tokens/s, 3 min 5 s in."
fn last_seen(run: &Running) -> String {
    if run.step.is_empty() {
        return String::new();
    }
    let at = run.last_progress_ms.max(run.step_started_ms);
    format!(
        " Last seen: {}{}, {} in.",
        run.step,
        run.progress_words()
            .map(|p| format!(", {p}"))
            .unwrap_or_default(),
        duration(at.saturating_sub(run.started_ms) as f64 / 1000.0)
    )
}

/// Reads and removes the live record left by the last run.
pub fn take_live(paths: &Paths) -> Option<Running> {
    let live = serde_json::from_slice(&std::fs::read(paths.live()).ok()?).ok();
    let _ = std::fs::remove_file(paths.live());
    live
}

/// The running model's live record. Engine callbacks update it; the screen
/// hears about it a few times a second, and it is saved every few seconds
/// so that after a crash the next start can say where the model was.
pub struct Live {
    state: Mutex<LiveState>,
    sink: Sink,
    path: PathBuf,
}

struct LiveState {
    run: Running,
    /// `done` when the step began, for the speed.
    done_at_start: u64,
    last_sent: Option<Instant>,
    last_saved: Option<Instant>,
}

/// How often the screen and the saved file are updated.
const LIVE_SEND_EVERY: Duration = Duration::from_millis(250);
const LIVE_SAVE_EVERY: Duration = Duration::from_secs(5);

impl Live {
    pub fn start(paths: &Paths, run: Running, sink: &Sink) -> Arc<Self> {
        let live = Arc::new(Self {
            state: Mutex::new(LiveState {
                run,
                done_at_start: 0,
                last_sent: None,
                last_saved: None,
            }),
            sink: sink.clone(),
            path: paths.live(),
        });
        live.publish(true);
        live
    }

    pub fn snapshot(&self) -> Running {
        self.state.lock().map(|s| s.run.clone()).unwrap_or_default()
    }

    /// A new step without countable progress, e.g. "loading the model".
    pub fn step(&self, step: &str) {
        self.progress(step, 0, 0, "");
    }

    /// Progress within `step`. A different step (or a count that went
    /// back) starts the step's clock and speed again.
    pub fn progress(&self, step: &str, done: u64, total: u64, unit: &str) {
        let now = now_ms();
        let changed = {
            let Ok(mut s) = self.state.lock() else {
                return;
            };
            let changed = s.run.step != step || s.run.unit != unit || done < s.run.done;
            if changed {
                s.run.step = step.into();
                s.run.unit = unit.into();
                s.run.step_started_ms = now;
                s.run.speed = 0.0;
                s.done_at_start = done;
            }
            s.run.done = done;
            s.run.total = total;
            s.run.last_progress_ms = now;
            let secs = now.saturating_sub(s.run.step_started_ms) as f64 / 1000.0;
            if secs >= 1.0 && done > s.done_at_start {
                s.run.speed = (done - s.done_at_start) as f64 / secs;
            }
            changed
        };
        self.publish(changed);
    }

    /// Sends the record to the screen and saves it, at most a few times a
    /// second (always when `now` is true).
    fn publish(&self, now: bool) {
        let (send, save, run) = {
            let Ok(mut s) = self.state.lock() else {
                return;
            };
            let due = |t: Option<Instant>, every| now || t.is_none_or(|t| t.elapsed() >= every);
            let (send, save) = (
                due(s.last_sent, LIVE_SEND_EVERY),
                due(s.last_saved, LIVE_SAVE_EVERY),
            );
            if send {
                s.last_sent = Some(Instant::now());
            }
            if save {
                s.last_saved = Some(Instant::now());
            }
            (send, save, s.run.clone())
        };
        if save {
            let tmp = self.path.with_extension("json.tmp");
            let written = serde_json::to_vec(&run)
                .map_err(std::io::Error::other)
                .and_then(|b| std::fs::write(&tmp, b))
                .and_then(|()| std::fs::rename(&tmp, &self.path));
            if let Err(e) = written {
                log::warn!("could not save the live record: {e}");
            }
        }
        if send {
            (self.sink)(Update::Live(Some(Box::new(run))));
        }
    }

    /// The model is done: forget the record.
    pub fn finish(&self) {
        let _ = std::fs::remove_file(&self.path);
        (self.sink)(Update::Live(None));
    }
}

/// Downloads one file. `Ok(None)` when stopped.
pub(crate) fn download(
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
    let mut status = platform.download_start(f.file, &f.dest).map_err(fail)?;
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
    live: &Arc<Live>,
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
    // Tries of the step running now (the job retries a bad answer).
    let tries = Arc::new(AtomicU32::new(1));
    let llm = LlmLanguageModel::new(
        model.to_path_buf(),
        name.clone(),
        format,
        threads,
        stop.clone(),
    )
    .with_progress({
        let (live, tries) = (live.clone(), tries.clone());
        Box::new(move |p| {
            let again = match tries.load(Ordering::Relaxed) {
                0 | 1 => String::new(),
                n => format!(" (try {n})"),
            };
            match p {
                DirectorProgress::Loading => live.step("loading the model"),
                DirectorProgress::Reading { role, done, total } => live.progress(
                    &format!("{}: reading the prompt{again}", role_words(role.id())),
                    done as u64,
                    total as u64,
                    "tokens",
                ),
                DirectorProgress::Writing { role, tokens } => live.progress(
                    &format!("{}: writing the answer{again}", role_words(role.id())),
                    tokens as u64,
                    0,
                    "tokens",
                ),
            }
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
    let outcome = run_job(&id, &mut ports, &mut store, &job_stop, &mut |event| {
        if stop.is_requested() {
            job_stop.request();
        }
        match event {
            JobEvent::Started(step) => {
                step_started = Instant::now();
                tries.store(1, Ordering::Relaxed);
                if matches!(
                    step,
                    Step::ReadScenes | Step::BuildStoryBible | Step::DirectShots
                ) {
                    sink(Update::Status(format!("{name}: {}", step.label())));
                }
            }
            JobEvent::Retrying { .. } => {
                tries.fetch_add(1, Ordering::Relaxed);
            }
            JobEvent::Finished { step, .. } | JobEvent::Failed { step, .. } => {
                if matches!(
                    step,
                    Step::ReadScenes | Step::BuildStoryBible | Step::DirectShots
                ) {
                    result.steps.push(StepTime {
                        step: step_name(step).into(),
                        ms: step_started.elapsed().as_millis() as u64,
                        tries: tries.load(Ordering::Relaxed),
                        failed: matches!(event, JobEvent::Failed { .. }),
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
                role: role_words(call.role.id()),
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

/// "story keeper" for "story_keeper".
fn role_words(role: &str) -> String {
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
            focus: None,
        },
        duration_ms: None,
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

/// A checksum progress reporter for the speed test's screen.
fn check_progress<'a>(
    stop: &'a StopSignal,
    sink: &'a Sink,
) -> impl FnMut(&str, u64, u64) -> bool + 'a {
    move |name, done, total| {
        sink(Update::Progress(
            done as f32 / total.max(1) as f32,
            format!("checking {name}: {} of {}", gb(done), gb(total)),
        ));
        !stop.is_requested()
    }
}

/// Checks (once) and opens a director's model file.
fn open_checked(
    store: &Store,
    file: &'static str,
    stop: &StopSignal,
    sink: &Sink,
) -> Result<Option<EngineFile>, String> {
    crate::models::open_file(store, file, &mut check_progress(stop, sink))
}

/// Paints the test shots with one picture model. `None` when stopped.
#[allow(clippy::too_many_arguments)]
fn run_pictures(
    paths: &Paths,
    store: &Store,
    platform: &dyn Platform,
    c: &Candidate,
    setup: PictureSetup,
    (script_from, requests): (String, Vec<PaintRequest>),
    threads: u32,
    stop: &StopSignal,
    sink: &Sink,
    live: &Arc<Live>,
    on_picture: &mut dyn FnMut(&PictureResult),
) -> Option<PictureResult> {
    let name = c.name.trim_end_matches(" (pictures)").to_string();
    let mut result = PictureResult {
        id: c.id.into(),
        name: c.name.into(),
        script_from,
        width: setup.width,
        height: setup.height,
        heat_before: platform.heat(),
        ..PictureResult::default()
    };
    // Kept open while the model works: picked files are read through it.
    let (files, _open) =
        match crate::models::open_picture_files(store, &setup, &mut check_progress(stop, sink)) {
            Ok(Some(f)) => f,
            Ok(None) => return None,
            Err(e) => {
                result.error = Some(e);
                return Some(result);
            }
        };
    sink(Update::Status(format!("Painting with {name}")));
    let watch = MemoryWatch::start();
    let current = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    let total = requests.len();
    let mut model = SdImageModel::new(name.clone(), setup, files, threads, stop.clone())
        .with_progress({
            let (sink, live, current) = (sink.clone(), live.clone(), current.clone());
            let mut painted = false;
            Box::new(move |stage, done, steps| {
                let pic = current.load(Ordering::Relaxed);
                let what = format!("picture {pic} of {total}");
                match stage {
                    ImageStage::Loading => live.progress(
                        &format!("{what}: loading the model"),
                        u64::from(done),
                        u64::from(steps),
                        "tensors",
                    ),
                    ImageStage::Sampling => {
                        painted = done >= steps;
                        live.progress(
                            &format!("{what}: painting"),
                            u64::from(done),
                            u64::from(steps),
                            "steps",
                        );
                        sink(Update::Progress(
                            ((pic - 1) as f32 + done as f32 / steps.max(1) as f32)
                                / total.max(1) as f32,
                            String::new(),
                        ));
                    }
                    ImageStage::Other if painted => {
                        live.step(&format!("{what}: finishing the picture"));
                    }
                    ImageStage::Other => live.step(&format!("{what}: reading the prompt")),
                }
            })
        });
    let log = model.log();
    let loaded = model.load();
    if let Err(e) = loaded {
        result.error = Some(e.to_string());
    } else {
        for (i, request) in requests.iter().enumerate() {
            current.store(i + 1, Ordering::Relaxed);
            live.step(&format!("picture {} of {total}: starting", i + 1));
            sink(Update::Progress(
                i as f32 / total.max(1) as f32,
                String::new(),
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
                        // Saved now: if Android stops the app on the next
                        // picture, this one is kept.
                        result.peak_memory = result.peak_memory.max(measure::rss_bytes());
                        on_picture(&result);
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

    fn test_store(paths: &Paths) -> Store {
        Store::new(
            paths.models.parent().unwrap(),
            Arc::new(crate::models::docs::DirDocs),
        )
    }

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
        let store = test_store(&paths);
        let e = run(&paths, &store, &HostPlatform, &["gemma4_e2b"], &stop, &sink).unwrap_err();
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
        std::fs::create_dir_all(&paths.dir).unwrap();
        let stop = StopSignal::new();
        let steps = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink: Sink = Arc::new({
            let steps = steps.clone();
            move |u| {
                if let Update::Live(Some(run)) = &u
                    && let Ok(mut steps) = steps.lock()
                    && !run.step.is_empty()
                    && steps.last() != Some(&run.step)
                {
                    steps.push(run.step.clone());
                }
                eprintln!("{u:?}");
            }
        });
        let live = Live::start(
            &paths,
            Running {
                id: "tiny".into(),
                ..Running::default()
            },
            &sink,
        );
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
            &live,
        )
        .unwrap();
        eprintln!("{d:?}");
        // The live record followed the model: loading, reading, writing.
        let seen = steps.lock().unwrap().clone();
        assert_eq!(seen.first().map(String::as_str), Some("loading the model"));
        assert!(
            seen.iter().any(|s| s == "reader: reading the prompt"),
            "{seen:?}"
        );
        assert!(
            seen.iter().any(|s| s == "reader: writing the answer"),
            "{seen:?}"
        );
        let last = live.snapshot();
        assert!(last.done > 0 && last.unit == "tokens", "{last:?}");
        // It was saved for the next start, and taken once.
        assert_eq!(take_live(&paths).map(|r| r.id), Some("tiny".into()));
        assert!(take_live(&paths).is_none());
        assert!(!d.steps.is_empty(), "step times are kept");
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
        std::fs::create_dir_all(paths.dir.join("pictures")).unwrap();
        let inputs = picture_requests(&paths, &Results::default(), setup.width, setup.height);
        let p = run_pictures(
            &paths,
            &test_store(&paths),
            &HostPlatform,
            c,
            setup,
            inputs,
            2,
            &stop,
            &sink,
            &live,
            &mut |_| {},
        )
        .unwrap();
        eprintln!("{p:?}");
        assert!(!p.ok);
        assert!(p.error.is_some());
        start_over(&paths).unwrap();
    }

    #[test]
    fn lightest_first_and_flux_klein_last() {
        let order: Vec<&str> = test_order(
            &[
                "gemma4_e2b",
                "qwen3_4b",
                "flux2_klein_4b",
                "realistic_vision_lcm",
            ],
            &Results::default(),
        )
        .iter()
        .map(|c| c.id)
        .collect();
        assert_eq!(
            order,
            [
                "qwen3_4b",
                "gemma4_e2b",
                "realistic_vision_lcm",
                "flux2_klein_4b"
            ]
        );
        // Tested models are not run again.
        let mut r = Results::default();
        r.directors.push(DirectorResult {
            id: "qwen3_4b".into(),
            ..DirectorResult::default()
        });
        assert_eq!(test_order(&["qwen3_4b"], &r).len(), 0);
    }

    /// A platform that says how the app last ended.
    struct Ended(ExitInfo);

    impl Platform for Ended {
        fn device(&self) -> Result<crate::platform::DeviceReport, String> {
            HostPlatform.device()
        }
        fn heat(&self) -> Heat {
            Heat::default()
        }
        fn copy(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn keep_screen_on(&self, _: bool) {}
        fn last_exit(&self) -> ExitInfo {
            self.0.clone()
        }
        fn download_start(
            &self,
            file: &storyfilm_domain::models::ModelFile,
            dest: &crate::platform::DownloadDest,
        ) -> Result<crate::platform::DownloadStatus, String> {
            HostPlatform.download_start(file, dest)
        }
        fn download_status(&self, id: &str) -> Result<crate::platform::DownloadStatus, String> {
            HostPlatform.download_status(id)
        }
        fn download_cancel(&self, _: &str) {}
    }

    fn killed_during(id: &str) -> Results {
        Results {
            current: Some(Running {
                id: id.into(),
                started_ms: 1_000,
                ..Running::default()
            }),
            ..Results::default()
        }
    }

    fn exit(reason: i32, description: &str) -> ExitInfo {
        ExitInfo {
            reason,
            timestamp_ms: 2_000,
            rss_kb: 5_200_000,
            description: description.into(),
            ..ExitInfo::default()
        }
    }

    #[test]
    fn killed_for_memory_is_marked_and_skipped() {
        // Low memory (3), a kill signal (2) and "not known" all count as memory.
        for info in [exit(3, ""), exit(2, ""), ExitInfo::default()] {
            let mut r = killed_during("flux2_klein_4b");
            let msg = recover(&mut r, &Ended(info), None).unwrap();
            assert!(msg.contains("failed: memory"), "{msg}");
            assert!(r.current.is_none());
            let p = &r.pictures[0];
            assert!(!p.ok && p.error.as_deref().unwrap().starts_with("failed: memory"));
            assert!(
                test_order(&["flux2_klein_4b"], &r).is_empty(),
                "never retried"
            );
            assert!(r.report().contains("failed: memory"));
        }
        // Pictures painted before the kill are kept.
        let mut r = killed_during("flux2_klein_4b");
        put_picture(
            &mut r,
            PictureResult {
                id: "flux2_klein_4b".into(),
                shots: vec![PictureShot::default()],
                ..PictureResult::default()
            },
        );
        recover(&mut r, &Ended(exit(3, "")), None).unwrap();
        assert_eq!(r.pictures.len(), 1);
        assert_eq!(r.pictures[0].shots.len(), 1);
        assert!(r.pictures[0].error.is_some());
    }

    #[test]
    fn crashes_fail_and_closing_twice_fails() {
        let mut r = killed_during("gemma4_e2b");
        let msg = recover(&mut r, &Ended(exit(5, "signal 11")), None).unwrap();
        assert!(msg.contains("failed: crashed (signal 11)"), "{msg}");
        assert!(!r.directors[0].ok);

        // Swiped away by the person: one more try, then failed.
        let mut r = killed_during("qwen3_4b");
        let msg = recover(&mut r, &Ended(exit(10, "")), None).unwrap();
        assert!(msg.contains("Press Run to test it again"), "{msg}");
        assert_eq!(test_order(&["qwen3_4b"], &r).len(), 1);
        r.current = Some(Running {
            id: "qwen3_4b".into(),
            started_ms: 1_000,
            ..Running::default()
        });
        let msg = recover(&mut r, &Ended(exit(13, "remove task")), None).unwrap();
        assert!(msg.contains("closed twice"), "{msg}");
        assert!(test_order(&["qwen3_4b"], &r).is_empty());

        // Nothing was running: nothing to do.
        assert!(recover(&mut Results::default(), &HostPlatform, None).is_none());
    }

    #[test]
    fn an_older_exit_does_not_blame_the_model() {
        // The app last ended (a crash) before this model started, so the
        // reason is not known: treated as memory, never retried.
        let mut r = killed_during("gemma4_e2b");
        r.current.as_mut().unwrap().started_ms = 5_000;
        let msg = recover(&mut r, &Ended(exit(5, "old crash")), None).unwrap();
        assert!(msg.contains("failed: memory"), "{msg}");
    }

    #[test]
    fn a_kill_says_where_the_model_was() {
        let mut r = killed_during("qwen3_4b");
        let live = Running {
            id: "qwen3_4b".into(),
            started_ms: 1_000,
            name: "Qwen3 4B (director)".into(),
            step: "director: writing the answer".into(),
            step_started_ms: 120_000,
            done: 412,
            unit: "tokens".into(),
            speed: 7.9,
            last_progress_ms: 186_000,
            ..Running::default()
        };
        let msg = recover(&mut r, &Ended(exit(3, "")), Some(live.clone())).unwrap();
        assert!(
            msg.contains(
                "Last seen: director: writing the answer, 412 tokens · 7.9 tokens/s, 3 min 5 s in."
            ),
            "{msg}"
        );
        // A record from another model (or an older run) is not used.
        let mut r = killed_during("gemma4_e2b");
        let msg = recover(&mut r, &Ended(exit(3, "")), Some(live)).unwrap();
        assert!(!msg.contains("Last seen"), "{msg}");
    }

    #[test]
    fn live_record_measures_speed_and_saves() {
        let paths = temp("live");
        std::fs::create_dir_all(&paths.dir).unwrap();
        let sent = Arc::new(Mutex::new(0usize));
        let sink: Sink = Arc::new({
            let sent = sent.clone();
            move |u| {
                if matches!(u, Update::Live(_)) {
                    *sent.lock().unwrap() += 1;
                }
            }
        });
        let live = Live::start(
            &paths,
            Running {
                id: "x".into(),
                started_ms: now_ms(),
                ..Running::default()
            },
            &sink,
        );
        live.progress("director: writing the answer", 1, 0, "tokens");
        // Many updates at once reach the screen only a few times.
        for n in 2..=200 {
            live.progress("director: writing the answer", n, 0, "tokens");
        }
        assert!(*sent.lock().unwrap() < 10, "throttled");
        let run = live.snapshot();
        assert_eq!(run.done, 200);
        assert_eq!(run.speed, 0.0, "no speed before a second has passed");
        // A new step starts again from zero.
        live.progress("story keeper: reading the prompt", 0, 3000, "tokens");
        let run = live.snapshot();
        assert_eq!((run.done, run.total), (0, 3000));
        assert_eq!(run.progress_words().as_deref(), Some("0 of 3000 tokens"));
        live.finish();
        assert!(take_live(&paths).is_none(), "finished: nothing left behind");
        start_over(&paths).unwrap();
    }
}
