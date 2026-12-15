//! "Paint from a description": the person types a scene in English and
//! Realistic Vision paints it as a 16:9 picture for the film. It runs on
//! its own thread with a progress notification, like making a film, so
//! the person can leave the app; the screen polls [`status`].
//!
//! Realistic Vision is approved for testing only (docs/DECISIONS.md, D17).
//!
//! Files, under the app's storage folder:
//!
//! ```text
//! models/                   the model files (shared with the speed test)
//! film/pictures/painted-…   painted pictures (SFIM, 768×432)
//! film/painted.json         facts about the last painted picture
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::json;
use storyfilm_adapter_engines::image::ImageStage;
use storyfilm_adapter_engines::painter::{MAX_DESCRIPTION, SdImageModel, StepProgress};
use storyfilm_application::StopSignal;
use storyfilm_application::media::Image;
use storyfilm_application::ports::Model;
use storyfilm_domain::models::{self, CandidateKind, PictureSetup};

use crate::models::resident;
use crate::models::store::{EngineFile, Store};
use crate::platform::{Heat, Platform};
use crate::speedtest::measure::{CpuInfo, MemoryWatch};
use crate::speedtest::plan::{Plan, gb};
use crate::speedtest::results::{duration, now_ms};
use crate::speedtest::{self, Update};

/// The picture model used (a speed test candidate).
pub const MODEL: &str = "realistic_vision_lcm";
/// How big to paint. Stable Diffusion 1.5 needs sides in multiples of
/// 64, so each size is painted a little too tall or wide and the middle
/// 16:9 part is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    /// 576×320, kept 568×320: about twice as fast (D29). The default.
    #[default]
    Draft,
    /// 768×448, kept 768×432.
    Full,
}

impl Quality {
    /// From the screen's choice (0 Draft, 1 Full).
    pub fn from_index(i: i32) -> Self {
        if i == 1 { Self::Full } else { Self::Draft }
    }

    /// The size the model paints.
    pub fn paint_size(self) -> (u32, u32) {
        match self {
            Self::Draft => (576, 320),
            Self::Full => (768, 448),
        }
    }

    /// The 16:9 picture that is kept.
    pub fn picture_size(self) -> (u32, u32) {
        let (w, h) = self.paint_size();
        crop_size(w, h)
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Full => "Full",
        }
    }
}

/// The biggest 16:9 part of a `w`×`h` picture.
fn crop_size(w: u32, h: u32) -> (u32, u32) {
    if u64::from(w) * 9 > u64::from(h) * 16 {
        ((h * 16 / 9).max(1), h)
    } else {
        (w, (w * 9 / 16).max(1))
    }
}

pub(crate) fn setup(quality: Quality) -> PictureSetup {
    let (width, height) = quality.paint_size();
    match models::candidate(MODEL).map(|c| c.kind) {
        Some(CandidateKind::Picture(p)) => PictureSetup { width, height, ..p },
        _ => unreachable!("{MODEL} is a picture model in the catalogue"),
    }
}

pub(crate) fn model_name() -> &'static str {
    "Realistic Vision 6 + LCM"
}

/// Model files on the phone and what is still to download.
pub fn plan(store: &Store, free_bytes: u64) -> Plan {
    Plan::new(store, &store.scan(), &[MODEL], free_bytes)
}

/// One line about the download, or `None` when everything is there.
pub fn download_words(plan: &Plan) -> Option<String> {
    let need = plan.to_download();
    (need > 0).then(|| {
        format!(
            "The first picture needs a one-time download of {} (Realistic Vision 6 and LCM), best on Wi-Fi.",
            gb(need)
        )
    })
}

fn full() -> Quality {
    Quality::Full
}

