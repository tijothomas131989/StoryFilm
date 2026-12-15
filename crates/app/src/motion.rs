//! The motion test: one 2-second clip (16 frames at 8 a second, 384×384)
//! made on the phone with AnimateDiff v2 and Realistic Vision, optionally
//! with the "zoom in" camera MotionLoRA. stable-diffusion.cpp runs
//! AnimateDiff only through DGL scripts (`motion::ClipPlan`).
//!
//! It answers one question: can the phone do this, and how long does it
//! take? So it shows each step's time, an estimate of the time left,
//! memory and heat, and keeps a marker file while it runs: if Android
//! closes the app (often for memory), the next start says so plainly.
//!
//! Files, under the app's storage folder:
//!
//! ```text
//! motion/clip-….mp4    the clips
//! motion/last.json     facts about the last clip
//! motion/running.json  only while a clip is being made
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::json;
use storyfilm_adapter_engines::image::ImageStage;
use storyfilm_adapter_engines::motion::{Clip, ClipPlan, DglEngine};
use storyfilm_application::media::{Audio, Frame};
use storyfilm_application::{Encoder, StopSignal};
use storyfilm_domain::VideoSettings;

use crate::models::resident;
use crate::models::store::{EngineFile, Store};
use crate::platform::{Heat, Platform};
use crate::speedtest::measure::{CpuInfo, MemoryWatch, rss_bytes};
use crate::speedtest::plan::{Plan, gb};
use crate::speedtest::results::{duration, now_ms};
use crate::speedtest::{self, Update};

/// The picture model (its candidate also brings the LCM LoRA).
const PICTURE_CANDIDATE: &str = "realistic_vision_lcm";
const PICTURE: &str = "realistic_vision6_q8";
const LCM: &str = "lcm_lora_sd15";
const MOTION: &str = "animatediff_v2";
/// TAESD: the fast picture decoder, downloaded with the motion module.
const TINY: &str = "taesd";
const CAMERA: &str = "motionlora_zoom_in";

pub const WIDTH: u32 = 384;
pub const HEIGHT: u32 = 384;
pub const FRAMES: u32 = 16;
pub const FPS: u32 = 8;

const PROMPT: &str = "photo of a wooden fishing boat on a calm river in Kerala at sunset, \
coconut palms on the bank, gentle ripples, warm light, detailed, film grain";
const NEGATIVE: &str = "blurry, low quality, deformed, cartoon, drawing, text, watermark";

/// What to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// Add the "zoom in" camera MotionLoRA.
    pub camera: bool,
    /// Fast: the LCM LoRA, 6 steps, no negative prompt (about 7 times less
    /// work). Otherwise the reference settings: 20 steps, guidance 7.5.
    pub fast: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            camera: true,
            fast: true,
        }
    }
}

impl Choice {
    pub fn steps(self) -> u32 {
        if self.fast { 6 } else { 20 }
    }

    pub fn cfg(self) -> f32 {
        if self.fast { 1.0 } else { 7.5 }
    }

    /// One unit of work per step: the picture model runs once a step,
    /// twice with guidance.
    pub fn passes(self) -> u32 {
        self.steps() * if self.cfg() > 1.0 { 2 } else { 1 }
    }

    pub fn words(self) -> String {
        format!(
            "{}, {} steps{}",
            if self.fast { "Fast (LCM)" } else { "Reference" },
            self.steps(),
            if self.camera { ", camera zoom in" } else { "" }
        )
    }

    fn candidates(self) -> Vec<&'static str> {
        let mut c = vec![PICTURE_CANDIDATE, MOTION];
        if self.camera {
            c.push("motionlora_zoom_in");
        }
        c
    }

    /// The model files the clip reads.
    fn file_ids(self) -> Vec<&'static str> {
        let mut ids = vec![PICTURE, MOTION, TINY];
        if self.fast {
            ids.push(LCM);
        }
        if self.camera {
            ids.push(CAMERA);
        }
        ids
    }
}

/// Model files on the phone and what is still to download.
pub fn plan(store: &Store, choice: Choice, free_bytes: u64) -> Plan {
    Plan::new(store, &store.scan(), &choice.candidates(), free_bytes)
}

