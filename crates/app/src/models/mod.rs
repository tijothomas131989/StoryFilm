//! The model manager: where model files are, the "StoryFilm Models"
//! folder, and the buttons of the Models page (download, use from phone,
//! save to phone, load to RAM, unload, delete). See [`store`] for the file
//! work and [`resident`] for the model kept in memory.

pub mod docs;
pub mod resident;
pub mod selftest;
pub mod store;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use storyfilm_adapter_engines::PictureFiles;
use storyfilm_application::StopSignal;
use storyfilm_domain::models::{self, Candidate, PictureSetup};

use crate::platform::Platform;
pub use crate::speedtest::plan::gb;
use crate::speedtest::{self, Update, plan::Plan};
use docs::{Doc, PlatformDocs};
use store::{EngineFile, FileState, Place, Scan, Store};

/// The store for this phone.
pub fn store(root: &Path, platform: Arc<dyn Platform>) -> Store {
    Store::new(root, Arc::new(PlatformDocs(platform)))
}

// ---- the running job (one at a time), for the Models page ----

/// What the Models page shows about the running (or last) job.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobView {
    pub running: bool,
    pub title: String,
    /// 0.0 to 1.0, or below 0 for "working, length unknown".
    pub progress: f32,
    pub detail: String,
    /// The last job's outcome, in words.
    pub result: String,
    pub failed: bool,
}

static JOB: Mutex<JobView> = Mutex::new(JobView {
    running: false,
    title: String::new(),
    progress: -1.0,
    detail: String::new(),
    result: String::new(),
    failed: false,
});
static STOP: Mutex<Option<StopSignal>> = Mutex::new(None);

fn job_lock() -> MutexGuard<'static, JobView> {
    JOB.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn job() -> JobView {
    job_lock().clone()
}

pub(crate) fn set_detail(progress: f32, detail: String) {
    let mut j = job_lock();
    j.progress = progress;
    j.detail = detail;
}

/// Shows `words` as the last action's outcome (when no job runs).
pub fn note(words: String, failed: bool) {
    let mut j = job_lock();
    if !j.running {
        j.result = words;
        j.failed = failed;
    }
}

/// Stops the running job (it keeps what is done).
pub fn stop_job() {
    if let Some(s) = STOP.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        s.request();
    }
}

/// What a job has to work with.
pub struct Ctx {
    pub root: PathBuf,
    pub store: Store,
    pub platform: Arc<dyn Platform>,
    pub stop: StopSignal,
}

impl Ctx {
    /// A progress reporter for file work: "{what}: 1.2 GB of 1.77 GB".
    fn progress(&self, what: String) -> impl FnMut(u64, u64) -> bool + '_ {
        let mut last = Instant::now() - Duration::from_secs(1);
        move |done, total| {
            if last.elapsed() >= Duration::from_millis(200) || done == total {
                last = Instant::now();
                set_detail(
                    done as f32 / total.max(1) as f32,
                    format!("{what}: {} of {}", gb(done), gb(total)),
                );
            }
            !self.stop.is_requested()
        }
    }

    fn free_bytes(&self) -> u64 {
        self.platform.device().map_or(0, |d| d.storage_free_bytes)
    }

    fn stopped(&self) -> bool {
        self.stop.is_requested()
    }
}

/// Runs `work` in the background as the one heavy job. Its `Ok` text is
/// the result line; `Err` is shown as a problem.
pub fn start(
    title: &str,
    root: &Path,
    platform: Arc<dyn Platform>,
    work: impl FnOnce(&Ctx) -> Result<String, String> + Send + 'static,
) -> Result<(), String> {
    let claim = crate::busy::claim("the model manager is working")?;
    let stop = StopSignal::new();
    *STOP.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());
    *job_lock() = JobView {
        running: true,
        title: title.into(),
        progress: -1.0,
        ..JobView::default()
    };
    let ctx = Ctx {
        root: root.to_path_buf(),
        store: store(root, platform.clone()),
        platform,
        stop,
    };
    let title = title.to_string();
    std::thread::Builder::new()
        .name("models".into())
        .spawn(move || {
            let _claim = claim;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&ctx)))
                .unwrap_or_else(|_| Err("Something went wrong inside the app.".into()));
            let stopped = ctx.stopped();
            match &outcome {
                Ok(r) => log::info!("models: {title}: {r}"),
                Err(e) => log::warn!("models: {title} failed: {e}"),
            }
            let mut j = job_lock();
            j.running = false;
            j.progress = -1.0;
            j.detail.clear();
            match outcome {
                Ok(r) => {
                    j.result = if stopped { format!("Stopped. {r}") } else { r };
                    j.failed = false;
                }
                Err(e) => {
                    j.result = e;
                    j.failed = true;
                }
            }
        })
        .map_err(|e| format!("Could not start: {e}"))?;
    Ok(())
}