/// Facts about one painted picture, for the screen and Copy results.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Painted {
    pub description: String,
    pub picture: PathBuf,
    pub width: u32,
    pub height: u32,
    pub seed: u64,
    pub model: String,
    pub steps: u32,
    /// Draft or Full (old saves without it read as Full).
    #[serde(default = "full")]
    pub quality: Quality,
    /// Time downloading model files (0 when they were already there).
    pub download_s: f64,
    /// From pressing Paint to the first painting step: loading the model
    /// and reading the description.
    pub load_s: f64,
    /// The whole picture, loading included (downloads not included).
    pub paint_s: f64,
    /// Most memory the app used while painting, in MB.
    pub peak_memory_mb: u64,
    pub threads: u32,
    pub heat_before: Heat,
    pub heat_after: Heat,
    pub finished_at_ms: u64,
}

impl Painted {
    /// One line for the screen.
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} painted in {} (loading {}) · memory peak {}",
            self.quality.words(),
            duration(self.paint_s),
            duration(self.load_s),
            gb(self.peak_memory_mb * 1_000_000),
        );
        if self.heat_after.thermal_status.is_some() {
            s.push_str(&format!(" · phone {}", self.heat_after.status_words()));
        }
        s
    }

    /// Every fact, for Copy results.
    pub fn report(&self) -> String {
        let mut out = vec![
            "Painted picture".to_string(),
            format!("Description: {}", self.description),
            format!(
                "Model: {}, {}, {} steps, {}×{}, seed {}, {} threads",
                self.model,
                self.quality.words(),
                self.steps,
                self.width,
                self.height,
                self.seed,
                self.threads
            ),
            format!(
                "Time: {:.1} s in all; loading and reading {:.1} s; painting {:.1} s",
                self.paint_s,
                self.load_s,
                (self.paint_s - self.load_s).max(0.0)
            ),
            format!("Memory peak: {} MB", self.peak_memory_mb),
            format!(
                "Heat: {} → {}",
                self.heat_before.summary(),
                self.heat_after.summary()
            ),
        ];
        if self.download_s > 0.0 {
            out.push(format!("Download: {:.0} s", self.download_s));
        }
        out.join("\n")
    }
}

fn last_path(root: &Path) -> PathBuf {
    root.join("film").join("painted.json")
}

pub fn load_last(root: &Path) -> Option<Painted> {
    let p: Painted = serde_json::from_slice(&std::fs::read(last_path(root)).ok()?).ok()?;
    p.picture.is_file().then_some(p)
}

/// Plain-words problem with a description, if any.
pub fn check_description(text: &str) -> Result<String, String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().filter(|c| c.is_alphabetic()).count() < 3 {
        return Err("Describe the scene first, in English.".into());
    }
    if text.chars().count() > MAX_DESCRIPTION {
        return Err(format!(
            "Please keep it under {MAX_DESCRIPTION} letters: the picture model reads only about 75 words."
        ));
    }
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let english = text.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if english * 10 < letters * 7 {
        return Err("Please describe the scene in English: the picture model reads English only. Captions can still be in Malayalam or Hindi.".into());
    }
    Ok(text)
}

// ---- The running painting, shared by the whole process ---------------

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub running: bool,
    pub stopping: bool,
    /// "Painting: step 3 of 6".
    pub words: String,
    /// 0 to 1, or below 0 when not known.
    pub progress: f32,
    pub elapsed_s: f64,
    pub error: Option<String>,
    pub stopped: bool,
    /// Set when a picture was painted in this process.
    pub done: Option<Painted>,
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
    }
    status
}

fn say(words: impl Into<String>, progress: f32) {
    let mut s = shared();
    s.status.words = words.into();
    s.status.progress = progress;
}

/// Stops the painting (or download) soon. Downloaded parts are kept.
pub fn stop() {
    let mut s = shared();
    if s.status.running {
        s.stop.request();
        s.status.stopping = true;
    }
}

/// What paints: the real model on the phone, a stand-in in tests.
pub(crate) trait Painter {
    fn load(&mut self) -> Result<(), String>;
    /// Paints the (checked) description.
    fn paint(&mut self, description: &str, seed: u64) -> Result<Image, String>;
    /// Time to the first painting step of the last picture, in ms.
    fn first_step_ms(&self) -> u64;
    fn steps(&self) -> u32;
}