/// Every file with its size, licence and whether it is on the phone,
/// then what still has to download. Shown before anything starts.
pub fn files_words(plan: &Plan) -> String {
    let mut lines: Vec<String> = plan
        .files
        .iter()
        .map(|f| {
            // The name it has in the StoryFilm Models folder.
            let name = f.file.local_name();
            let state = if f.is_ready() {
                "on the phone"
            } else {
                "to download"
            };
            format!(
                "• {name}: {}, {}, {state}",
                gb(f.file.bytes),
                licence_words(f.file.licence)
            )
        })
        .collect();
    let need = plan.to_download();
    lines.push(if need == 0 {
        "Nothing to download.".to_string()
    } else if plan.fits() {
        format!("To download: {}, best on Wi-Fi.", gb(need))
    } else {
        format!("To download: {}. Not enough free space.", gb(need))
    });
    lines.join("\n")
}

fn licence_words(licence: &str) -> String {
    match licence {
        "CreativeML-OpenRAIL-M" => "OpenRAIL-M (testing only)".into(),
        "OpenRAIL++" => "OpenRAIL++".into(),
        other => other.into(),
    }
}

/// Facts about one clip, for the screen and Copy results.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionClip {
    pub path: PathBuf,
    pub choice: Option<Choice>,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fps: u32,
    pub prompt: String,
    pub seed: i64,
    pub threads: u32,
    /// Time downloading model files (0 when they were already there).
    pub download_s: f64,
    /// Checking the files' checksums.
    pub check_s: f64,
    /// From the start to the first finished step: loading and the first step.
    pub first_step_s: f64,
    /// Each step's time, the first one included.
    pub step_s: Vec<f64>,
    /// After the last step: decoding the pictures.
    pub decode_s: f64,
    /// Making the MP4.
    pub encode_s: f64,
    /// Everything, downloads not included.
    pub total_s: f64,
    pub peak_memory_mb: u64,
    pub heat_before: Heat,
    pub heat_after: Heat,
    /// How the engine opened the model files.
    pub files_words: String,
    pub finished_at_ms: u64,
}

impl MotionClip {
    /// The middle steps' average (the first one also loads the models).
    pub fn seconds_per_step(&self) -> f64 {
        let rest = if self.step_s.len() > 1 {
            &self.step_s[1..]
        } else {
            &self.step_s[..]
        };
        rest.iter().sum::<f64>() / rest.len().max(1) as f64
    }

    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} frames made in {} ({} a step) · memory peak {}",
            self.frames,
            duration(self.total_s),
            duration(self.seconds_per_step()),
            gb(self.peak_memory_mb * 1_000_000),
        );
        if self.heat_after.thermal_status.is_some() {
            s.push_str(&format!(" · phone {}", self.heat_after.status_words()));
        }
        s
    }

    pub fn report(&self) -> String {
        let choice = self.choice.unwrap_or_default();
        let steps: Vec<String> = self.step_s.iter().map(|s| format!("{s:.0}")).collect();
        let mut out = vec![
            "Motion test (AnimateDiff v2 + Realistic Vision 6)".to_string(),
            format!(
                "Clip: {}×{}, {} frames at {} a second ({:.1} s); {}; seed {}; {} threads",
                self.width,
                self.height,
                self.frames,
                self.fps,
                self.frames as f64 / self.fps.max(1) as f64,
                choice.words(),
                self.seed,
                self.threads
            ),
            format!(
                "Time: {:.0} s in all; checksums {:.0} s; loading and first step {:.0} s; {:.0} s a step after that; decoding {:.0} s; MP4 {:.1} s",
                self.total_s,
                self.check_s,
                self.first_step_s,
                self.seconds_per_step(),
                self.decode_s,
                self.encode_s
            ),
            format!("Steps (s): {}", steps.join(", ")),
            format!("Memory peak: {} MB", self.peak_memory_mb),
            format!(
                "Heat: {} → {}",
                self.heat_before.summary(),
                self.heat_after.summary()
            ),
            format!("Files: {}", self.files_words),
        ];
        if self.download_s > 0.0 {
            out.push(format!("Download: {:.0} s", self.download_s));
        }
        out.join("\n")
    }
}