// ---- what the Models page shows ----

/// One model on the Models page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelView {
    pub id: &'static str,
    pub name: String,
    /// "1.90 GB · 2 files".
    pub size: String,
    /// Where it is and whether its checksum was checked.
    pub state: String,
    pub on_phone: bool,
    /// Some file (or part of one) is on the phone.
    pub has_files: bool,
    /// Some file is not in the folder yet.
    pub can_save: bool,
    pub loaded: bool,
    pub problem: bool,
}

/// The folder card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderView {
    pub picked: bool,
    pub words: String,
    /// Complete model files in the app's storage that can move into the
    /// folder ("Move my downloads").
    pub to_move: usize,
    pub to_move_words: String,
}

pub fn candidate_files(c: &Candidate) -> Vec<&'static models::ModelFile> {
    c.file_ids().into_iter().filter_map(models::file).collect()
}

fn model_view(c: &Candidate, scan: &Scan, loaded: Option<&resident::Info>) -> ModelView {
    let files = candidate_files(c);
    let states: Vec<&FileState> = files.iter().filter_map(|f| scan.file(f.id)).collect();
    let bytes: u64 = files.iter().map(|f| f.bytes).sum();
    let on_phone = states.iter().all(|s| s.is_ready());
    let mut problem = false;
    let mut state = if on_phone {
        let mut places: Vec<String> = Vec::new();
        for s in &states {
            let w = s.place.as_ref().map(Place::words).unwrap_or_default();
            if !places.contains(&w) {
                places.push(w);
            }
        }
        let check = if states.iter().any(|s| s.checked == Some(false)) {
            problem = true;
            "checksum WRONG: delete and download again"
        } else if states.iter().all(|s| s.checked == Some(true)) {
            "checksum OK"
        } else {
            "checksum not checked yet"
        };
        format!("On the phone, {}. {check}.", places.join("; "))
    } else {
        let have: u64 = states.iter().map(|s| s.have()).sum();
        if have > 0 {
            format!(
                "Not complete: {} of {} on the phone. Download carries on from there.",
                gb(have),
                gb(bytes)
            )
        } else {
            "Not on the phone.".into()
        }
    };
    let is_loaded = loaded.is_some_and(|l| l.candidate == c.id);
    if let Some(l) = loaded.filter(|l| l.candidate == c.id) {
        state.push_str(&format!(" In memory now ({}).", l.words));
    }
    let can_save = states.iter().any(|s| {
        s.in_app.is_some() || matches!(s.place, Some(Place::Linked(_)) | Some(Place::App(_)))
    });
    ModelView {
        id: c.id,
        name: c.name.to_string(),
        size: format!(
            "{}{}",
            gb(bytes),
            if files.len() > 1 {
                format!(" · {} files", files.len())
            } else {
                String::new()
            }
        ),
        state,
        on_phone,
        has_files: states.iter().any(|s| s.have() > 0 || s.in_app.is_some()),
        can_save,
        loaded: is_loaded,
        problem,
    }
}