struct Realistic {
    /// Always `Some` until dropped.
    model: Option<Box<SdImageModel>>,
    /// Open model files: picked files are read through these.
    files: Vec<EngineFile>,
    size: (u32, u32),
    /// Lent by "Load to RAM": given back when painting ends.
    lent: Option<resident::Info>,
}

impl Realistic {
    fn model(&mut self) -> &mut SdImageModel {
        self.model
            .as_mut()
            .expect("the model is there until dropped")
    }
}

impl Drop for Realistic {
    fn drop(&mut self) {
        if let (Some(info), Some(mut model)) = (self.lent.take(), self.model.take()) {
            model.set_progress(None);
            resident::give_back(resident::Resident {
                candidate: info.candidate,
                model: resident::Loaded::Picture(model),
                files: std::mem::take(&mut self.files),
                info,
            });
        }
    }
}

impl Painter for Realistic {
    fn load(&mut self) -> Result<(), String> {
        self.model().load().map_err(|e| e.to_string())
    }
    fn paint(&mut self, description: &str, seed: u64) -> Result<Image, String> {
        let (w, h) = self.size;
        self.model()
            .paint_description(description, w, h, seed)
            .map_err(|e| e.to_string())
    }
    fn first_step_ms(&self) -> u64 {
        self.model
            .as_ref()
            .expect("the model is there until dropped")
            .log()
            .lock()
            .ok()
            .and_then(|l| l.pictures.last().map(|p| p.first_step_ms))
            .unwrap_or(0)
    }
    fn steps(&self) -> u32 {
        self.model
            .as_ref()
            .expect("the model is there until dropped")
            .log()
            .lock()
            .ok()
            .and_then(|l| l.pictures.last().map(|p| p.steps))
            .unwrap_or(0)
    }
}

/// The real model, reporting its progress to the screen and the
/// notification.
fn realistic(
    root: &Path,
    quality: Quality,
    platform: Arc<dyn Platform>,
    threads: u32,
    stop: &StopSignal,
) -> Result<Box<dyn Painter>, String> {
    let last_note = Arc::new(AtomicU32::new(0));
    let progress: StepProgress = Box::new({
        let platform = platform.clone();
        move |stage, done, total| {
            let (words, progress) = match stage {
                ImageStage::Loading => (format!("Loading the model: part {done} of {total}"), -1.0),
                ImageStage::Sampling => (
                    format!("Painting: step {done} of {total}"),
                    done as f32 / total.max(1) as f32,
                ),
                ImageStage::Other if done > 0 || status().progress >= 1.0 => {
                    ("Finishing the picture".to_string(), -1.0)
                }
                ImageStage::Other => ("Reading the description".to_string(), -1.0),
            };
            // The notification at most once a second.
            let now = (now_ms() / 1000) as u32;
            if last_note.swap(now, Ordering::Relaxed) != now {
                notify(
                    platform.as_ref(),
                    &words,
                    (progress.max(0.0) * 1000.0) as i32,
                );
            }
            say(words, progress);
        }
    });
    let size = quality.paint_size();
    // "Load to RAM" kept it in memory: use it, then give it back.
    if let Some(r) = resident::borrow(MODEL)
        && let resident::Loaded::Picture(mut model) = r.model
    {
        model.set_progress(Some(progress));
        model.set_stop(stop.clone());
        return Ok(Box::new(Realistic {
            model: Some(model),
            files: r.files,
            size,
            lent: Some(r.info),
        }));
    }
    // One AI model in memory at a time.
    if let Some(old) = resident::unload() {
        log::info!("freed {old} to paint");
    }
    let setup = setup(quality);
    let store = crate::models::store(root, platform.clone());
    let opened = crate::models::open_picture_files(&store, &setup, &mut |name, done, total| {
        say(
            format!("Checking {name}: {} of {}", gb(done), gb(total)),
            done as f32 / total.max(1) as f32,
        );
        !stop.is_requested()
    })?;
    let (paths, files) = opened.ok_or("stopped")?;
    let model = SdImageModel::new(model_name(), setup, paths, threads, stop.clone())
        .with_low_memory()
        .with_progress(progress);
    Ok(Box::new(Realistic {
        model: Some(Box::new(model)),
        files,
        size,
        lent: None,
    }))
}

