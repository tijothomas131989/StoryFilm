//! Connects the "Make a film" page to [`crate::film::job`]. The film is
//! made on its own thread; this side polls its state twice a second, so a
//! screen that was closed and opened again picks up where it was.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use slint::{ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, Timer, TimerMode};
use storyfilm_application::media;
use storyfilm_domain::{CameraMove, Language, TimeOfDay, Weather};

use crate::film::job::{self, Draft, FilmResult, Paths, ShotDraft};
use crate::platform::Platform;
use crate::{Film, MainWindow, ShotRow};

/// The lengths offered on the screen, in ms (Film.lengths).
const LENGTHS_MS: [u32; 8] = [2_000, 3_000, 4_000, 5_000, 6_000, 8_000, 10_000, 12_000];
const MAX_PICTURES: usize = 12;

struct State {
    paths: Paths,
    root: PathBuf,
    speedtest_pictures: PathBuf,
    platform: Arc<dyn Platform>,
    draft: RefCell<Draft>,
    thumbs: RefCell<HashMap<PathBuf, Image>>,
    picking: Cell<bool>,
    saving: Cell<bool>,
    /// What the screen showed last time, so the poll only redraws changes.
    was_running: Cell<bool>,
    _poll: Timer,
}

fn index_of<T: PartialEq>(all: &[T], v: T) -> i32 {
    all.iter().position(|x| *x == v).unwrap_or(0) as i32
}

fn length_index(ms: u32) -> i32 {
    LENGTHS_MS
        .iter()
        .enumerate()
        .min_by_key(|(_, l)| l.abs_diff(ms))
        .map_or(2, |(i, _)| i as i32)
}

/// A small copy of the picture for the screen (320 px wide at most).
fn thumbnail(path: &Path) -> Option<Image> {
    let img = media::Image::from_bytes(&std::fs::read(path).ok()?).ok()?;
    let w = img.width.min(320);
    let h = (u64::from(img.height) * u64::from(w) / u64::from(img.width)).max(1) as u32;
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        let sy = (u64::from(y) * u64::from(img.height) / u64::from(h)) as u32;
        for x in 0..w {
            let sx = (u64::from(x) * u64::from(img.width) / u64::from(w)) as u32;
            let i = ((sy * img.width + sx) * 3) as usize;
            rgb.extend_from_slice(&img.rgb[i..i + 3]);
        }
    }
    let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&rgb, w, h);
    Some(Image::from_rgb8(buffer))
}

fn total_words(draft: &Draft) -> String {
    let n = draft.shots.len();
    format!(
        "{n} picture{}, {:.0} s",
        if n == 1 { "" } else { "s" },
        f64::from(draft.total_ms()) / 1000.0
    )
}

fn show_draft(ui: &MainWindow, s: &State) {
    let draft = s.draft.borrow();
    let mut thumbs = s.thumbs.borrow_mut();
    let rows: Vec<ShotRow> = draft
        .shots
        .iter()
        .map(|shot| ShotRow {
            picture: thumbs
                .entry(shot.picture.clone())
                .or_insert_with(|| thumbnail(&shot.picture).unwrap_or_default())
                .clone(),
            camera: index_of(CameraMove::ALL, shot.camera),
            weather: index_of(Weather::ALL, shot.weather),
            time: index_of(TimeOfDay::ALL, shot.time),
            length: length_index(shot.ms),
            caption: shot.caption.as_str().into(),
        })
        .collect();
    let film = ui.global::<Film>();
    film.set_shots(ModelRc::from(rows.as_slice()));
    film.set_language(index_of(&Language::ALL, draft.language));
    film.set_total_words(total_words(&draft).into());
}

fn save(s: &State) {
    if let Err(e) = job::save_draft(&s.paths, &s.draft.borrow()) {
        log::error!("could not save the film draft: {e}");
    }
}

/// "StoryFilm 2026-12-14 18.05.mp4" (UTC).
fn film_name(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let (h, m) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
    // Days since 1970 to a calendar date (Howard Hinnant's method).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("StoryFilm {y}-{mo:02}-{d:02} {h:02}.{m:02}.mp4")
}

fn last_film(s: &State) -> Option<FilmResult> {
    job::status().finished.or_else(|| job::load_last(&s.paths))
}

