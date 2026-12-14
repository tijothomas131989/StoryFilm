//! Draws the screen without a phone, using Slint's software renderer, and
//! checks it is not blank. With STORYFILM_TEST_OUTPUT set, saves the
//! pictures so they can be looked at from CI.
//!
//! Fonts come from the build machine, so Malayalam and Hindi may show as
//! boxes here; the phone uses its own fonts.

use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use storyfilm::demo;
use storyfilm_adapter_fake::png;
use storyfilm_application::StopSignal;
use storyfilm_application::media::Image;
use storyfilm_domain::{Language, VideoSettings};

const W: u32 = 420;
const H: u32 = 900;

struct TestPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

fn capture(window: &MinimalSoftwareWindow) -> Image {
    slint::platform::update_timers_and_animations();
    let mut buffer = vec![Rgb8Pixel::new(0, 0, 0); (W * H) as usize];
    window.request_redraw();
    let drawn = window.draw_if_needed(|renderer| {
        renderer.render(&mut buffer, W as usize);
    });
    assert!(drawn, "window did not draw");
    let rgb = buffer.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    Image {
        width: W,
        height: H,
        rgb,
    }
}

fn distinct_colours(img: &Image) -> usize {
    let mut seen: Vec<[u8; 3]> = img
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .step_by(97)
        .copied()
        .collect();
    seen.sort_unstable();
    seen.dedup();
    seen.len()
}

fn save(name: &str, img: &Image) {
    if let Some(dir) = std::env::var_os("STORYFILM_TEST_OUTPUT") {
        let dir = std::path::PathBuf::from(dir).join("screens");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), png::encode(img)).unwrap();
    }
}

#[test]
fn screen_draws_before_and_after_a_run() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new(W, H));
    slint::platform::set_platform(Box::new(TestPlatform {
        window: window.clone(),
    }))
    .unwrap();

    let root = std::env::temp_dir().join(format!("storyfilm-screen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    // Fresh app: every step waiting.
    let ui = storyfilm::setup(root.clone()).unwrap();
    ui.show().unwrap();
    let before = capture(&window);
    assert!(distinct_colours(&before) > 4, "screen looks blank");
    save("1-fresh.png", &before);
    ui.hide().unwrap();
    drop(ui);

    // Make the English film, then open the app again: it shows the saved
    // run and the storyboard.
    let video = VideoSettings {
        width: 320,
        height: 180,
        fps: 10,
    };
    demo::run_sample(
        &root,
        Language::English,
        video,
        &StopSignal::new(),
        &mut |_| {},
    )
    .unwrap();
    let ui = storyfilm::setup(root.clone()).unwrap();
    ui.invoke_language_changed(2);
    ui.set_language_index(2);
    ui.show().unwrap();
    assert!(
        ui.get_has_storyboard(),
        "storyboard shown after a finished run"
    );
    let after = capture(&window);
    assert_ne!(before.rgb, after.rgb);
    save("2-after-run.png", &after);

    std::fs::remove_dir_all(root).unwrap();
}
