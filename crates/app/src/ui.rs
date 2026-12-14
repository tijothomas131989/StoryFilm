//! Builds the screen and connects its pages: "Make a film"
//! ([`crate::film_ui`]), Models ([`crate::models_ui`]) and the speed test
//! ([`crate::speed_ui`]).

use std::path::PathBuf;

use slint::ComponentHandle;

use crate::MainWindow;

/// Opens the screen and runs until the app closes. With `autorun`, makes
/// the test film at once (used by the emulator test).
pub fn run(root: PathBuf, autorun: bool) -> Result<(), slint::PlatformError> {
    let ui = setup(root)?;
    if autorun {
        log::info!("autorun: making the test film");
        crate::film_ui::autorun(&ui);
    }
    ui.run()
}

/// Builds the screen, shows the saved state and connects the buttons.
pub fn setup(root: PathBuf) -> Result<MainWindow, slint::PlatformError> {
    let ui = MainWindow::new()?;
    crate::speed_ui::connect(&ui, &root);
    crate::film_ui::connect(&ui, &root, crate::platform::current());
    crate::models_ui::connect(&ui, &root, crate::platform::current());
    Ok(ui)
}