fn show_film(ui: &MainWindow, s: &State) {
    let film = ui.global::<Film>();
    match last_film(s) {
        Some(r) => {
            film.set_has_film(true);
            film.set_film_facts(r.summary().into());
            film.set_results_text(r.report().into());
        }
        None => {
            film.set_has_film(false);
            film.set_results_text("".into());
        }
    }
}

fn speedtest_pictures(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "img"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn add_pictures(ui: &MainWindow, s: &State, files: &[PathBuf]) {
    {
        let mut draft = s.draft.borrow_mut();
        for f in files {
            if draft.shots.len() >= MAX_PICTURES {
                break;
            }
            let n = draft.shots.len();
            draft.shots.push(ShotDraft::new(f.clone(), n));
        }
    }
    save(s);
    show_draft(ui, s);
}

/// Reads the film's state and shows it. Called twice a second.
fn poll(ui: &MainWindow, s: &State) {
    let film = ui.global::<Film>();
    let status = job::status();
    film.set_running(status.running);
    film.set_stopping(status.stopping);
    if status.running {
        film.set_progress(status.progress);
        let mut words = status.words.clone();
        if status.elapsed_s > 0.0 {
            words.push_str(&format!(
                " · {}",
                crate::speedtest::results::duration(status.elapsed_s)
            ));
        }
        film.set_progress_words(words.into());
        film.set_status(
            if status.stopping {
                "Stopping after this frame…"
            } else {
                "Making your film. You can leave the app: it keeps going, and a notification shows the progress."
            }
            .into(),
        );
    } else if s.was_running.get() {
        // Just ended.
        film.set_progress(-1.0);
        film.set_progress_words("".into());
        let words = if let Some(e) = &status.error {
            format!("The film could not be made: {e}")
        } else if status.stopped {
            "Stopped. The shots already made are kept: press Make film to carry on.".into()
        } else if let Some(r) = &status.finished {
            format!("Your film is ready: {}", r.summary())
        } else {
            String::new()
        };
        film.set_status(words.into());
        show_film(ui, s);
    }
    s.was_running.set(status.running);

    if s.picking.get() {
        match s.platform.bridge("pick_status", json!({})) {
            Ok(v) => {
                let state = v.get("state").and_then(Value::as_str).unwrap_or("");
                if !matches!(state, "picking" | "reading") {
                    s.picking.set(false);
                    film.set_picking(false);
                    let files: Vec<PathBuf> = v
                        .get("files")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(PathBuf::from)
                                .collect()
                        })
                        .unwrap_or_default();
                    add_pictures(ui, s, &files);
                    let error = v.get("error").and_then(Value::as_str);
                    if let Some(e) = error {
                        film.set_status(e.into());
                    } else if !files.is_empty() {
                        film.set_status(
                            "Choose how each picture moves and looks, then press Make film.".into(),
                        );
                    }
                }
            }
            Err(e) => {
                s.picking.set(false);
                film.set_picking(false);
                film.set_status(e.into());
            }
        }
    }
    if s.saving.get()
        && let Ok(v) = s.platform.bridge("save_status", json!({}))
    {
        match v.get("state").and_then(Value::as_str) {
            Some("saved") => {
                s.saving.set(false);
                let place = v.get("where").and_then(Value::as_str).unwrap_or("Movies");
                film.set_status(format!("Saved to {place}.").into());
            }
            Some("failed") | Some("cancelled") => {
                s.saving.set(false);
                let why = v
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("not saved");
                film.set_status(format!("The film was not saved ({why}).").into());
            }
            _ => {}
        }
    }
}