pub fn folder_view(scan: &Scan) -> FolderView {
    let in_app: Vec<&FileState> = scan.files.iter().filter(|f| f.in_app.is_some()).collect();
    let to_move_bytes: u64 = in_app.iter().map(|f| f.file.bytes).sum();
    let (picked, words) = match &scan.folder {
        store::FolderState::NotPicked => (
            false,
            "Pick a folder for your models (make one called \"StoryFilm Models\"). Models there stay when the app is uninstalled; after a reinstall, pick it again.".to_string(),
        ),
        store::FolderState::Ready(f) => (
            true,
            format!(
                "Models folder: {}. New downloads go here and stay if the app is uninstalled.",
                f.name
            ),
        ),
        store::FolderState::Lost(f) => (
            false,
            format!(
                "Pick the folder \"{}\" again: Android no longer lets the app use it (this happens after a reinstall).",
                f.name
            ),
        ),
    };
    FolderView {
        picked,
        words,
        to_move: in_app.len(),
        to_move_words: if in_app.is_empty() {
            String::new()
        } else {
            format!(
                "{} model file{} ({}) in the app's storage would be lost on uninstall.",
                in_app.len(),
                if in_app.len() == 1 { "" } else { "s" },
                gb(to_move_bytes)
            )
        },
    }
}

/// Everything the Models page shows. Asks Android about the folder, so
/// call it off the screen's thread.
pub fn views(root: &Path, platform: Arc<dyn Platform>) -> (FolderView, Vec<ModelView>) {
    let scan = store(root, platform).scan();
    let loaded = resident::info();
    let models = models::CANDIDATES
        .iter()
        .map(|c| model_view(c, &scan, loaded.as_ref()))
        .collect();
    (folder_view(&scan), models)
}

// ---- the buttons ----

/// Polls a picker started with `command` until the person is done.
fn wait_for_picker(ctx: &Ctx, status: &str) -> Result<Value, String> {
    let started = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let v = ctx.platform.bridge(status, json!({}))?;
        match v.get("state").and_then(Value::as_str) {
            Some("picking") if started.elapsed() < Duration::from_secs(1800) => continue,
            _ => return Ok(v),
        }
    }
}

/// "Pick folder".
pub fn pick_folder(ctx: &Ctx) -> Result<String, String> {
    ctx.platform.bridge("folder_pick", json!({}))?;
    set_detail(
        -1.0,
        "Pick the folder, then press \"Use this folder\".".into(),
    );
    let v = wait_for_picker(ctx, "folder_pick_status")?;
    match v.get("state").and_then(Value::as_str) {
        Some("done") => {
            let tree = v.get("tree").and_then(Value::as_str).unwrap_or_default();
            let name = v.get("name").and_then(Value::as_str).unwrap_or("folder");
            ctx.store.set_folder(tree, name)?;
            let scan = ctx.store.scan();
            let found = scan
                .files
                .iter()
                .filter(|f| matches!(f.place, Some(Place::Folder(_))))
                .count();
            let fv = folder_view(&scan);
            let mut r = format!("Using the folder \"{name}\". Model files found in it: {found}.");
            if fv.to_move > 0 {
                r.push_str(" Press \"Move my downloads\" to move the ones in the app's storage.");
            }
            Ok(r)
        }
        Some("cancelled") => Ok("No folder picked.".into()),
        _ => Err(v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("The folder picker did not work.")
            .to_string()),
    }
}