/// Written at the start and after each step; removed at the end. Still
/// there at the next start: Android closed the app part way.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unfinished {
    pub choice: Option<Choice>,
    pub started_ms: u64,
    pub words: String,
    pub step_s: Vec<f64>,
    pub memory_mb: u64,
    pub heat: Heat,
}

impl Unfinished {
    pub fn words(&self) -> String {
        let at = if self.words.is_empty() {
            "at the start".to_string()
        } else {
            format!("at \"{}\"", self.words)
        };
        format!(
            "The last motion test did not finish: the app was closed {at}, using {} of memory. Android often closes an app that needs more memory than the phone can give. If it happens again, this phone cannot make the clip.",
            gb(self.memory_mb * 1_000_000)
        )
    }
}

fn dir(root: &Path) -> PathBuf {
    root.join("motion")
}

fn last_path(root: &Path) -> PathBuf {
    dir(root).join("last.json")
}

fn running_path(root: &Path) -> PathBuf {
    dir(root).join("running.json")
}

pub fn load_last(root: &Path) -> Option<MotionClip> {
    let c: MotionClip = serde_json::from_slice(&std::fs::read(last_path(root)).ok()?).ok()?;
    c.path.is_file().then_some(c)
}

/// A clip that was being made when the app was closed (not now).
pub fn unfinished(root: &Path) -> Option<Unfinished> {
    if status().running {
        return None;
    }
    serde_json::from_slice(&std::fs::read(running_path(root)).ok()?).ok()
}

pub fn forget_unfinished(root: &Path) {
    let _ = std::fs::remove_file(running_path(root));
}

fn write_json<T: Serialize>(path: &Path, value: &T) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("tmp");
    if let Ok(bytes) = serde_json::to_vec_pretty(value)
        && std::fs::write(&tmp, bytes).is_ok()
    {
        let _ = std::fs::rename(&tmp, path);
    }
}

// ---- the running test, shared by the whole process ----

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub running: bool,
    pub stopping: bool,
    /// "Step 3 of 6 · 9 min a step · about 27 min left".
    pub words: String,
    /// 0 to 1, or below 0 when not known.
    pub progress: f32,
    pub elapsed_s: f64,
    /// Memory now and the most so far, in MB; heat now.
    pub memory_mb: u64,
    pub peak_mb: u64,
    pub heat: Option<Heat>,
    pub error: Option<String>,
    pub stopped: bool,
    pub done: Option<MotionClip>,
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

pub fn status() -> Status {
    let s = shared();
    let mut status = s.status.clone();
    if status.running {
        status.elapsed_s = s.started.map_or(0.0, |t| t.elapsed().as_secs_f64());
        status.memory_mb = rss_bytes() / 1_000_000;
        status.peak_mb = status.peak_mb.max(status.memory_mb);
    }
    status
}

fn say(words: impl Into<String>, progress: f32) {
    let mut s = shared();
    s.status.words = words.into();
    s.status.progress = progress;
    let now = rss_bytes() / 1_000_000;
    s.status.peak_mb = s.status.peak_mb.max(now);
}

/// Stops soon. Downloaded parts are kept.
pub fn stop() {
    let mut s = shared();
    if s.status.running {
        s.stop.request();
        s.status.stopping = true;
    }
}

fn notify(platform: &dyn Platform, text: &str, progress: i32) {
    let _ = platform.bridge(
        "film_service_update",
        json!({ "title": "Motion test", "text": text, "progress": progress }),
    );
}

