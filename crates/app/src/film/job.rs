//! Makes one film from picked pictures, on its own thread, and keeps its
//! state for the whole app process: the screen can close and open again
//! (or the person can leave the app) and still see the progress.
//!
//! Files, under the app's storage folder:
//!
//! ```text
//! film/draft.json     the pictures and choices on the film screen
//! film/pictures/      the picked pictures (SFIM)
//! film/plan.json      what the film being made was made from
//! film/last.json      facts about the last finished film
//! film/work/          scratch files while encoding
//! projects/film/      the film project (shots, clips, film.mp4)
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use storyfilm_adapter_fake::{FakeOptions, FakeWorld, fake_ports};
use storyfilm_adapter_film::{FilmRenderer, framing};
use storyfilm_adapter_fs::FileStore;
use storyfilm_application::job::FilmSummary;
use storyfilm_application::media::{Frame, Image};
use storyfilm_application::picture_film::{self, PictureShot};
use storyfilm_application::{
    JobEvent, JobOutcome, PortError, ProjectStore, RenderRequest, Renderer, StopSignal, run_job,
};
use storyfilm_domain::{CameraMove, Focus, Language, Step, TimeOfDay, VideoSettings, Weather};

use crate::platform::{Heat, Platform};

/// Films are made at 720p, 30 frames a second.
pub const VIDEO: VideoSettings = VideoSettings::HD_720;
pub const PROJECT_ID: &str = "film";

/// One picture and what the person chose for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShotDraft {
    pub picture: PathBuf,
    pub camera: CameraMove,
    pub weather: Weather,
    pub time: TimeOfDay,
    pub ms: u32,
    #[serde(default)]
    pub caption: String,
}

impl ShotDraft {
    /// Varied but calm defaults for the `n`th picture.
    pub fn new(picture: PathBuf, n: usize) -> Self {
        const MOVES: [CameraMove; 6] = [
            CameraMove::SlowPush,
            CameraMove::PanRight,
            CameraMove::Drift,
            CameraMove::SlowPull,
            CameraMove::PanLeft,
            CameraMove::TiltUp,
        ];
        Self {
            picture,
            camera: MOVES[n % MOVES.len()],
            weather: Weather::Clear,
            time: TimeOfDay::Morning,
            ms: 4_000,
            caption: String::new(),
        }
    }
}

/// Everything on the film screen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub language: Language,
    pub shots: Vec<ShotDraft>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            language: Language::Malayalam,
            shots: Vec::new(),
        }
    }
}

impl Draft {
    pub fn total_ms(&self) -> u32 {
        self.shots.iter().map(|s| s.ms).sum()
    }
}

/// Where the film's files are.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub dir: PathBuf,
}