/// Copies files into the folder (checking each copy) and deletes the
/// other copy. Used by "Move my downloads" and "Save to phone".
fn copy_all(ctx: &Ctx, ids: &[&'static str]) -> Result<String, String> {
    let mut done = Vec::new();
    for id in ids {
        if ctx.stopped() {
            break;
        }
        let scan = ctx.store.scan();
        let Some(state) = scan.file(id).cloned() else {
            continue;
        };
        let name = state.file.local_name();
        let mut progress = ctx.progress(format!("Copying and checking {name}"));
        if ctx
            .store
            .copy_to_folder(&state, ctx.free_bytes(), &mut progress)?
        {
            done.push(name);
        }
    }
    Ok(if done.is_empty() {
        "Nothing to move.".into()
    } else {
        format!(
            "In the models folder now, checksum OK: {}. Nothing was downloaded again.",
            done.join(", ")
        )
    })
}

/// "Move my downloads": every complete file in the app's storage.
pub fn move_downloads(ctx: &Ctx) -> Result<String, String> {
    let scan = ctx.store.scan();
    scan.folder
        .ready()
        .ok_or("Pick the StoryFilm Models folder first.")?;
    let ids: Vec<&'static str> = scan
        .files
        .iter()
        .filter(|f| f.in_app.is_some())
        .map(|f| f.file.id)
        .collect();
    copy_all(ctx, &ids)
}

/// "Save to phone": the model's files go into the folder.
pub fn save_to_phone(ctx: &Ctx, candidate: &str) -> Result<String, String> {
    let c = models::candidate(candidate).ok_or("unknown model")?;
    let scan = ctx.store.scan();
    scan.folder
        .ready()
        .ok_or("Pick the StoryFilm Models folder first.")?;
    let ids: Vec<&'static str> = candidate_files(c)
        .iter()
        .filter(|f| {
            scan.file(f.id).is_some_and(|s| {
                s.in_app.is_some()
                    || matches!(s.place, Some(Place::Linked(_)) | Some(Place::App(_)))
            })
        })
        .map(|f| f.id)
        .collect();
    copy_all(ctx, &ids)
}

/// "Download": the model's missing files, into the folder when picked.
pub fn download(ctx: &Ctx, candidate: &'static str) -> Result<String, String> {
    let scan = ctx.store.scan();
    let plan = Plan::new(&ctx.store, &scan, &[candidate], ctx.free_bytes());
    if !plan.fits() {
        return Err(plan.summary());
    }
    let sink: speedtest::Sink = Arc::new(|u| match u {
        Update::Status(w) => set_detail(-1.0, w),
        Update::Progress(f, d) => set_detail(f, d),
        _ => {}
    });
    let mut got = Vec::new();
    for f in plan.files.iter().filter(|f| !f.is_ready()) {
        match speedtest::download(ctx.platform.as_ref(), f, &ctx.stop, &sink)? {
            Some(_) => {
                ctx.store.downloaded(f.file)?;
                got.push(f.file.local_name());
            }
            None => return Ok("What was downloaded is kept.".into()),
        }
    }
    let to = match scan.folder.ready() {
        Some(f) => format!("into \"{}\"", f.name),
        None => {
            "into the app's storage (pick a models folder to keep models after an uninstall)".into()
        }
    };
    Ok(if got.is_empty() {
        "All files are on the phone already.".into()
    } else {
        format!("Downloaded {to}, checksum OK: {}.", got.join(", "))
    })
}

/// "Use from phone": the person picks model files anywhere on the phone;
/// each is matched by size and checksum and used where it is.
pub fn use_from_phone(ctx: &Ctx) -> Result<String, String> {
    ctx.platform.bridge("files_pick", json!({}))?;
    set_detail(-1.0, "Pick the model files.".into());
    let v = wait_for_picker(ctx, "files_pick_status")?;
    if v.get("state").and_then(Value::as_str) != Some("done") {
        return Ok("No file picked.".into());
    }
    let picked: Vec<Doc> =
        serde_json::from_value(v.get("files").cloned().unwrap_or(Value::Null)).unwrap_or_default();
    let mut used = Vec::new();
    let mut problems = Vec::new();
    for d in &picked {
        if ctx.stopped() {
            break;
        }
        let mut progress = ctx.progress(format!("Checking {}", d.name));
        match ctx.store.link(d, &mut progress) {
            Ok(Some(f)) => used.push(format!("{} (as {})", d.name, f.local_name())),
            Ok(None) => {}
            Err(e) => {
                ctx.platform
                    .bridge("doc_release", json!({ "uri": d.uri }))
                    .ok();
                problems.push(e);
            }
        }
    }
    let mut r = if used.is_empty() {
        String::new()
    } else {
        format!(
            "Used where they are, checksum OK, no copy made: {}.",
            used.join(", ")
        )
    };
    if !problems.is_empty() {
        if !r.is_empty() {
            r.push(' ');
        }
        r.push_str(&problems.join(" "));
        if used.is_empty() {
            return Err(r);
        }
    }
    Ok(r)
}

/// "Delete" (after the second tap): the model's files go from the phone.
/// Files picked with "Use from phone" are only forgotten.
pub fn delete(ctx: &Ctx, candidate: &str) -> Result<String, String> {
    let c = models::candidate(candidate).ok_or("unknown model")?;
    if resident::info().is_some_and(|i| i.candidate == c.id) {
        resident::unload();
    }
    let others_using = |id: &str| {
        models::CANDIDATES
            .iter()
            .filter(|o| o.id != c.id && o.file_ids().contains(&id))
            .map(|o| o.name)
            .collect::<Vec<_>>()
    };
    let mut kept = Vec::new();
    for f in candidate_files(c) {
        let users = others_using(f.id);
        if !users.is_empty() {
            kept.push(format!(
                "{} (also used by {})",
                f.local_name(),
                users.join(", ")
            ));
            continue;
        }
        ctx.store.delete(f)?;
    }
    let mut r = format!("{} deleted.", c.name);
    if !kept.is_empty() {
        r.push_str(&format!(" Kept: {}.", kept.join(", ")));
    }
    Ok(r)
}

/// Checks the checksum of every file of `ids` not checked yet.
pub fn ensure_checked(ctx: &Ctx, ids: &[&'static str]) -> Result<bool, String> {
    ensure_checked_with(&ctx.store, ids, &mut |name, done, total| {
        set_detail(
            done as f32 / total.max(1) as f32,
            format!("Checking {name}: {} of {}", gb(done), gb(total)),
        );
        !ctx.stopped()
    })
}

/// Checks (SHA-256) each file of `ids` that was not checked yet, and
/// opens nothing. `Ok(false)` when stopped; `Err` names a damaged file.
pub fn ensure_checked_with(
    store: &Store,
    ids: &[&'static str],
    progress: &mut dyn FnMut(&str, u64, u64) -> bool,
) -> Result<bool, String> {
    let scan = store.scan();
    for id in ids {
        let Some(s) = scan.file(id) else { continue };
        let name = s.file.local_name();
        if !s.is_ready() {
            return Err(format!("{name} is not on the phone."));
        }
        let ok = match s.checked {
            Some(ok) => ok,
            None => match store.check(s, &mut |d, t| progress(&name, d, t))? {
                Some(ok) => ok,
                None => return Ok(false),
            },
        };
        if !ok {
            return Err(format!(
                "{name} is damaged or another version (checksum differs). Delete the model and download it again."
            ));
        }
    }
    Ok(true)
}

/// Opens the files of a picture model for the engine (checked first).
/// `None` when stopped.
pub fn open_picture_files(
    store: &Store,
    setup: &PictureSetup,
    progress: &mut dyn FnMut(&str, u64, u64) -> bool,
) -> Result<Option<(PictureFiles, Vec<EngineFile>)>, String> {
    let ids: Vec<&'static str> = [Some(setup.diffusion), setup.llm, setup.vae, setup.lora]
        .into_iter()
        .flatten()
        .collect();
    if !ensure_checked_with(store, &ids, progress)? {
        return Ok(None);
    }
    let scan = store.scan();
    let mut open = Vec::new();
    let mut path = |id: &str| -> Result<PathBuf, String> {
        let s = scan
            .file(id)
            .ok_or_else(|| format!("{id} is not in the list"))?;
        let f = store.open_for_engine(s)?;
        let p = f.path.clone();
        open.push(f);
        Ok(p)
    };
    let files = PictureFiles {
        diffusion: path(setup.diffusion)?,
        llm: setup.llm.map(&mut path).transpose()?,
        vae: setup.vae.map(&mut path).transpose()?,
        lora: setup.lora.map(&mut path).transpose()?,
    };
    Ok(Some((files, open)))
}

/// Opens one file for the engine (checked first). `None` when stopped.
pub fn open_file(
    store: &Store,
    id: &'static str,
    progress: &mut dyn FnMut(&str, u64, u64) -> bool,
) -> Result<Option<EngineFile>, String> {
    if !ensure_checked_with(store, &[id], progress)? {
        return Ok(None);
    }
    let scan = store.scan();
    let s = scan
        .file(id)
        .ok_or_else(|| format!("{id} is not in the list"))?;
    store.open_for_engine(s).map(Some)
}

#[cfg(test)]
mod tests;
