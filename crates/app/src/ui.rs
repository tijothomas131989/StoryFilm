//! Connects the screen to the fake workflow. The job runs on a worker
//! thread; every event is sent back to the screen thread.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use slint::{
    ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use storyfilm_adapter_fake::samples;
use storyfilm_adapter_fs::FileStore;
use storyfilm_application::{JobOutcome, ProjectStore, StopSignal};
use storyfilm_domain::{Language, VideoSettings};

use crate::board::Board;
use crate::{MainWindow, StepRow, demo};

/// Version 1 renders at 720p.
const VIDEO: VideoSettings = VideoSettings::HD_720;

struct App {
    root: PathBuf,
    stop: StopSignal,
    language: Cell<Language>,
}

fn rows(board: &Board) -> ModelRc<StepRow> {
    let rows: Vec<StepRow> = board
        .rows
        .iter()
        .map(|r| StepRow {
            label: r.step.label().into(),
            state: r.state as i32,
            detail: SharedString::from(r.detail.as_str()),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn to_slint_image(img: &storyfilm_application::media::Image) -> Image {
    let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&img.rgb, img.width, img.height);
    Image::from_rgb8(buffer)
}

/// Shows the saved state of the chosen language's sample project.
fn refresh(ui: &MainWindow, app: &App) {
    let language = app.language.get();
    ui.set_sample_text(
        format!(
            "{}\n\n{}",
            samples::title(language),
            samples::chapter(language)
        )
        .into(),
    );
    let progress = FileStore::open(&app.root)
        .ok()
        .and_then(|s| s.load_project(&demo::project_id(language)).ok().flatten())
        .map(|p| p.progress);
    let board = progress
        .as_ref()
        .map(Board::from_progress)
        .unwrap_or_default();
    ui.set_steps(rows(&board));
    let started = progress
        .as_ref()
        .is_some_and(|p| p.done_steps().next().is_some());
    ui.set_status(
        if started {
            "A run was saved. Press Run to carry on, or Start over."
        } else {
            "Press Run to make the test film."
        }
        .into(),
    );
    match demo::storyboard(&app.root, language) {
        Some(img) => {
            ui.set_storyboard(to_slint_image(&img));
            ui.set_has_storyboard(true);
        }
        None => ui.set_has_storyboard(false),
    }
}

/// Opens the screen and runs until the app closes. With `autorun`, presses
/// Run at once (used by the emulator test).
pub fn run(root: PathBuf, autorun: bool) -> Result<(), slint::PlatformError> {
    let ui = setup(root)?;
    if autorun {
        log::info!("autorun: pressing Run");
        ui.invoke_run_clicked();
    }
    ui.run()
}

/// Builds the screen, shows the saved state and connects the buttons.
pub fn setup(root: PathBuf) -> Result<MainWindow, slint::PlatformError> {
    let ui = MainWindow::new()?;
    crate::speed_ui::connect(&ui, &root);
    let app = Rc::new(App {
        root,
        stop: StopSignal::new(),
        language: Cell::new(Language::Malayalam),
    });
    refresh(&ui, &app);

    ui.on_language_changed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |index| {
            let Some(ui) = weak.upgrade() else { return };
            let language = Language::ALL[(index.max(0) as usize).min(2)];
            app.language.set(language);
            refresh(&ui, &app);
        }
    });

    ui.on_stop_clicked({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            app.stop.request();
            if let Some(ui) = weak.upgrade() {
                ui.set_status("Stopping at the next safe point…".into());
            }
        }
    });

    ui.on_reset_clicked({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if let Err(e) = demo::reset(&app.root, app.language.get()) {
                ui.set_status(format!("Could not delete the saved run: {e}").into());
                return;
            }
            refresh(&ui, &app);
        }
    });

    ui.on_run_clicked({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            app.stop.reset();
            ui.set_running(true);
            ui.set_has_storyboard(false);
            ui.set_status("Running…".into());
            let language = app.language.get();
            let root = app.root.clone();
            let stop = app.stop.clone();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let started = Instant::now();
                let mut board = Board::new();
                let result = demo::run_sample(&root, language, VIDEO, &stop, &mut |event| {
                    log::info!("job: {event:?}");
                    board.apply(&event);
                    let snapshot = board.clone();
                    let _ = weak.upgrade_in_event_loop(move |ui| ui.set_steps(rows(&snapshot)));
                });
                let secs = started.elapsed().as_secs_f32();
                log::info!("job ended after {secs:.1} s: {result:?}");
                let status = match &result {
                    Ok(JobOutcome::Finished(film)) => format!(
                        "Done in {secs:.1} s. Test film: {} shots, {:.1} s, {} frames at {}×{}.",
                        film.shots,
                        f64::from(film.duration_ms) / 1000.0,
                        film.frames,
                        VIDEO.width,
                        VIDEO.height
                    ),
                    Ok(JobOutcome::Stopped { at }) => {
                        format!("Stopped at “{}”. Press Run to carry on.", at.label())
                    }
                    Err(e) => format!("Failed: {e}"),
                };
                let sheet = demo::storyboard(&root, language);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_running(false);
                    ui.set_status(status.into());
                    if let Some(img) = sheet {
                        ui.set_storyboard(to_slint_image(&img));
                        ui.set_has_storyboard(true);
                    }
                });
            });
        }
    });

    Ok(ui)
}