impl Paths {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            dir: root.join("film"),
        }
    }
    pub fn pictures(&self) -> PathBuf {
        self.dir.join("pictures")
    }
    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }
    fn draft(&self) -> PathBuf {
        self.dir.join("draft.json")
    }
    fn plan(&self) -> PathBuf {
        self.dir.join("plan.json")
    }
    fn last(&self) -> PathBuf {
        self.dir.join("last.json")
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp-write");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
    .and_then(|()| std::fs::rename(&tmp, path))
    .map_err(|e| format!("could not save {}: {e}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub fn load_draft(paths: &Paths) -> Draft {
    let mut draft: Draft = read_json(&paths.draft()).unwrap_or_default();
    // A picture deleted outside the app is dropped, not an error later.
    draft.shots.retain(|s| s.picture.is_file());
    draft
}

pub fn save_draft(paths: &Paths, draft: &Draft) -> Result<(), String> {
    write_json(&paths.draft(), draft)
}

/// Facts about a finished film, for the screen and Copy results.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilmResult {
    pub path: String,
    pub shots: u32,
    pub frames: u32,
    pub duration_ms: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bytes: u64,
    pub language: String,
    /// Wall-clock time to make it (this run; earlier stopped runs not
    /// counted), and per shot rendered in this run.
    pub render_s: f64,
    pub shot_s: Vec<f64>,
    /// True when an earlier stopped run had already made some shots.
    pub resumed: bool,
    /// Most memory the app used (Linux VmHWM), in MB.
    pub peak_memory_mb: Option<u64>,
    pub heat_before: Heat,
    pub heat_after: Heat,
    /// The phone's own player reading the file (`FilmEncoder.probe`).
    pub check: Option<Value>,
    /// Whether this phone's fonts join Malayalam and Hindi letters.
    pub captions: Option<Value>,
    /// When it was finished, ms since 1970.
    pub finished_at_ms: u64,
}

impl FilmResult {
    pub fn size_words(&self) -> String {
        format!("{:.1} MB", self.bytes as f64 / 1_000_000.0)
    }

    /// Short facts for the screen.
    pub fn summary(&self) -> String {
        format!(
            "{} shots, {:.1} s, {}×{}, {}. Made in {:.0} s.",
            self.shots,
            f64::from(self.duration_ms) / 1000.0,
            self.width,
            self.height,
            self.size_words(),
            self.render_s
        )
    }

    /// Every fact, for Copy results.
    pub fn report(&self) -> String {
        let mut out = vec![
            "StoryFilm film".to_string(),
            format!(
                "Film: {} shots, {:.1} s, {} frames, {}×{} at {} fps, {}",
                self.shots,
                f64::from(self.duration_ms) / 1000.0,
                self.frames,
                self.width,
                self.height,
                self.fps,
                self.size_words()
            ),
        ];
        let film_s = f64::from(self.duration_ms) / 1000.0;
        if self.render_s > 0.0 {
            out.push(format!(
                "Render time: {:.1} s ({:.2} s per second of film, {:.1} frames/s){}",
                self.render_s,
                self.render_s / film_s.max(0.001),
                f64::from(self.frames) / self.render_s,
                if self.resumed {
                    " — carried on from a stopped run"
                } else {
                    ""
                }
            ));
        }
        if !self.shot_s.is_empty() {
            let each: Vec<String> = self.shot_s.iter().map(|s| format!("{s:.1}")).collect();
            out.push(format!("Per shot (s): {}", each.join(", ")));
        }
        if let Some(mb) = self.peak_memory_mb {
            out.push(format!("Memory peak: {mb} MB"));
        }
        out.push(format!(
            "Heat: {} → {}",
            self.heat_before.summary(),
            self.heat_after.summary()
        ));
        if let Some(c) = &self.check {
            out.push(format!("Player check: {c}"));
        }
        if let Some(c) = &self.captions {
            out.push(format!("Caption fonts: {c}"));
        }
        out.push(format!("Captions: {}", self.language));
        out.push(format!("File: {}", self.path));
        out.join("\n")
    }
}

pub fn load_last(paths: &Paths) -> Option<FilmResult> {
    read_json::<FilmResult>(&paths.last()).filter(|r| Path::new(&r.path).is_file())
}

// ---- The running film, shared by the whole process -------------------

/// What the screen shows while a film is made.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub running: bool,
    pub stopping: bool,
    /// "Shot 2 of 4: frame 40 of 120".
    pub words: String,
    /// 0 to 1, or below 0 when not known.
    pub progress: f32,
    pub elapsed_s: f64,
    /// Plain words; set when the last run failed.
    pub error: Option<String>,
    /// The last run stopped before the end.
    pub stopped: bool,
    /// Set when a film was finished in this process.
    pub finished: Option<FilmResult>,
}

#[derive(Default)]
struct Shared {
    status: Status,
    started: Option<Instant>,
    stop: StopSignal,
}