/// Connects the film page. `root` is the app's data folder.
pub fn connect(ui: &MainWindow, root: &Path, platform: Arc<dyn Platform>) {
    let paths = Paths::new(root);
    let s = Rc::new(State {
        draft: RefCell::new(job::load_draft(&paths)),
        speedtest_pictures: crate::speedtest::Paths::new(root).dir.join("pictures"),
        root: root.to_path_buf(),
        paths,
        platform,
        thumbs: RefCell::new(HashMap::new()),
        picking: Cell::new(false),
        saving: Cell::new(false),
        was_running: Cell::new(false),
        _poll: Timer::default(),
    });
    show_draft(ui, &s);
    show_film(ui, &s);
    let film = ui.global::<Film>();
    film.set_speedtest_pictures(!speedtest_pictures(&s.speedtest_pictures).is_empty());
    if job::status().running {
        s.was_running.set(true);
    }
    poll(ui, &s);
    s._poll
        .start(TimerMode::Repeated, Duration::from_millis(500), {
            let (weak, s) = (ui.as_weak(), Rc::downgrade(&s));
            move || {
                if let (Some(ui), Some(s)) = (weak.upgrade(), s.upgrade()) {
                    poll(&ui, &s);
                }
            }
        });

    let with = |f: fn(&MainWindow, &State)| {
        let (weak, s) = (ui.as_weak(), s.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                f(&ui, &s);
            }
        }
    };

    film.on_add_gallery(with(|ui, s| {
        let left = MAX_PICTURES.saturating_sub(s.draft.borrow().shots.len());
        let film = ui.global::<Film>();
        match s.platform.bridge(
            "pick_pictures",
            json!({ "dir": s.paths.pictures().to_string_lossy(), "max": left }),
        ) {
            Ok(_) => {
                s.picking.set(true);
                film.set_picking(true);
                film.set_status("Pick your pictures (3 to 6 make a good film).".into());
            }
            Err(e) => film.set_status(e.into()),
        }
    }));

    film.on_add_speedtest(with(|ui, s| {
        let dir = s.paths.pictures();
        let _ = std::fs::create_dir_all(&dir);
        let mut copied = Vec::new();
        let left = MAX_PICTURES.saturating_sub(s.draft.borrow().shots.len());
        for p in speedtest_pictures(&s.speedtest_pictures)
            .into_iter()
            .take(left.min(6))
        {
            // A copy: Start over in the speed test deletes its pictures.
            let to = dir.join(format!(
                "speed-{}",
                p.file_name().unwrap_or_default().to_string_lossy()
            ));
            if std::fs::copy(&p, &to).is_ok() {
                copied.push(to);
            }
        }
        add_pictures(ui, s, &copied);
    }));

    film.on_add_test(with(|ui, s| match job::test_draft(&s.paths) {
        Ok(draft) => {
            *s.draft.borrow_mut() = draft;
            save(s);
            show_draft(ui, s);
            ui.global::<Film>()
                .set_status("Three test pictures added. Press Make film.".into());
        }
        Err(e) => ui.global::<Film>().set_status(e.into()),
    }));

    film.on_remove({
        let (weak, s) = (ui.as_weak(), s.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            {
                let mut d = s.draft.borrow_mut();
                if (i as usize) < d.shots.len() {
                    d.shots.remove(i as usize);
                }
            }
            save(&s);
            show_draft(&ui, &s);
        }
    });

    film.on_move_up({
        let (weak, s) = (ui.as_weak(), s.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            let i = i as usize;
            {
                let mut d = s.draft.borrow_mut();
                if i > 0 && i < d.shots.len() {
                    d.shots.swap(i - 1, i);
                }
            }
            save(&s);
            show_draft(&ui, &s);
        }
    });

    film.on_changed({
        let (weak, s) = (ui.as_weak(), s.clone());
        move |i, what, v| {
            let Some(ui) = weak.upgrade() else { return };
            let v = v.max(0) as usize;
            {
                let mut d = s.draft.borrow_mut();
                let Some(shot) = d.shots.get_mut(i as usize) else {
                    return;
                };
                match what {
                    0 => shot.camera = CameraMove::ALL[v.min(CameraMove::ALL.len() - 1)],
                    1 => shot.weather = Weather::ALL[v.min(Weather::ALL.len() - 1)],
                    2 => shot.time = TimeOfDay::ALL[v.min(TimeOfDay::ALL.len() - 1)],
                    _ => shot.ms = LENGTHS_MS[v.min(LENGTHS_MS.len() - 1)],
                }
            }
            save(&s);
            let film = ui.global::<Film>();
            film.set_total_words(total_words(&s.draft.borrow()).into());
        }
    });

    film.on_caption_edited({
        let s = s.clone();
        move |i, text| {
            if let Some(shot) = s.draft.borrow_mut().shots.get_mut(i as usize) {
                shot.caption = text.to_string();
            }
            save(&s);
        }
    });

    film.on_language_changed({
        let s = s.clone();
        move |i| {
            s.draft.borrow_mut().language = Language::ALL[(i.max(0) as usize).min(2)];
            save(&s);
        }
    });

    film.on_make(with(|ui, s| {
        let film = ui.global::<Film>();
        // Rendering works without it; this only shows the progress notice.
        let _ = s.platform.bridge("ask_notifications", json!({}));
        let draft = s.draft.borrow().clone();
        match job::start(&s.root, s.platform.clone(), draft) {
            Ok(()) => {
                s.was_running.set(true);
                film.set_running(true);
                film.set_status("Getting ready…".into());
            }
            Err(e) => film.set_status(e.into()),
        }
    }));

    film.on_stop(job::stop);

    film.on_play(with(|ui, s| {
        let Some(r) = last_film(s) else { return };
        if let Err(e) = s.platform.bridge("play_video", json!({ "path": r.path })) {
            ui.global::<Film>().set_status(e.into());
        }
    }));

    film.on_share(with(|ui, s| {
        let Some(r) = last_film(s) else { return };
        let name = film_name(r.finished_at_ms);
        if let Err(e) = s
            .platform
            .bridge("share_video", json!({ "path": r.path, "name": name }))
        {
            ui.global::<Film>().set_status(e.into());
        }
    }));

    film.on_save(with(|ui, s| {
        let Some(r) = last_film(s) else { return };
        let film = ui.global::<Film>();
        let name = film_name(r.finished_at_ms);
        match s
            .platform
            .bridge("save_video", json!({ "path": r.path, "name": name }))
        {
            Ok(v) if v.get("state").and_then(Value::as_str) == Some("saved") => {
                let place = v.get("where").and_then(Value::as_str).unwrap_or("Movies");
                film.set_status(format!("Saved to {place}.").into());
            }
            Ok(_) => {
                s.saving.set(true);
                film.set_status("Choose where to save the film.".into());
            }
            Err(e) => film.set_status(format!("The film was not saved: {e}").into()),
        }
    }));

    film.on_copy(with(|ui, s| {
        let film = ui.global::<Film>();
        let mut text = last_film(s).map(|r| r.report()).unwrap_or_default();
        let status = job::status();
        if status.running {
            text.push_str(&format!(
                "\nRunning now: {} ({:.0}%, {:.0} s)",
                status.words,
                status.progress.max(0.0) * 100.0,
                status.elapsed_s
            ));
        }
        if let Ok(d) = s.platform.device() {
            text.push_str(&format!(
                "\nPhone: {} · {} · Android {}",
                d.phone_name(),
                d.chip_name(),
                d.android_release
            ));
        }
        match s.platform.copy(&text) {
            Ok(()) => film.set_status("Results copied.".into()),
            Err(e) => film.set_status(e.into()),
        }
    }));

    film.on_clear(with(|ui, s| {
        s.draft.borrow_mut().shots.clear();
        save(s);
        let _ = std::fs::remove_dir_all(s.paths.pictures());
        s.thumbs.borrow_mut().clear();
        show_draft(ui, s);
        ui.global::<Film>().set_status(
            "Add 3 to 6 pictures, choose how each one moves, then press Make film.".into(),
        );
    }));
}

/// The emulator test: makes the test film at once.
pub fn autorun(ui: &MainWindow) {
    let film = ui.global::<Film>();
    film.invoke_add_test();
    film.invoke_make();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn film_names_have_the_date() {
        assert_eq!(film_name(0), "StoryFilm 1970-01-01 00.00.mp4");
        // 2026-12-14 18:05 UTC.
        assert_eq!(
            film_name(1_797_271_500_000),
            "StoryFilm 2026-12-14 18.05.mp4"
        );
    }

    #[test]
    fn lengths_snap_to_the_nearest_choice() {
        assert_eq!(length_index(4_000), 2);
        assert_eq!(length_index(4_400), 2);
        assert_eq!(length_index(1_500), 0);
        assert_eq!(length_index(60_000), 7);
    }
}