/// Starts the motion test. Returns at once; poll [`status`].
pub fn start(root: &Path, platform: Arc<dyn Platform>, choice: Choice) -> Result<(), String> {
    let claim = crate::busy::claim("the motion test is running")?;
    {
        let mut s = shared();
        if s.status.running {
            return Err("The motion test is running already.".into());
        }
        s.stop = StopSignal::new();
        s.started = Some(Instant::now());
        s.status = Status {
            running: true,
            words: "Getting ready…".into(),
            progress: -1.0,
            done: s.status.done.take(),
            ..Status::default()
        };
    }
    forget_unfinished(root);
    let root = root.to_path_buf();
    let stop = shared().stop.clone();
    std::thread::Builder::new()
        .name("motion".into())
        .spawn(move || {
            let outcome = run(&root, platform.clone(), choice, &stop);
            drop(claim);
            forget_unfinished(&root);
            let (title, text) = match &outcome {
                Ok(Some(c)) => ("Your motion clip is ready", c.summary()),
                Ok(None) => ("Motion test stopped", "Downloads are kept.".to_string()),
                Err(e) => ("The motion clip could not be made", e.clone()),
            };
            let _ = platform.bridge("film_service_stop", json!({ "title": title, "text": text }));
            let mut s = shared();
            s.status.running = false;
            s.status.stopping = false;
            s.status.progress = -1.0;
            match outcome {
                Ok(Some(c)) => {
                    log::info!("motion test: {}", c.report().replace('\n', " | "));
                    s.status.words = c.summary();
                    s.status.done = Some(c);
                }
                Ok(None) => {
                    s.status.stopped = true;
                    s.status.words = "Stopped. Downloads are kept.".into();
                }
                Err(e) => {
                    log::warn!("motion test failed: {e}");
                    s.status.words = e.clone();
                    s.status.error = Some(e);
                }
            }
        })
        .map_err(|e| format!("Could not start the motion test: {e}"))?;
    Ok(())
}