fn shared() -> MutexGuard<'static, Shared> {
    static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
    SHARED
        .get_or_init(|| Mutex::new(Shared::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Frame counters the renderer updates, read by the screen.
struct Counters {
    shot: AtomicU32,
    shots: AtomicU32,
    frame: AtomicU32,
    frames: AtomicU32,
    /// Frames of the whole film drawn so far (this run).
    done: AtomicU32,
    total: AtomicU32,
}

fn counters() -> &'static Counters {
    static C: Counters = Counters {
        shot: AtomicU32::new(0),
        shots: AtomicU32::new(0),
        frame: AtomicU32::new(0),
        frames: AtomicU32::new(0),
        done: AtomicU32::new(0),
        total: AtomicU32::new(0),
    };
    &C
}

pub fn status() -> Status {
    let s = shared();
    let mut status = s.status.clone();
    if status.running {
        let c = counters();
        let (shot, shots) = (
            c.shot.load(Ordering::Relaxed),
            c.shots.load(Ordering::Relaxed),
        );
        let (frame, frames) = (
            c.frame.load(Ordering::Relaxed),
            c.frames.load(Ordering::Relaxed),
        );
        let (done, total) = (
            c.done.load(Ordering::Relaxed),
            c.total.load(Ordering::Relaxed),
        );
        if shot > 0 && status.words.is_empty() {
            status.words = format!("Shot {shot} of {shots}: frame {frame} of {frames}");
        }
        status.progress = if total > 0 {
            done as f32 / total as f32
        } else {
            -1.0
        };
        status.elapsed_s = s.started.map_or(0.0, |t| t.elapsed().as_secs_f64());
    }
    status
}

/// Asks the running film to stop after the current frame. Shots already
/// made are kept; Make film carries on from there.
pub fn stop() {
    let mut s = shared();
    if s.status.running {
        s.stop.request();
        s.status.stopping = true;
    }
}

/// Counts frames on their way to the encoder, and updates the progress
/// notification about once a second.
struct Counting {
    inner: FilmRenderer,
    platform: Arc<dyn Platform>,
    shot_times: Arc<Mutex<Vec<f64>>>,
}

impl Renderer for Counting {
    fn render_shot(
        &mut self,
        req: &RenderRequest<'_>,
        sink: &mut dyn FnMut(&Frame) -> Result<(), PortError>,
    ) -> Result<u32, PortError> {
        let c = counters();
        c.shot.store(req.shot.shot, Ordering::Relaxed);
        c.frame.store(0, Ordering::Relaxed);
        c.frames
            .store(req.video.frames_for(req.duration_ms), Ordering::Relaxed);
        shared().status.words.clear();
        let started = Instant::now();
        let platform = self.platform.clone();
        let mut last_note = Instant::now();
        let result = self.inner.render_shot(req, &mut |frame| {
            sink(frame)?;
            c.frame.store(frame.index + 1, Ordering::Relaxed);
            let done = c.done.fetch_add(1, Ordering::Relaxed) + 1;
            if last_note.elapsed().as_millis() >= 1_000 {
                last_note = Instant::now();
                let total = c.total.load(Ordering::Relaxed).max(1);
                notify(
                    platform.as_ref(),
                    &format!(
                        "Shot {} of {}",
                        req.shot.shot,
                        c.shots.load(Ordering::Relaxed)
                    ),
                    (u64::from(done) * 1000 / u64::from(total)) as i32,
                );
            }
            Ok(())
        });
        if result.is_ok()
            && let Ok(mut t) = self.shot_times.lock()
        {
            t.push(started.elapsed().as_secs_f64());
        }
        result
    }
}

fn notify(platform: &dyn Platform, text: &str, progress: i32) {
    let _ = platform.bridge(
        "film_service_update",
        json!({ "title": "Making your film", "text": text, "progress": progress }),
    );
}

/// Most memory this process has used, in MB (Linux and Android).
pub fn peak_memory_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

/// The film's plan: what it is made from. Same plan, same film, so a
/// stopped film carries on instead of starting again.
#[derive(Serialize, Deserialize, PartialEq)]
struct Plan {
    draft: Draft,
    video: VideoSettings,
}

/// Starts making the film for `draft`. Returns at once; poll [`status`].
pub fn start(root: &Path, platform: Arc<dyn Platform>, draft: Draft) -> Result<(), String> {
    if draft.shots.is_empty() {
        return Err("Add some pictures first.".into());
    }
    let claim = crate::busy::claim("a film is being made")?;
    {
        let mut s = shared();
        if s.status.running {
            return Err("A film is being made already.".into());
        }
        s.stop = StopSignal::new();
        s.started = Some(Instant::now());
        s.status = Status {
            running: true,
            words: "Getting ready…".into(),
            progress: -1.0,
            ..Status::default()
        };
        let c = counters();
        for a in [&c.shot, &c.frame, &c.done, &c.total] {
            a.store(0, Ordering::Relaxed);
        }
    }
    let root = root.to_path_buf();
    let stop = shared().stop.clone();
    std::thread::Builder::new()
        .name("film".into())
        .spawn(move || {
            let outcome = make(&root, platform.clone(), &draft, &stop);
            drop(claim);
            let mut s = shared();
            s.status.running = false;
            s.status.stopping = false;
            s.status.words.clear();
            s.status.progress = -1.0;
            match outcome {
                Ok(Some(result)) => {
                    let _ = platform.bridge(
                        "film_service_stop",
                        json!({ "title": "Your film is ready", "text": result.summary() }),
                    );
                    s.status.finished = Some(result);
                }
                Ok(None) => {
                    let _ = platform.bridge(
                        "film_service_stop",
                        json!({ "title": "Film stopped", "text": "Open StoryFilm and press Make film to carry on." }),
                    );
                    s.status.stopped = true;
                }
                Err(e) => {
                    log::error!("film failed: {e}");
                    let _ = platform.bridge(
                        "film_service_stop",
                        json!({ "title": "The film could not be made", "text": e }),
                    );
                    s.status.error = Some(e);
                }
            }
        })
        .map_err(|e| {
            shared().status.running = false;
            format!("could not start: {e}")
        })?;
    Ok(())
}

/// Makes (or carries on) the film. `Ok(None)` when stopped.
fn make(
    root: &Path,
    platform: Arc<dyn Platform>,
    draft: &Draft,
    stop: &StopSignal,
) -> Result<Option<FilmResult>, String> {
    let paths = Paths::new(root);
    let started = Instant::now();
    let heat_before = platform.heat();
    if let Err(e) = platform.bridge(
        "film_service_start",
        json!({ "title": "Making your film", "text": "Getting ready…" }),
    ) {
        log::info!("no background service: {e}");
    }
    let mut store = FileStore::open(root).map_err(|e| e.to_string())?;
    let plan = Plan {
        draft: draft.clone(),
        video: VIDEO,
    };
    let same_plan = read_json::<Plan>(&paths.plan()).is_some_and(|p| p == plan);
    let resumable = same_plan
        && store
            .load_project(PROJECT_ID)
            .ok()
            .flatten()
            .is_some_and(|p| !p.is_finished());
    if !resumable {
        let mut pictures = Vec::with_capacity(draft.shots.len());
        let mut focus = Vec::with_capacity(draft.shots.len());
        for (i, s) in draft.shots.iter().enumerate() {
            let bytes = std::fs::read(&s.picture)
                .map_err(|e| format!("Picture {} could not be read: {e}", i + 1))?;
            let img = Image::from_bytes(&bytes)
                .map_err(|e| format!("Picture {} could not be read: {e}", i + 1))?;
            let (img, f) = frame(i, img, faces_focus(&s.picture));
            pictures.push(img);
            focus.push(f);
        }
        let shots: Vec<PictureShot> = draft
            .shots
            .iter()
            .zip(focus)
            .map(|(s, focus)| PictureShot {
                camera: s.camera,
                weather: s.weather,
                time: s.time,
                ms: s.ms,
                caption: s.caption.clone(),
                focus,
            })
            .collect();
        let script = picture_film::script(draft.language, &shots);
        picture_film::prepare(
            &mut store,
            PROJECT_ID,
            "My film",
            draft.language,
            VIDEO,
            &script,
            &pictures,
        )
        .map_err(|e| e.to_string())?;
        write_json(&paths.plan(), &plan)?;
    }
    let project = store
        .load_project(PROJECT_ID)
        .map_err(|e| e.to_string())?
        .ok_or("the film project is missing")?;
    let resumed = project.progress.shots_done(Step::RenderClips) > 0;
    {
        let c = counters();
        let shots = draft.shots.len() as u32;
        c.shots.store(shots, Ordering::Relaxed);
        let total: u32 = draft.shots.iter().map(|s| VIDEO.frames_for(s.ms)).sum();
        c.total.store(total, Ordering::Relaxed);
    }

    let shot_times = Arc::new(Mutex::new(Vec::new()));
    let mut ports = fake_ports(&FakeWorld::new(), FakeOptions::default());
    ports.renderer = Box::new(Counting {
        inner: FilmRenderer::new(),
        platform: platform.clone(),
        shot_times: shot_times.clone(),
    });
    install_phone_ports(&mut ports, &platform, &paths);

    let outcome = run_job(PROJECT_ID, &mut ports, &mut store, stop, &mut |e| {
        log::info!("film: {e:?}");
        if e == JobEvent::Started(Step::JoinVideo) {
            shared().status.words = "Putting the shots together…".into();
            notify(platform.as_ref(), "Putting the shots together", 1000);
        }
    })
    .map_err(|e| e.to_string())?;
    let summary = match outcome {
        JobOutcome::Finished(summary) => summary,
        JobOutcome::Stopped { .. } => return Ok(None),
    };
    let render_s = started.elapsed().as_secs_f64();
    finish(&paths, &store, platform.as_ref(), draft, summary, |r| {
        r.render_s = render_s;
        r.resumed = resumed;
        r.shot_s = shot_times.lock().map(|t| t.clone()).unwrap_or_default();
        r.heat_before = heat_before;
    })
    .map(Some)
}

/// The phone's encoder and caption painter; the fakes on the build
/// machine (its tests check the job, not the video).
#[cfg_attr(not(target_os = "android"), allow(unused_variables))]
fn install_phone_ports(
    ports: &mut storyfilm_application::Ports,
    platform: &Arc<dyn Platform>,
    paths: &Paths,
) {
    #[cfg(target_os = "android")]
    {
        ports.encoder = Box::new(super::encoder::PhoneEncoder::new(
            platform.clone(),
            &paths.work(),
        ));
        ports.captions = Box::new(super::captions::PhoneCaptions::new(
            platform.clone(),
            &paths.work(),
        ));
    }
}

fn finish(
    paths: &Paths,
    store: &FileStore,
    platform: &dyn Platform,
    draft: &Draft,
    summary: FilmSummary,
    fill: impl FnOnce(&mut FilmResult),
) -> Result<FilmResult, String> {
    let path = store
        .file_path(PROJECT_ID, &summary.file)
        .map_err(|e| e.to_string())?;
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let check = platform
        .bridge("video_probe", json!({ "path": path.to_string_lossy() }))
        .map_err(|e| log::warn!("video check: {e}"))
        .ok();
    let captions = platform
        .bridge("caption_check", json!({}))
        .map_err(|e| log::warn!("caption check: {e}"))
        .ok();
    let mut result = FilmResult {
        path: path.to_string_lossy().into_owned(),
        shots: summary.shots,
        frames: summary.frames,
        duration_ms: summary.duration_ms,
        width: VIDEO.width,
        height: VIDEO.height,
        fps: VIDEO.fps,
        bytes,
        language: draft.language.code().into(),
        peak_memory_mb: peak_memory_mb(),
        heat_after: platform.heat(),
        check,
        captions,
        finished_at_ms: crate::speedtest::results::now_ms(),
        ..FilmResult::default()
    };
    fill(&mut result);
    log::info!("film ready: {}", result.report().replace('\n', " | "));
    write_json(&paths.last(), &result)?;
    // The scratch folder is only needed while encoding.
    let _ = std::fs::remove_dir_all(paths.work());
    Ok(result)
}

/// How picture `i` is framed: around its faces if any were found; a tall
/// picture without faces is shown whole with soft sides (D30); anything
/// else as it is.
fn frame(i: usize, img: Image, faces: Option<Focus>) -> (Image, Option<Focus>) {
    let n = i + 1;
    match faces {
        Some(f) => {
            log::info!(
                "picture {n}: keeping faces in view ({}‰ to {}‰ across, {}‰ to {}‰ down)",
                f.left,
                f.right,
                f.top,
                f.bottom
            );
            (img, Some(f))
        }
        None if framing::is_tall(&img) => {
            log::info!(
                "picture {n}: tall ({}×{}), no faces found: shown whole with soft sides",
                img.width,
                img.height
            );
            let (img, f) = framing::show_whole(&img);
            (img, Some(f))
        }
        None => {
            log::info!("picture {n}: no faces found");
            (img, None)
        }
    }
}

/// Where the faces are in `picture`: Android writes them next to it when
/// the picture comes in (`<name>.faces.json`, `{"faces": [[left, top,
/// right, bottom], …]}`, 0 to 1). None when there is no such file or no
/// face in it.
pub fn faces_focus(picture: &Path) -> Option<Focus> {
    let bytes = std::fs::read(faces_path(picture)).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let faces: Vec<[f32; 4]> = v
        .get("faces")?
        .as_array()?
        .iter()
        .filter_map(|f| {
            let a = f.as_array()?;
            let n = |i: usize| a.get(i).and_then(Value::as_f64).map(|x| x as f32);
            // Android's detector says how sure it is (0 to 1); older
            // files had only sure faces and no number.
            let sure = n(4).unwrap_or(1.0);
            (sure >= MIN_FACE_CONFIDENCE).then_some([n(0)?, n(1)?, n(2)?, n(3)?])
        })
        .collect();
    Focus::around_faces(&faces)
}

/// Faces the detector is less sure of are left out (Android's own
/// threshold is 0.4; a missed face only means the old framing).
pub const MIN_FACE_CONFIDENCE: f32 = 0.3;

/// `picked-1-0.img` → `picked-1-0.faces.json`.
pub fn faces_path(picture: &Path) -> PathBuf {
    picture.with_extension("faces.json")
}

/// The test film (emulator test, and the "test pictures" button): three
/// pictures, a different camera, weather and light for each, and captions
/// in Malayalam, Hindi and English. In the test build on the phone the
/// pictures are photos shipped with it (painted with Realistic Vision on
/// the build machine); in a release build, on the build machine, or if
/// those cannot be read, drawn ones (D29).
pub fn test_draft(paths: &Paths, platform: &dyn Platform) -> Result<Draft, String> {
    let dir = paths.pictures();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let photos: Vec<PathBuf> = platform
        .bridge("test_pictures", json!({ "dir": dir.to_string_lossy() }))
        .ok()
        .and_then(|v| {
            v.as_array().map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from)
                    .collect()
            })
        })
        .unwrap_or_default();
    for (i, p) in photos.iter().enumerate() {
        let found =
            std::fs::read_to_string(faces_path(p)).unwrap_or_else(|e| format!("none ({e})"));
        log::info!(
            "test picture {}: faces file: {}",
            i + 1,
            found.chars().take(700).collect::<String>()
        );
    }
    let with_faces = photos.iter().filter(|p| faces_focus(p).is_some()).count();
    log::info!(
        "test pictures: {} photos, {with_faces} with faces",
        photos.len()
    );
    let looks = [
        (
            CameraMove::SlowPush,
            Weather::Rain,
            TimeOfDay::Evening,
            "അമ്മു മഴയത്ത് വീട്ടിലേക്ക് ഓടി.",
        ),
        (
            CameraMove::PanRight,
            Weather::Fog,
            TimeOfDay::Dawn,
            "नदी के किनारे कोहरा छाया था।",
        ),
        (
            CameraMove::Drift,
            Weather::Clear,
            TimeOfDay::Night,
            "Home at last, by the warm lamp.",
        ),
    ];
    let mut shots = Vec::new();
    for (n, (camera, weather, time, caption)) in looks.into_iter().enumerate() {
        let path = match photos.get(n) {
            Some(p) if photos.len() == 3 && p.is_file() => p.clone(),
            _ => {
                let path = dir.join(format!("test-{n}.img"));
                if !path.is_file() {
                    let img = super::testpics::picture(n as u32, 1280, 720);
                    std::fs::write(&path, img.to_bytes()).map_err(|e| e.to_string())?;
                }
                path
            }
        };
        shots.push(ShotDraft {
            picture: path,
            camera,
            weather,
            time,
            ms: 2_000,
            caption: caption.into(),
        });
    }
    Ok(Draft {
        language: Language::Malayalam,
        shots,
    })
}

