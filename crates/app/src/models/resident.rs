//! "Load to RAM" and "Unload": one model kept in memory, ready for the
//! next job. Only one AI model is in memory at a time: loading another
//! frees this one first, and the speed test frees it before it starts.
//! Paint borrows the picture model while it paints and gives it back.

use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use storyfilm_adapter_engines::{LlmLanguageModel, SdImageModel};
use storyfilm_application::StopSignal;
use storyfilm_application::ports::Model;
use storyfilm_domain::models::{self, CandidateKind};

use super::store::EngineFile;
use super::{Ctx, set_detail};
use crate::speedtest::measure::CpuInfo;

pub enum Loaded {
    Picture(Box<SdImageModel>),
    Director(Box<LlmLanguageModel>),
}

pub struct Resident {
    pub candidate: &'static str,
    pub model: Loaded,
    /// Open model files: picked files are read through these.
    pub files: Vec<EngineFile>,
    pub info: Info,
}

/// About the model in memory, for the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub candidate: &'static str,
    /// "loaded in 12 s; files read in place: opened again directly".
    pub words: String,
}

static RESIDENT: Mutex<Option<Resident>> = Mutex::new(None);
/// The model a job borrowed (Paint), so the screen still shows it.
static LENT: Mutex<Option<Info>> = Mutex::new(None);

fn slot() -> MutexGuard<'static, Option<Resident>> {
    RESIDENT.lock().unwrap_or_else(|e| e.into_inner())
}

fn lent() -> MutexGuard<'static, Option<Info>> {
    LENT.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn info() -> Option<Info> {
    slot()
        .as_ref()
        .map(|r| r.info.clone())
        .or_else(|| lent().clone())
}

/// Frees the model in memory. Returns its id.
pub fn unload() -> Option<&'static str> {
    let r = slot().take();
    r.map(|r| {
        log::info!("unloaded {}", r.candidate);
        r.candidate
    })
}

/// Lends the model to a job if it is `candidate`. Give it back with
/// [`give_back`].
pub fn borrow(candidate: &str) -> Option<Resident> {
    let mut s = slot();
    if s.as_ref().is_some_and(|r| r.candidate == candidate) {
        let r = s.take();
        *lent() = r.as_ref().map(|r| r.info.clone());
        r
    } else {
        None
    }
}

pub fn give_back(r: Resident) {
    *lent() = None;
    let mut s = slot();
    if s.is_none() {
        *s = Some(r);
    }
}

/// Words for how the engine opened picked files.
fn opened_words(
    counts: Option<storyfilm_adapter_engines::FdCounts>,
    files: &[EngineFile],
) -> String {
    let picked = files.iter().any(|f| f.path.starts_with("/proc/self/fd"));
    match counts {
        Some(c) if picked && !c.words().is_empty() => format!("files used in place: {}", c.words()),
        _ if picked => "files used in place".into(),
        _ => "files in the app's storage".into(),
    }
}

/// "Load to RAM": checks the files, then loads `candidate` (a picture
/// model paints a tiny test picture so every weight is in memory).
pub fn load(ctx: &Ctx, candidate: &'static str) -> Result<String, String> {
    let c = models::candidate(candidate).ok_or("unknown model")?;
    if !c.in_speed_test() {
        return Ok(format!(
            "{} loads with the motion test (Make a film), together with Realistic Vision.",
            c.name
        ));
    }
    if let Some(old) = unload() {
        log::info!("freed {old} to load {candidate}");
    }
    let threads = CpuInfo::read().engine_threads();
    let mut check = |name: &str, done: u64, total: u64| {
        set_detail(
            done as f32 / total.max(1) as f32,
            format!(
                "Checking {name}: {} of {}",
                super::gb(done),
                super::gb(total)
            ),
        );
        !ctx.stop.is_requested()
    };
    let started;
    let (model, files, counts) = match c.kind {
        CandidateKind::Picture(setup) => {
            let setup = if candidate == crate::film::paint::MODEL {
                crate::film::paint::setup(crate::film::paint::Quality::Draft)
            } else {
                setup
            };
            let Some((paths, files)) = super::open_picture_files(&ctx.store, &setup, &mut check)?
            else {
                return Ok("Not loaded.".into());
            };
            started = Instant::now();
            set_detail(-1.0, "Loading into memory…".into());
            let name = if candidate == crate::film::paint::MODEL {
                crate::film::paint::model_name()
            } else {
                c.name
            };
            let mut m = SdImageModel::new(name, setup, paths, threads, ctx.stop.clone())
                .with_low_memory()
                .with_progress(Box::new(|stage, done, total| {
                    if stage == storyfilm_adapter_engines::ImageStage::Loading && total > 0 {
                        set_detail(
                            done as f32 / total as f32,
                            format!("Loading into memory: part {done} of {total}"),
                        );
                    }
                }));
            if let Err(e) = m.warm_up() {
                if ctx.stop.is_requested() {
                    return Ok("Not loaded.".into());
                }
                return Err(format!("Could not load {}: {e}", c.name));
            }
            m.set_progress(None);
            let counts = m.fd_counts();
            (Loaded::Picture(Box::new(m)), files, counts)
        }
        CandidateKind::Director { file, format } => {
            let Some(f) = super::open_file(&ctx.store, file, &mut check)? else {
                return Ok("Not loaded.".into());
            };
            started = Instant::now();
            set_detail(-1.0, "Loading into memory…".into());
            let mut m =
                LlmLanguageModel::new(f.path.clone(), c.name, format, threads, StopSignal::new());
            m.load()
                .map_err(|e| format!("Could not load {}: {e}", c.name))?;
            let counts = m.fd_counts();
            (Loaded::Director(Box::new(m)), vec![f], counts)
        }
        CandidateKind::Motion { .. } => unreachable!("checked above"),
    };
    let secs = started.elapsed().as_secs_f64();
    let words = format!("loaded in {secs:.0} s; {}", opened_words(counts, &files));
    log::info!("loaded {candidate}: {words}");
    *slot() = Some(Resident {
        candidate,
        model,
        files,
        info: Info {
            candidate,
            words: words.clone(),
        },
    });
    Ok(format!("{} is in memory: {words}.", c.name))
}
