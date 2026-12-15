//! Connects the Models page to [`crate::models`]. Each button starts one
//! background job; a timer shows its progress. Looking at the folder asks
//! Android, so the page is refreshed off the screen's thread.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use crate::models::{self, Ctx};
use crate::platform::Platform;
use crate::{MainWindow, ModelItem, Models};

struct State {
    root: PathBuf,
    platform: Arc<dyn Platform>,
    was_running: Cell<bool>,
    last_page: Cell<i32>,
    _poll: Timer,
}

fn show(ui: &MainWindow, folder: models::FolderView, items: Vec<models::ModelView>) {
    let m = ui.global::<Models>();
    m.set_folder_picked(folder.picked);
    m.set_folder_text(folder.words.into());
    m.set_to_move(folder.to_move as i32);
    m.set_to_move_text(folder.to_move_words.into());
    let rows: Vec<ModelItem> = items
        .into_iter()
        .map(|v| ModelItem {
            id: v.id.into(),
            name: v.name.into(),
            size: v.size.into(),
            state: v.state.into(),
            on_phone: v.on_phone,
            has_files: v.has_files,
            can_save: v.can_save,
            loaded: v.loaded,
            problem: v.problem,
        })
        .collect();
    m.set_items(ModelRc::new(VecModel::from(rows)));
}

/// Reads where the models are and shows it. On the phone this asks
/// Android about the folder, so it runs off the screen's thread.
fn refresh(ui: &MainWindow, s: &State) {
    let (root, platform) = (s.root.clone(), s.platform.clone());
    if cfg!(target_os = "android") {
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let (folder, items) = models::views(&root, platform);
            let _ = weak.upgrade_in_event_loop(move |ui| show(&ui, folder, items));
        });
    } else {
        let (folder, items) = models::views(&root, platform);
        show(ui, folder, items);
    }
}

fn poll(ui: &MainWindow, s: &State) {
    let m = ui.global::<Models>();
    let j = models::job();
    m.set_job_running(j.running);
    m.set_job_title(j.title.into());
    m.set_job_progress(j.progress);
    m.set_job_detail(j.detail.into());
    m.set_job_result(j.result.into());
    m.set_job_failed(j.failed);
    let other = match crate::busy::current() {
        Some(what) if !j.running => format!("Please wait: {what}."),
        _ => String::new(),
    };
    m.set_other_busy(other.into());
    let page = ui.get_page();
    let came = page == 2 && s.last_page.get() != 2;
    let ended = s.was_running.get() && !j.running;
    s.last_page.set(page);
    s.was_running.set(j.running);
    if came || ended {
        refresh(ui, s);
    }
}

type Work = fn(&Ctx, &str) -> Result<String, String>;

/// Starts `work` as the Models page's job; a problem starting shows on
/// the page.
fn run(ui: &MainWindow, s: &State, title: &str, arg: &str, work: Work) {
    let arg = arg.to_string();
    if let Err(e) = models::start(title, &s.root, s.platform.clone(), move |ctx| {
        work(ctx, &arg)
    }) {
        models::note(e, true);
    }
    poll(ui, s);
}

fn candidate(id: &str) -> Result<&'static str, String> {
    storyfilm_domain::models::candidate(id)
        .map(|c| c.id)
        .ok_or_else(|| "unknown model".to_string())
}

/// Connects the Models page. `root` is the app's data folder.
pub fn connect(ui: &MainWindow, root: &Path, platform: Arc<dyn Platform>) {
    let s = Rc::new(State {
        root: root.to_path_buf(),
        platform,
        was_running: Cell::new(models::job().running),
        last_page: Cell::new(-1),
        _poll: Timer::default(),
    });
    refresh(ui, &s);
    s._poll
        .start(TimerMode::Repeated, Duration::from_millis(300), {
            let (weak, s) = (ui.as_weak(), Rc::downgrade(&s));
            move || {
                if let (Some(ui), Some(s)) = (weak.upgrade(), s.upgrade()) {
                    poll(&ui, &s);
                }
            }
        });

    let m = ui.global::<Models>();
    let button = |title: &'static str, work: Work| {
        let (weak, s) = (ui.as_weak(), s.clone());
        move |arg: slint::SharedString| {
            if let Some(ui) = weak.upgrade() {
                run(&ui, &s, title, &arg, work);
            }
        }
    };
    let plain = |title: &'static str, work: Work| {
        let f = button(title, work);
        move || f(slint::SharedString::default())
    };

    m.on_pick_folder(plain("Picking the models folder", |ctx, _| {
        models::pick_folder(ctx)
    }));
    m.on_move_downloads(plain("Moving your downloads", |ctx, _| {
        models::move_downloads(ctx)
    }));
    m.on_use_from_phone(plain("Using model files from the phone", |ctx, _| {
        models::use_from_phone(ctx)
    }));
    m.on_download(button("Downloading", |ctx, id| {
        models::download(ctx, candidate(id)?)
    }));
    m.on_save_to_phone(button("Saving to the models folder", |ctx, id| {
        models::save_to_phone(ctx, id)
    }));
    m.on_load(button("Loading into memory", |ctx, id| {
        models::resident::load(ctx, candidate(id)?)
    }));
    m.on_delete(button("Deleting", models::delete));
    m.on_unload({
        let (weak, s) = (ui.as_weak(), s.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let words = match models::resident::unload() {
                Some(id) => format!(
                    "{} is out of memory.",
                    storyfilm_domain::models::candidate(id).map_or(id, |c| c.name)
                ),
                None => "No model was in memory.".into(),
            };
            models::note(words, false);
            poll(&ui, &s);
            refresh(&ui, &s);
        }
    });
    m.on_stop(models::stop_job);
}
