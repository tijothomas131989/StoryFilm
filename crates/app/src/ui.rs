//! Builds the screen and connects its pages: "Make a film"
//! ([`crate::film_ui`]), Models ([`crate::models_ui`]) and the speed test
//! ([`crate::speed_ui`]).

use std::path::PathBuf;

use slint::ComponentHandle;

use crate::MainWindow;

/// What the emulator test asks the app to do at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autorun {
    /// Make the test film.
    Film,
    /// Test the model manager (see `models::selftest`).
    Models,
}

/// Opens the screen and runs until the app closes. With `autorun`, starts
/// a test at once (used by the emulator test).
pub fn run(root: PathBuf, autorun: Option<Autorun>) -> Result<(), slint::PlatformError> {
    let ui = setup(root.clone())?;
    match autorun {
        Some(Autorun::Film) => {
            log::info!("autorun: making the test film");
            crate::film_ui::autorun(&ui);
        }
        Some(Autorun::Models) => {
            log::info!("autorun: testing the model manager");
            ui.set_page(2);
            if let Err(e) = crate::models::start(
                "Testing the model manager",
                &root,
                crate::platform::current(),
                crate::models::selftest::run,
            ) {
                log::error!("model test: could not start: {e}");
            }
        }
        None => {}
    }
    ui.run()
}

/// Builds the screen, shows the saved state and connects the buttons.
pub fn setup(root: PathBuf) -> Result<MainWindow, slint::PlatformError> {
    let ui = MainWindow::new()?;
    crate::speed_ui::connect(&ui, &root);
    crate::film_ui::connect(&ui, &root, crate::platform::current());
    crate::models_ui::connect(&ui, &root, crate::platform::current());
    crate::motion_ui::connect(&ui, &root, crate::platform::current());
    Ok(ui)
}