/// Downloads what is missing, makes the clip and the MP4.
/// `Ok(None)` when stopped.
fn run(
    root: &Path,
    platform: Arc<dyn Platform>,
    choice: Choice,
    stop: &StopSignal,
) -> Result<Option<MotionClip>, String> {
    if let Err(e) = platform.bridge(
        "film_service_start",
        json!({ "title": "Motion test", "text": "Getting ready…" }),
    ) {
        log::info!("no background service: {e}");
    }
    let mut marker = Unfinished {
        choice: Some(choice),
        started_ms: now_ms(),
        ..Unfinished::default()
    };
    write_json(&running_path(root), &marker);
    // One AI model in memory at a time.
    if let Some(old) = resident::unload() {
        log::info!("freed {old} for the motion test");
    }

    let store = crate::models::store(root, platform.clone());
    let free = platform.device().map_or(0, |d| d.storage_free_bytes);
    let plan = plan(&store, choice, free);
    let mut download_s = 0.0;
    if plan.to_download() > 0 {
        if !plan.fits() {
            return Err(format!(
                "Not enough free space: the motion test needs {} more.",
                gb(plan.to_download())
            ));
        }
        std::fs::create_dir_all(&speedtest::Paths::new(root).models)
            .map_err(|e| format!("Could not make the models folder: {e}"))?;
        let started = Instant::now();
        let sink: speedtest::Sink = Arc::new({
            let platform = platform.clone();
            let last_note = AtomicU32::new(0);
            move |u| match u {
                Update::Status(w) => say(w, -1.0),
                Update::Progress(f, d) => {
                    let now = (now_ms() / 1000) as u32;
                    if last_note.swap(now, Ordering::Relaxed) != now {
                        notify(platform.as_ref(), &d, (f * 1000.0) as i32);
                    }
                    say(format!("Downloading: {d}"), f);
                }
                _ => {}
            }
        });
        for f in plan.files.iter().filter(|f| !f.is_ready()) {
            if speedtest::download(platform.as_ref(), f, stop, &sink)?.is_none() {
                return Ok(None);
            }
            store.downloaded(f.file)?;
        }
        download_s = started.elapsed().as_secs_f64();
    }

    // Check and open every file (picked files stay where they are).
    let started = Instant::now();
    let mut files: Vec<EngineFile> = Vec::new();
    for id in choice.file_ids() {
        let opened = crate::models::open_file(&store, id, &mut |name, done, total| {
            say(
                format!("Checking {name}: {} of {}", gb(done), gb(total)),
                done as f32 / total.max(1) as f32,
            );
            !stop.is_requested()
        })?;
        match opened {
            Some(f) => files.push(f),
            None => return Ok(None),
        }
    }
    let check_s = started.elapsed().as_secs_f64();
    let path_of = |id: &str| -> PathBuf {
        let i = choice
            .file_ids()
            .iter()
            .position(|f| *f == id)
            .expect("every file the plan uses is in file_ids");
        files[i].path.clone()
    };
    let seed = (now_ms() % 1_000_000) as i64;
    let plan = ClipPlan {
        weights: path_of(PICTURE),
        motion: path_of(MOTION),
        camera: choice.camera.then(|| (path_of(CAMERA), 1.0)),
        lcm: choice.fast.then(|| path_of(LCM)),
        prompt: PROMPT.into(),
        negative: NEGATIVE.into(),
        width: WIDTH,
        height: HEIGHT,
        frames: FRAMES,
        steps: choice.steps(),
        cfg: choice.cfg(),
        seed,
        tiled_decode: false,
        tiny_decoder: Some(path_of(TINY)),
    };

    let threads = CpuInfo::read().engine_threads();
    let heat_before = platform.heat();
    shared().status.heat = Some(heat_before.clone());
    let engine = DglEngine::open().map_err(|e| e.to_string())?;
    let watch = MemoryWatch::start();
    let started = Instant::now();
    let mut last_step = Instant::now();
    let mut step_s: Vec<f64> = Vec::new();
    let mut sampling_done = false;
    let mut first_step_s = 0.0;
    let mut decode_started: Option<Instant> = None;
    let last_note = AtomicU32::new(0);
    let made = engine.make(&plan, threads, &mut |stage, done, total| {
        let words = match stage {
            ImageStage::Loading if !sampling_done => {
                format!("Loading the models: part {done} of {total}")
            }
            ImageStage::Sampling if total > 0 => {
                if done as usize > step_s.len() {
                    step_s.push(last_step.elapsed().as_secs_f64());
                    last_step = Instant::now();
                    if step_s.len() == 1 {
                        first_step_s = started.elapsed().as_secs_f64();
                    }
                    let heat = platform.heat();
                    marker.step_s = step_s.clone();
                    marker.memory_mb = rss_bytes() / 1_000_000;
                    marker.heat = heat.clone();
                    shared().status.heat = Some(heat);
                }
                if done >= total {
                    sampling_done = true;
                }
                step_words(&step_s, done, total)
            }
            ImageStage::Sampling => "Starting the first step".into(),
            _ if sampling_done => {
                decode_started.get_or_insert_with(Instant::now);
                "Turning the result into pictures".into()
            }
            _ => "Reading the description and loading".into(),
        };
        let progress = if total > 0 && stage == ImageStage::Sampling {
            done as f32 / total as f32
        } else {
            -1.0
        };
        if marker.words != words {
            marker.words.clone_from(&words);
            write_json(&running_path(root), &marker);
        }
        let now = (now_ms() / 1000) as u32;
        if last_note.swap(now, Ordering::Relaxed) != now {
            notify(
                platform.as_ref(),
                &words,
                (progress.max(0.0) * 1000.0) as i32,
            );
        }
        say(words, progress);
        !stop.is_requested()
    });
    let files_words = engine.fd_counts().words().to_string();
    let decode_s = decode_started.map_or(0.0, |t| t.elapsed().as_secs_f64());
    drop(engine);
    drop(files);
    let clip = match made {
        Ok(Some(c)) => c,
        Ok(None) => return Ok(None),
        Err(_) if stop.is_requested() => return Ok(None),
        Err(e) => return Err(format!("AnimateDiff failed: {e}")),
    };

    say("Making the MP4", -1.0);
    let encode_started = Instant::now();
    let finished_at_ms = now_ms();
    std::fs::create_dir_all(dir(root)).map_err(|e| e.to_string())?;
    let path = dir(root).join(format!("clip-{finished_at_ms}.mp4"));
    encode(platform.clone(), root, &clip, &path)?;
    let encode_s = encode_started.elapsed().as_secs_f64();
    let peak = watch.finish();
    let result = MotionClip {
        path,
        choice: Some(choice),
        width: clip.width,
        height: clip.height,
        frames: clip.frames,
        fps: FPS,
        prompt: PROMPT.into(),
        seed,
        threads,
        download_s,
        check_s,
        first_step_s,
        step_s,
        decode_s,
        encode_s,
        total_s: started.elapsed().as_secs_f64() + check_s,
        peak_memory_mb: peak / 1_000_000,
        heat_before,
        heat_after: platform.heat(),
        files_words,
        finished_at_ms,
    };
    write_json(&last_path(root), &result);
    Ok(Some(result))
}