/// Blocks until the running film ends (tests only).
#[cfg(test)]
fn wait() -> Status {
    loop {
        let s = status();
        if !s.running {
            return s;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::HostPlatform;

    /// The film manager is one per process, and shares the one heavy-job
    /// slot with the painter, so these tests run in order.
    use crate::busy::TEST_LOCK as ONE_AT_A_TIME;

    fn temp_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("storyfilm-film-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn tall_pictures_keep_their_faces() {
        let tall = Image {
            width: 720,
            height: 1280,
            rgb: vec![90; 720 * 1280 * 3],
        };
        let face = Focus {
            left: 400,
            top: 100,
            right: 600,
            bottom: 300,
        };
        // Faces found: the picture as it is, aimed at them.
        let (img, f) = frame(0, tall.clone(), Some(face));
        assert_eq!((img.width, img.height, f), (720, 1280, Some(face)));
        // No faces: shown whole in a wide picture, its top kept in view.
        let (img, f) = frame(0, tall, None);
        assert_eq!((img.width, img.height), (1600, 900));
        assert_eq!(f.map(|f| f.top), Some(0));
        // A wide picture without faces: as it is.
        let wide = Image {
            width: 1280,
            height: 720,
            rgb: vec![90; 1280 * 720 * 3],
        };
        let (img, f) = frame(0, wide, None);
        assert_eq!((img.width, img.height, f), (1280, 720, None));
    }

    #[test]
    fn faces_written_by_android_become_the_focus() {
        let root = temp_root("faces");
        std::fs::create_dir_all(&root).unwrap();
        let picture = root.join("picked-1-0.img");
        assert_eq!(faces_path(&picture), root.join("picked-1-0.faces.json"));
        // No file, an empty list, or junk: no focus.
        assert_eq!(faces_focus(&picture), None);
        std::fs::write(faces_path(&picture), r#"{"faces": []}"#).unwrap();
        assert_eq!(faces_focus(&picture), None);
        std::fs::write(faces_path(&picture), "not json").unwrap();
        assert_eq!(faces_focus(&picture), None);
        std::fs::write(
            faces_path(&picture),
            r#"{"faces": [[0.4, 0.2, 0.6, 0.35, 0.9]], "detector": "android"}"#,
        )
        .unwrap();
        let f = faces_focus(&picture).unwrap();
        assert_eq!((f.left, f.top, f.right, f.bottom), (360, 125, 640, 395));
        // Unsure faces are left out; sure ones count.
        std::fs::write(
            faces_path(&picture),
            r#"{"faces": [[0.1, 0.1, 0.2, 0.2, 0.1], [0.4, 0.2, 0.6, 0.35, 0.31]]}"#,
        )
        .unwrap();
        let f = faces_focus(&picture).unwrap();
        assert_eq!((f.left, f.top, f.right, f.bottom), (360, 125, 640, 395));
        std::fs::write(
            faces_path(&picture),
            r#"{"faces": [[0.1, 0.1, 0.2, 0.2, 0.29]]}"#,
        )
        .unwrap();
        assert_eq!(faces_focus(&picture), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn short(mut draft: Draft) -> Draft {
        for s in &mut draft.shots {
            s.ms = 1_500;
        }
        draft
    }

    #[test]
    fn makes_the_test_film_and_saves_its_facts() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let root = temp_root("make");
        let paths = Paths::new(&root);
        let draft = short(test_draft(&paths, &HostPlatform).unwrap());
        start(&root, Arc::new(HostPlatform), draft.clone()).unwrap();
        let s = wait();
        assert!(s.error.is_none(), "{:?}", s.error);
        let r = s.finished.unwrap();
        assert_eq!(r.shots, 3);
        assert_eq!(r.frames, 3 * 45);
        assert_eq!(r.duration_ms, 4_500);
        assert!(r.bytes > 0 && Path::new(&r.path).is_file());
        assert_eq!(r.shot_s.len(), 3);
        assert!(r.report().contains("Render time"));
        // Saved for the next start (times may differ in the last digit).
        let last = load_last(&paths).unwrap();
        assert_eq!(
            (last.path.as_str(), last.frames),
            (r.path.as_str(), r.frames)
        );
        assert!((last.render_s - r.render_s).abs() < 1e-6);
        // The draft round-trips.
        save_draft(&paths, &draft).unwrap();
        assert_eq!(load_draft(&paths), draft);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_stopped_film_carries_on_where_it_stopped() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let root = temp_root("stop");
        let paths = Paths::new(&root);
        let draft = short(test_draft(&paths, &HostPlatform).unwrap());
        start(&root, Arc::new(HostPlatform), draft.clone()).unwrap();
        // Stop once the first shot is made.
        loop {
            if counters().shot.load(Ordering::Relaxed) >= 2 || !status().running {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        stop();
        let s = wait();
        assert!(s.stopped || s.finished.is_some());
        if s.stopped {
            start(&root, Arc::new(HostPlatform), draft).unwrap();
            let s = wait();
            let r = s.finished.expect("finished after carrying on");
            assert!(r.resumed);
            assert!(r.shot_s.len() < 3, "{:?}", r.shot_s);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn no_pictures_is_a_plain_error() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let root = temp_root("empty");
        let e = start(&root, Arc::new(HostPlatform), Draft::default()).unwrap_err();
        assert_eq!(e, "Add some pictures first.");
    }
}