fn notify(platform: &dyn Platform, text: &str, progress: i32) {
    let _ = platform.bridge(
        "film_service_update",
        json!({ "title": "Painting your picture", "text": text, "progress": progress }),
    );
}

/// The middle 16:9 part of `img`.
pub fn crop_16_9(img: &Image) -> Image {
    let (w, h) = (img.width, img.height);
    let (cw, ch) = crop_size(w, h);
    let (x0, y0) = ((w - cw) / 2, (h - ch) / 2);
    let mut rgb = Vec::with_capacity((cw * ch * 3) as usize);
    for y in y0..y0 + ch {
        let row = ((y * w + x0) * 3) as usize;
        rgb.extend_from_slice(&img.rgb[row..row + (cw * 3) as usize]);
    }
    Image {
        width: cw,
        height: ch,
        rgb,
    }
}

/// Starts painting `description`. Returns at once; poll [`status`].
pub fn start(
    root: &Path,
    platform: Arc<dyn Platform>,
    description: &str,
    quality: Quality,
) -> Result<(), String> {
    let root_path = root.to_path_buf();
    let make: MakePainter = Box::new(move |platform, threads, stop| {
        realistic(&root_path, quality, platform, threads, stop)
    });
    start_with(root, platform, description, quality, true, make)
}

type MakePainter =
    Box<dyn FnOnce(Arc<dyn Platform>, u32, &StopSignal) -> Result<Box<dyn Painter>, String> + Send>;

