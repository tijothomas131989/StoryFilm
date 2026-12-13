//! StoryFilm app: the Slint screen and the wiring to the use cases.
//! On Android, `android_main` is the entry point (see the Kotlin shim in
//! `android/`).

pub mod board;
pub mod demo;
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
    std::panic::set_hook(Box::new(|info| log::error!("panic: {info}")));
    let data_dir = app
        .internal_data_path()
        .unwrap_or_else(|| std::path::PathBuf::from("/data/local/tmp"))
        .join("storyfilm");
    if let Err(e) = slint::android::init(app) {
        log::error!("could not start Slint: {e}");
        return;
    }
    if let Err(e) = run(data_dir) {
        log::error!("app stopped with an error: {e}");
    }
}
