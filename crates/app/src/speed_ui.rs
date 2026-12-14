//! Connects the speed test page to [`crate::speedtest`]. The test runs on
//! a worker thread; updates come back to the screen thread.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{
    ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};
use storyfilm_adapter_engines::{image as image_engine, llm as llm_engine};
use storyfilm_application::StopSignal;
use storyfilm_domain::models;

use crate::platform::{DeviceReport, Platform};
use crate::speedtest::plan::{Plan, gb};
use crate::speedtest::results::{Results, Running, duration, now_ms};
use crate::speedtest::{self, Outcome, Paths, Sink, Update};
use crate::{DirectorItem, MainWindow, ModelRow, PictureItem};

struct State {
    paths: Paths,
    root: std::path::PathBuf,
    platform: Arc<dyn Platform>,
    selected: RefCell<Vec<&'static str>>,
    device: RefCell<DeviceReport>,
    stop: StopSignal,
    /// Refreshes the live panel's times every second.
    _clock: Timer,
}

thread_local! {
    /// The running model's live record, as last heard from the worker.
    /// Screen thread only.
    static LIVE: RefCell<Option<Running>> = const { RefCell::new(None) };
}

fn live_text() -> String {
    LIVE.with_borrow(|l| {
        l.as_ref()
            .map(|r| r.lines(now_ms()).join("\n"))
            .unwrap_or_default()
    })
}

/// The Copy text: the saved results plus, while a model runs, where it is.
fn copy_text(paths: &Paths) -> String {
    let mut r = Results::load(&paths.results()).unwrap_or_default();
    r.current = LIVE.with_borrow(Clone::clone);
    r.report()
}

fn device_text(d: &DeviceReport, platform: &dyn Platform) -> String {
    let cpu = speedtest::measure::CpuInfo::read();
    format!(
        "{}\nChip: {}\nAndroid {} (API {})\nRAM: {} ({} free now)\nStorage: {} free of {}\nCPU: {}, AI will use {} threads\nHeat: {}",
        d.phone_name(),
        d.chip_name(),
        d.android_release,
        d.android_sdk,
        known(d.ram_total_bytes),
        known(d.ram_available_bytes),
        known(d.storage_free_bytes),
        known(d.storage_total_bytes),
        cpu.clusters(),
        cpu.engine_threads(),
        platform.heat().summary()
    )
}

fn known(bytes: u64) -> String {
    if bytes == 0 {
        "unknown".into()
    } else {
        gb(bytes)
    }
}

fn refresh_models(ui: &MainWindow, s: &State) {
    let selected = s.selected.borrow();
    let store = crate::models::store(&s.root, s.platform.clone());
    let scan = store.scan();
    let plan = Plan::new(
        &store,
        &scan,
        &selected,
        s.device.borrow().storage_free_bytes,
    );
    // Shown in test order: directors, then pictures, lightest first.
    let all: Vec<&str> = models::CANDIDATES.iter().map(|c| c.id).collect();
    let rows: Vec<ModelRow> = speedtest::test_order(&all, &Results::default())
        .into_iter()
        .map(|c| ModelRow {
            id: c.id.into(),
            name: c.name.into(),
            note: c.note.into(),
            size: Plan::candidate_line(c.id, &scan).into(),
            checked: selected.contains(&c.id),
        })
        .collect();
    ui.set_models(ModelRc::new(VecModel::from(rows)));
    ui.set_plan_text(plan.summary().into());
    ui.set_plan_ok(!selected.is_empty() && plan.fits());
}

fn to_image(img: &storyfilm_application::media::Image) -> Image {
    Image::from_rgb8(SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
        &img.rgb, img.width, img.height,
    ))
}

fn show_results(ui: &MainWindow, paths: &Paths, r: Option<&Results>) {
    let Some(r) = r else {
        ui.set_results_text("".into());
        ui.set_directors(ModelRc::default());
        ui.set_pictures(ModelRc::default());
        return;
    };
    // The running model is in the live panel, with times that move.
    let shown = Results {
        current: None,
        ..r.clone()
    };
    ui.set_results_text(shown.report().into());
    let directors: Vec<DirectorItem> = r
        .directors
        .iter()
        .map(|d| DirectorItem {
            title: d.name.clone().into(),
            summary: if d.ok {
                format!(
                    "{} shots in {}",
                    d.shots,
                    duration(d.total_ms as f64 / 1000.0)
                )
            } else {
                format!("Failed: {}", d.error.as_deref().unwrap_or("unknown"))
            }
            .into(),
            script: d.script_text.clone().into(),
        })
        .collect();
    ui.set_directors(ModelRc::new(VecModel::from(directors)));
    let mut pictures = Vec::new();
    for p in &r.pictures {
        for shot in &p.shots {
            let Some(img) = speedtest::load_picture(paths, &shot.file) else {
                continue;
            };
            pictures.push(PictureItem {
                title: format!(
                    "{} · shot {}",
                    p.name.trim_end_matches(" (pictures)"),
                    shot.shot
                )
                .into(),
                caption: format!(
                    "{} · {}",
                    duration(shot.total_ms as f64 / 1000.0),
                    shot.prompt
                )
                .into(),
                picture: to_image(&img),
            });
        }
    }
    ui.set_pictures(ModelRc::new(VecModel::from(pictures)));
}