pub(crate) fn start_with(
    root: &Path,
    platform: Arc<dyn Platform>,
    description: &str,
    quality: Quality,
    download: bool,
    make: MakePainter,
) -> Result<(), String> {
    let description = check_description(description)?;
    let claim = crate::busy::claim("a picture is being painted")?;
    {
        let mut s = shared();
        if s.status.running {
            return Err("A picture is being painted already.".into());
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
    let root = root.to_path_buf();
    let stop = shared().stop.clone();
    std::thread::Builder::new()
        .name("paint".into())
        .spawn(move || {
            let outcome = run(
                &root,
                platform.clone(),
                &description,
                quality,
                download,
                make,
                &stop,
            );
            drop(claim);
            let (title, text) = match &outcome {
                Ok(Some(p)) => ("Your picture is ready", p.summary()),
                Ok(None) => ("Painting stopped", "Nothing was lost.".to_string()),
                Err(e) => ("The picture could not be painted", e.clone()),
            };
            let _ = platform.bridge("film_service_stop", json!({ "title": title, "text": text }));
            let mut s = shared();
            s.status.running = false;
            s.status.stopping = false;
            s.status.words.clear();
            s.status.progress = -1.0;
            match outcome {
                Ok(Some(p)) => s.status.done = Some(p),
                Ok(None) => s.status.stopped = true,
                Err(e) => {
                    log::error!("painting failed: {e}");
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

/// Downloads what is missing, paints and saves. `Ok(None)` when stopped.
fn run(
    root: &Path,
    platform: Arc<dyn Platform>,
    description: &str,
    quality: Quality,
    download: bool,
    make: MakePainter,
    stop: &StopSignal,
) -> Result<Option<Painted>, String> {
    if let Err(e) = platform.bridge(
        "film_service_start",
        json!({ "title": "Painting your picture", "text": "Getting ready…" }),
    ) {
        log::info!("no background service: {e}");
    }
    let mut download_s = 0.0;
    if download {
        let free = platform.device().map_or(0, |d| d.storage_free_bytes);
        let store = crate::models::store(root, platform.clone());
        let plan = plan(&store, free);
        if !plan.fits() {
            return Err(format!(
                "Not enough free space: the model needs {} more.",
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
                    say(format!("Downloading the picture model: {d}"), f);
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

    let threads = CpuInfo::read().engine_threads();
    let heat_before = platform.heat();
    let seed = now_ms().wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
    say("Loading the model", -1.0);
    let started = Instant::now();
    let watch = MemoryWatch::start();
    let mut painter = match make(platform.clone(), threads, stop) {
        Ok(p) => p,
        Err(_) if stop.is_requested() => return Ok(None),
        Err(e) => return Err(e),
    };
    let painted = painter
        .load()
        .and_then(|()| painter.paint(description, seed));
    let (first_step_ms, steps) = (painter.first_step_ms(), painter.steps());
    drop(painter);
    let peak = watch.finish();
    let paint_s = started.elapsed().as_secs_f64();
    if stop.is_requested() {
        return Ok(None);
    }
    let image = painted.map_err(|e| format!("The picture model failed: {e}"))?;
    let picture = crop_16_9(&image);

    let dir = super::job::Paths::new(root).pictures();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let finished_at_ms = now_ms();
    let path = dir.join(format!("painted-{finished_at_ms}.img"));
    std::fs::write(&path, picture.to_bytes())
        .map_err(|e| format!("Could not save the picture: {e}"))?;
    let result = Painted {
        description: description.to_string(),
        picture: path,
        width: picture.width,
        height: picture.height,
        seed,
        model: model_name().into(),
        steps,
        quality,
        download_s,
        load_s: first_step_ms as f64 / 1000.0,
        paint_s,
        peak_memory_mb: peak / 1_000_000,
        threads,
        heat_before,
        heat_after: platform.heat(),
        finished_at_ms,
    };
    log::info!("picture painted: {}", result.report().replace('\n', " | "));
    if let Ok(json) = serde_json::to_vec_pretty(&result) {
        let _ = std::fs::write(last_path(root), json);
    }
    Ok(Some(result))
}

/// Blocks until the painting ends (tests only).
#[cfg(test)]
fn wait() -> Status {
    loop {
        let s = status();
        if !s.running {
            return s;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::HostPlatform;

    struct Fake {
        fail: bool,
        size: (u32, u32),
    }

    impl Painter for Fake {
        fn load(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn paint(&mut self, description: &str, _seed: u64) -> Result<Image, String> {
            if self.fail {
                return Err("out of memory".into());
            }
            say(format!("Painting: step 6 of 6 ({description})"), 1.0);
            let (w, h) = self.size;
            let rgb = (0..w * h)
                .flat_map(|i| {
                    let y = (i / w) as u8;
                    [y, 100, 200]
                })
                .collect();
            Ok(Image {
                width: w,
                height: h,
                rgb,
            })
        }
        fn first_step_ms(&self) -> u64 {
            1200
        }
        fn steps(&self) -> u32 {
            6
        }
    }

    fn fake(fail: bool, quality: Quality) -> MakePainter {
        let size = quality.paint_size();
        Box::new(move |_, _, _| Ok(Box::new(Fake { fail, size }) as Box<dyn Painter>))
    }

    fn temp_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("storyfilm-paint-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn paint_once(root: &Path, quality: Quality) -> Painted {
        start_with(
            root,
            Arc::new(HostPlatform),
            "  A quiet river at dusk.  ",
            quality,
            false,
            fake(false, quality),
        )
        .unwrap();
        let s = wait();
        assert!(s.error.is_none(), "{:?}", s.error);
        s.done.unwrap()
    }

    #[test]
    fn paints_crops_to_16_9_and_saves_its_facts() {
        let _one = crate::busy::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = temp_root("ok");

        // Full: 768×448 painted, the middle 768×432 kept.
        let p = paint_once(&root, Quality::Full);
        assert_eq!((p.width, p.height), (768, 432));
        assert_eq!(p.quality, Quality::Full);
        assert_eq!(p.description, "A quiet river at dusk.");
        let img = Image::from_bytes(&std::fs::read(&p.picture).unwrap()).unwrap();
        assert_eq!((img.width, img.height), (768, 432));
        // The middle: the top 8 rows were cut off.
        assert_eq!(img.rgb[0], 8);
        assert_eq!(p.load_s, 1.2);
        assert_eq!(p.steps, 6);
        assert!(
            p.summary().starts_with("Full painted in"),
            "{}",
            p.summary()
        );
        assert!(p.report().contains("Memory peak"));
        assert!(p.report().contains("Full, 6 steps, 768×432"));
        assert_eq!(load_last(&root), Some(p));

        // Draft, the default: 576×320 painted, 568×320 kept.
        assert_eq!(Quality::default(), Quality::Draft);
        let p = paint_once(&root, Quality::Draft);
        assert_eq!((p.width, p.height), (568, 320));
        assert_eq!(Quality::Draft.picture_size(), (568, 320));
        let img = Image::from_bytes(&std::fs::read(&p.picture).unwrap()).unwrap();
        assert_eq!((img.width, img.height), (568, 320));
        assert!(
            p.summary().starts_with("Draft painted in"),
            "{}",
            p.summary()
        );
        assert_eq!(load_last(&root), Some(p));

        // The slot is free again.
        drop(crate::busy::claim("a film is being made").unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn quality_from_the_screen_and_old_saves() {
        assert_eq!(Quality::from_index(0), Quality::Draft);
        assert_eq!(Quality::from_index(1), Quality::Full);
        assert_eq!(Quality::from_index(7), Quality::Draft);
        // Saved before Draft existed: those were Full.
        let old: Painted = serde_json::from_str(r#"{"width": 768, "height": 432}"#).unwrap();
        assert_eq!(old.quality, Quality::Full);
        // Sides the picture model accepts (multiples of 64).
        for q in [Quality::Draft, Quality::Full] {
            let (w, h) = q.paint_size();
            assert_eq!((w % 64, h % 64), (0, 0), "{q:?}");
        }
    }

    #[test]
    fn failures_and_bad_descriptions_are_plain_words() {
        let _one = crate::busy::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = temp_root("fail");
        start_with(
            &root,
            Arc::new(HostPlatform),
            "a red kite",
            Quality::Draft,
            false,
            fake(true, Quality::Draft),
        )
        .unwrap();
        let s = wait();
        assert_eq!(
            s.error.as_deref(),
            Some("The picture model failed: out of memory")
        );
        assert!(load_last(&root).is_none());

        assert!(check_description("  ").is_err());
        let e = check_description("അമ്മു മഴയത്ത് വീട്ടിലേക്ക് ഓടി").unwrap_err();
        assert!(e.contains("English"), "{e}");
        assert!(check_description(&"word ".repeat(100)).is_err());
        assert_eq!(
            check_description("a boat on Vembanad lake, 6 pm").unwrap(),
            "a boat on Vembanad lake, 6 pm"
        );
        // Busy: nothing starts.
        let busy = crate::busy::claim("a film is being made").unwrap();
        let e = start_with(
            &root,
            Arc::new(HostPlatform),
            "a red kite",
            Quality::Draft,
            false,
            fake(false, Quality::Draft),
        )
        .unwrap_err();
        assert!(e.contains("a film is being made"), "{e}");
        drop(busy);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn crop_keeps_the_middle() {
        let img = Image {
            width: 4,
            height: 4,
            rgb: (0..48).collect(),
        };
        let c = crop_16_9(&img);
        assert_eq!((c.width, c.height), (4, 2));
        assert_eq!(c.rgb[0], 12);
        let wide = Image {
            width: 40,
            height: 9,
            rgb: vec![0; 40 * 9 * 3],
        };
        assert_eq!((crop_16_9(&wide).width, crop_16_9(&wide).height), (16, 9));
    }
}
