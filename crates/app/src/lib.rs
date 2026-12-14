//! StoryFilm app: the Slint screen and the wiring to the use cases.
//! On Android, `android_main` is the entry point (see the Kotlin shim in
//! `android/`).

mod busy;
pub mod crash;
pub mod film;
mod film_ui;
pub mod models;
mod models_ui;
pub mod platform;
mod speed_ui;
pub mod speedtest;
mod ui;

pub use ui::{run, setup};

slint::include_modules!();

#[cfg(target_os = "android")]
#[allow(unsafe_code)] // Android finds the entry point by its exact name.
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("storyfilm"),
    );
    // The app's private files folder (Context.getFilesDir() in Kotlin).
    let files_dir = app
        .internal_data_path()
        .unwrap_or_else(|| std::path::PathBuf::from("/data/local/tmp"));
    crash::install_panic_hook(files_dir.clone());
    log::info!("storyfilm {} starting", env!("CARGO_PKG_VERSION"));

    // Test hook: the emulator test creates this file to press Run.
    let autorun = files_dir.join("autorun");
    let autorun = autorun.exists() && std::fs::remove_file(&autorun).is_ok();

    if let Err(e) = slint::android::init(app) {
        log::error!("could not start Slint: {e}");
        crash::save(
            &files_dir,
            "StoryFilm could not start the screen (Slint)",
            &e.to_string(),
        );
        return;
    }
    if let Err(e) = run(files_dir.join("storyfilm"), autorun) {
        log::error!("app stopped with an error: {e}");
        crash::save(
            &files_dir,
            "StoryFilm stopped with an error",
            &e.to_string(),
        );
    }
}