/// Connects the speed test page. `root` is the app's data folder.
pub fn connect(ui: &MainWindow, root: &Path) {
    let platform = crate::platform::current();
    log::info!(
        "engines: {} / {}",
        llm_engine::version().unwrap_or_else(|e| format!("llm not loaded: {e}")),
        image_engine::version().unwrap_or_else(|e| format!("image not loaded: {e}"))
    );
    let device = match platform.device() {
        Ok(d) => {
            log::info!("phone: {} · {}", d.phone_name(), d.chip_name());
            ui.set_device_text(device_text(&d, platform.as_ref()).into());
            d
        }
        Err(e) => {
            log::error!("could not read the phone: {e}");
            ui.set_device_text(format!("Could not read the phone: {e}").into());
            DeviceReport::default()
        }
    };
    let s = Rc::new(State {
        paths: Paths::new(root),
        root: root.to_path_buf(),
        platform,
        selected: RefCell::new(
            models::CANDIDATES
                .iter()
                .filter(|c| c.default_on)
                .map(|c| c.id)
                .collect(),
        ),
        device: RefCell::new(device),
        stop: StopSignal::new(),
        _clock: Timer::default(),
    });
    s._clock
        .start(TimerMode::Repeated, Duration::from_secs(1), {
            let weak = ui.as_weak();
            move || {
                if let Some(ui) = weak.upgrade() {
                    let text = live_text();
                    if ui.get_speed_live() != text.as_str() {
                        ui.set_speed_live(text.into());
                    }
                }
            }
        });
    refresh_models(ui, &s);
    let mut saved = Results::load(&s.paths.results());
    if let Some(r) = saved.as_mut() {
        // The app ended during a model last time (for example Android
        // closed it for using too much memory): mark that model now.
        if let Some(msg) =
            speedtest::recover(r, s.platform.as_ref(), speedtest::take_live(&s.paths))
        {
            if let Err(e) = r.save(&s.paths.results()) {
                log::error!("could not save the results: {e}");
            }
            ui.set_speed_status(msg.into());
        } else if !r.finished {
            ui.set_speed_status("A test was stopped earlier. Press Run to carry on.".into());
        }
    }
    show_results(ui, &s.paths, saved.as_ref());

    ui.on_model_toggled({
        let (weak, s) = (ui.as_weak(), s.clone());
        move |id, on| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(c) = models::candidate(id.as_str()) else {
                return;
            };
            let mut selected = s.selected.borrow_mut();
            selected.retain(|id| *id != c.id);
            if on {
                selected.push(c.id);
            }
            drop(selected);
            refresh_models(&ui, &s);
        }
    });

    ui.on_speed_stop_clicked({
        let (weak, s) = (ui.as_weak(), s.clone());
        move || {
            s.stop.request();
            if let Some(ui) = weak.upgrade() {
                ui.set_speed_status("Stopping…".into());
            }
        }
    });

    ui.on_speed_copy_clicked({
        let (weak, s) = (ui.as_weak(), s.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let text = copy_text(&s.paths);
            let status = match s.platform.copy(&text) {
                Ok(()) => "Copied. Paste it into your message to Claude.".to_string(),
                Err(e) => format!("Could not copy: {e}"),
            };
            ui.set_speed_status(status.into());
        }
    });

    ui.on_speed_reset_clicked({
        let (weak, s) = (ui.as_weak(), s.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            match speedtest::start_over(&s.paths) {
                Ok(()) => {
                    show_results(&ui, &s.paths, None);
                    ui.set_speed_status("Cleared. Downloaded models are kept.".into());
                }
                Err(e) => ui.set_speed_status(format!("Could not clear: {e}").into()),
            }
        }
    });

    ui.on_speed_run_clicked({
        let (weak, s) = (ui.as_weak(), s.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            s.stop.reset();
            // Fresh free-space number for the plan.
            if let Ok(d) = s.platform.device() {
                *s.device.borrow_mut() = d;
            }
            refresh_models(&ui, &s);
            if !ui.get_plan_ok() {
                ui.set_speed_status(ui.get_plan_text());
                return;
            }
            let claim = match crate::busy::claim("the speed test is running") {
                Ok(c) => c,
                Err(e) => {
                    ui.set_speed_status(e.into());
                    return;
                }
            };
            ui.set_speed_running(true);
            ui.set_speed_progress(-1.0);
            ui.set_speed_detail("".into());
            ui.set_speed_status("Starting…".into());
            let selected = s.selected.borrow().clone();
            let (paths, platform, stop) = (s.paths.clone(), s.platform.clone(), s.stop.clone());
            let store = crate::models::store(&s.root, s.platform.clone());
            let worker_weak = weak.clone();
            let picture_paths = s.paths.clone();
            let sink: Sink = Arc::new(move |update| {
                let paths = picture_paths.clone();
                let _ = worker_weak.upgrade_in_event_loop(move |ui| match update {
                    Update::Status(t) => ui.set_speed_status(t.into()),
                    Update::Progress(f, d) => {
                        ui.set_speed_progress(f);
                        ui.set_speed_detail(d.into());
                    }
                    Update::Results(r) => show_results(&ui, &paths, Some(&r)),
                    Update::Live(run) => {
                        LIVE.set(run.map(|r| *r));
                        ui.set_speed_live(live_text().into());
                    }
                });
            });
            let weak = weak.clone();
            std::thread::spawn(move || {
                platform.keep_screen_on(true);
                let outcome =
                    speedtest::run(&paths, &store, platform.as_ref(), &selected, &stop, &sink);
                drop(claim);
                platform.keep_screen_on(false);
                log::info!("speed test ended: {outcome:?}");
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    LIVE.set(None);
                    ui.set_speed_live("".into());
                    ui.set_speed_running(false);
                    ui.set_speed_progress(-1.0);
                    match outcome {
                        Ok(Outcome::Finished) => ui.set_speed_detail("".into()),
                        Ok(Outcome::Stopped) => ui.set_speed_status(
                            "Stopped. Press Run to carry on where it stopped.".into(),
                        ),
                        Err(e) => ui.set_speed_status(e.into()),
                    }
                });
            });
        }
    });
}
