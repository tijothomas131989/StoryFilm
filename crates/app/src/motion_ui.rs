//! Connects the motion test card (Speed test page) to [`crate::motion`].
//! Looking at the model files asks Android about the folder, so the file
//! list is read off the screen's thread.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use slint::{ComponentHandle, Timer, TimerMode};

use crate::motion::{self, Choice};
use crate::platform::Platform;
use crate::speedtest::plan::gb;
use crate::speedtest::results::duration;
use crate::{MainWindow, Motion};

struct State {
    root: PathBuf,
    platform: Arc<dyn Platform>,
    was_running: Cell<bool>,
    last_page: Cell<i32>,
    _poll: Timer,
}

fn choice(ui: &MainWindow) -> Choice {
    let m = ui.global::<Motion>();
    Choice {
        fast: m.get_speed() == 0,
        camera: m.get_camera() == 0,
    }
}

/// The file list with sizes and licences, and whether it can start.
fn refresh(ui: &MainWindow, s: &State) {
    let (root, platform, choice) = (s.root.clone(), s.platform.clone(), choice(ui));
    let read = move || {
        let store = crate::models::store(&root, platform.clone());
        let free = platform.device().map_or(0, |d| d.storage_free_bytes);
        let plan = motion::plan(&store, choice, free);
        (motion::files_words(&plan), plan.fits())
    };
    let show = |ui: &MainWindow, (words, fits): (String, bool)| {
        let m = ui.global::<Motion>();
        m.set_files_text(words.into());
        m.set_can_start(fits);
    };
    if cfg!(target_os = "android") {
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let r = read();
            let _ = weak.upgrade_in_event_loop(move |ui| show(&ui, r));
        });
    } else {
        show(ui, read());
    }
}

fn last_words(s: &State) -> (String, bool) {
    match motion::load_last(&s.root) {
        Some(c) => (format!("Last clip: {}", c.summary()), true),
        None => (String::new(), false),
    }
}

fn poll(ui: &MainWindow, s: &State) {
    let m = ui.global::<Motion>();
    let st = motion::status();
    m.set_running(st.running);
    m.set_stopping(st.stopping);
    m.set_progress(st.progress);
    m.set_words(st.words.clone().into());
    if st.running {
        let mut live = format!(
            "Time {} · memory {} (peak {})",
            duration(st.elapsed_s),
            gb(st.memory_mb * 1_000_000),
            gb(st.peak_mb * 1_000_000)
        );
        if let Some(h) = &st.heat {
            live.push_str(&format!(" · phone {}", h.summary()));
        }
        m.set_live(live.into());
    }
    let other = match crate::busy::current() {
        Some(what) if !st.running => what.to_string(),
        _ => String::new(),
    };
    m.set_other_busy(other.into());

    let page = ui.get_page();
    let came = page == 1 && s.last_page.get() != 1;
    let ended = s.was_running.get() && !st.running;
    s.last_page.set(page);
    s.was_running.set(st.running);
    if came || ended {
        refresh(ui, s);
        let (mut result, has_clip) = last_words(s);
        if ended {
            if let Some(e) = &st.error {
                result = e.clone();
            } else if st.stopped {
                result = "Stopped. Downloads are kept.".into();
            }
        }
        m.set_result(result.into());
        m.set_has_clip(has_clip);
        m.set_problem(
            motion::unfinished(&s.root)
                .map(|u| u.words())
                .unwrap_or_default()
                .into(),
        );
    }
}

/// Connects the card. `root` is the app's data folder.
pub fn connect(ui: &MainWindow, root: &Path, platform: Arc<dyn Platform>) {
    let s = Rc::new(State {
        root: root.to_path_buf(),
        platform,
        was_running: Cell::new(motion::status().running),
        last_page: Cell::new(-1),
        _poll: Timer::default(),
    });
    s._poll
        .start(TimerMode::Repeated, Duration::from_millis(500), {
            let (weak, s) = (ui.as_weak(), Rc::downgrade(&s));
            move || {
                if let (Some(ui), Some(s)) = (weak.upgrade(), s.upgrade()) {
                    poll(&ui, &s);
                }
            }
        });
    poll(ui, &s);

    let with = |f: fn(&MainWindow, &State)| {
        let (weak, s) = (ui.as_weak(), s.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                f(&ui, &s);
            }
        }
    };
    let m = ui.global::<Motion>();
    m.on_changed(with(refresh));
    m.on_start(with(|ui, s| {
        let m = ui.global::<Motion>();
        m.set_problem("".into());
        motion::forget_unfinished(&s.root);
        // Android asks once; saying no only hides the progress notice.
        let _ = s.platform.bridge("ask_notifications", json!({}));
        match motion::start(&s.root, s.platform.clone(), choice(ui)) {
            Ok(()) => {
                s.was_running.set(true);
                m.set_running(true);
                m.set_words("Getting ready…".into());
                m.set_live("".into());
            }
            Err(e) => m.set_result(e.into()),
        }
    }));
    m.on_stop(motion::stop);
    m.on_play(with(|ui, s| {
        let Some(c) = motion::load_last(&s.root) else {
            return;
        };
        if let Err(e) = s.platform.bridge("play_video", json!({ "path": c.path })) {
            ui.global::<Motion>().set_result(e.into());
        }
    }));
    m.on_share(with(|ui, s| {
        let Some(c) = motion::load_last(&s.root) else {
            return;
        };
        let name = format!("StoryFilm motion test {}.mp4", c.finished_at_ms / 1000);
        if let Err(e) = s
            .platform
            .bridge("share_video", json!({ "path": c.path, "name": name }))
        {
            ui.global::<Motion>().set_result(e.into());
        }
    }));
    m.on_copy(with(|ui, s| {
        let mut parts: Vec<String> = Vec::new();
        if let Some(u) = motion::unfinished(&s.root) {
            parts.push(u.words());
            parts.push(format!(
                "Steps before it closed (s): {:?}",
                u.step_s.iter().map(|x| x.round()).collect::<Vec<_>>()
            ));
        }
        if let Some(c) = motion::load_last(&s.root) {
            parts.push(c.report());
        }
        let st = motion::status();
        if let Some(e) = st.error {
            parts.push(format!("Last try failed: {e}"));
        }
        let text = parts.join("\n\n");
        let m = ui.global::<Motion>();
        match s.platform.bridge("copy", json!({ "text": text })) {
            Ok(_) => m.set_result("Copied. Paste it to Claude.".into()),
            Err(e) => m.set_result(e.into()),
        }
    }));
}