/// "Step 3 of 6 · 9 min a step · about 27 min left".
fn step_words(step_s: &[f64], done: u32, total: u32) -> String {
    let mut w = format!("Step {} of {total}", (done + 1).min(total));
    if done >= total {
        return format!("All {total} steps done");
    }
    // The first step also loads the models: leave it out once there are
    // others.
    let rest = if step_s.len() > 1 {
        &step_s[1..]
    } else {
        step_s
    };
    if !rest.is_empty() {
        let each = rest.iter().sum::<f64>() / rest.len() as f64;
        let left = each * f64::from(total - done);
        w.push_str(&format!(
            " · {} a step · about {} left",
            duration(each),
            duration(left)
        ));
    }
    w
}

/// The frames as an MP4 with the phone's encoder.
fn encode(platform: Arc<dyn Platform>, root: &Path, clip: &Clip, out: &Path) -> Result<(), String> {
    let video = VideoSettings {
        width: clip.width,
        height: clip.height,
        fps: FPS,
    };
    let mut encoder = crate::film::encoder::PhoneEncoder::new(platform, &dir(root).join("work"));
    let duration_ms = clip.frames * 1000 / FPS;
    let mut writer = encoder
        .begin_clip(0, video, duration_ms)
        .map_err(|e| e.to_string())?;
    for i in 0..clip.frames {
        writer
            .push_frame(&Frame {
                index: i,
                width: clip.width,
                height: clip.height,
                rgb: clip.frame(i).to_vec(),
            })
            .map_err(|e| e.to_string())?;
    }
    let encoded = writer
        .finish(&Audio::silence(16_000, duration_ms))
        .map_err(|e| e.to_string())?;
    std::fs::write(out, &encoded.bytes).map_err(|e| format!("Could not save the clip: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use storyfilm_domain::models;

    #[test]
    fn choices() {
        let fast = Choice::default();
        assert_eq!((fast.steps(), fast.passes()), (6, 6));
        assert_eq!(fast.file_ids(), vec![PICTURE, MOTION, TINY, LCM, CAMERA]);
        let reference = Choice {
            camera: false,
            fast: false,
        };
        assert_eq!((reference.steps(), reference.passes()), (20, 40));
        assert_eq!(reference.file_ids(), vec![PICTURE, MOTION, TINY]);
        for id in fast.file_ids() {
            assert!(models::file(id).is_some(), "{id}");
        }
        for c in fast.candidates() {
            assert!(models::candidate(c).is_some(), "{c}");
        }
    }

    #[test]
    fn step_estimates() {
        assert_eq!(step_words(&[], 0, 6), "Step 1 of 6");
        // The first step (with loading) is left out of the estimate.
        assert_eq!(
            step_words(&[300.0, 60.0], 2, 6),
            "Step 3 of 6 · 1 min 0 s a step · about 4 min 0 s left"
        );
        assert_eq!(step_words(&[1.0; 6], 6, 6), "All 6 steps done");
    }

    #[test]
    fn closed_part_way_says_so() {
        let u = Unfinished {
            words: "Step 2 of 6".into(),
            memory_mb: 5_200,
            ..Unfinished::default()
        };
        let w = u.words();
        assert!(w.contains("at \"Step 2 of 6\""), "{w}");
        assert!(w.contains("5.20 GB"), "{w}");
        assert!(w.contains("cannot make the clip"), "{w}");
    }

    #[test]
    fn sizes_and_licences_are_listed() {
        let dir = std::env::temp_dir().join(format!("sf-motion-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = crate::models::store(&dir, Arc::new(crate::platform::HostPlatform));
        let words = files_words(&plan(&store, Choice::default(), 0));
        for name in [
            "realistic_vision6_q8.gguf",
            "animatediff_v2.safetensors",
            "taesd.safetensors",
            "motionlora_zoom_in.ckpt",
            "lcm_lora_sd15.safetensors",
        ] {
            assert!(words.contains(name), "{name} in {words}");
        }
        assert!(words.contains("Apache-2.0"), "{words}");
        assert!(words.contains("OpenRAIL-M (testing only)"), "{words}");
        assert!(words.contains("To download: 2.90 GB"), "{words}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
