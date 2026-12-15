//! Draws the screen without a phone, using Slint's software renderer, and
//! checks it is not blank. With STORYFILM_TEST_OUTPUT set, saves the
//! pictures so they can be looked at from CI.
//!
//! Fonts come from the build machine, so Malayalam and Hindi may show as
//! boxes here; the phone uses its own fonts.

use std::rc::Rc;

use slint::Model;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use storyfilm::Film;
use storyfilm::film::{job, paint};
use storyfilm::speedtest::{
    self,
    results::{DirectorResult, PictureResult, PictureShot, Results, Running},
};
use storyfilm_adapter_fake::png;
use storyfilm_application::media::Image;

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
    capture_at(window, W, H)
}

/// Draws the window at `w`×`h` (it must already have that size).
fn capture_at(window: &MinimalSoftwareWindow, w: u32, h: u32) -> Image {
    slint::platform::update_timers_and_animations();
    let mut buffer = vec![Rgb8Pixel::new(0, 0, 0); (w * h) as usize];
    window.request_redraw();
    let drawn = window.draw_if_needed(|renderer| {
        renderer.render(&mut buffer, w as usize);
    });
    assert!(drawn, "window did not draw");
    let rgb = buffer.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    Image {
        width: w,
        height: h,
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
fn screens_draw_and_a_film_is_made() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new(W, H));
    slint::platform::set_platform(Box::new(TestPlatform {
        window: window.clone(),
    }))
    .unwrap();

    let root = std::env::temp_dir().join(format!("storyfilm-screen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    // Fresh app: the film page with no pictures, then the speed test.
    let ui = storyfilm::setup(root.clone()).unwrap();
    ui.show().unwrap();
    let empty = capture(&window);
    assert!(distinct_colours(&empty) > 4, "film page looks blank");
    save("0-film-empty.png", &empty);
    ui.set_page(1);
    let speed = capture(&window);
    assert!(distinct_colours(&speed) > 4, "speed test page looks blank");
    assert_ne!(speed.rgb, empty.rgb, "tabs switch pages");
    assert_eq!(
        ui.get_models().row_count(),
        7,
        "every director and picture model is listed"
    );
    save("1-speed-test.png", &speed);

    // The motion test card lists every file with its size and licence
    // before anything starts.
    let motion = ui.global::<storyfilm::Motion>();
    motion.invoke_changed();
    let files = motion.get_files_text().to_string();
    for want in [
        "animatediff_v2.safetensors",
        "motionlora_zoom_in.ckpt",
        "Apache-2.0",
        "To download",
    ] {
        assert!(files.contains(want), "{want} in {files}");
    }
    motion.set_camera(1);
    motion.invoke_changed();
    assert!(
        !motion.get_files_text().contains("zoom_in"),
        "no camera move, no camera file"
    );
    assert!(!motion.get_running());

    // The Models page: the folder card and every model with its buttons.
    ui.set_page(2);
    let models_page = capture(&window);
    let m = ui.global::<storyfilm::Models>();
    assert_eq!(
        m.get_items().row_count(),
        10,
        "every model is listed, motion files too"
    );
    assert!(!m.get_folder_picked());
    assert!(m.get_folder_text().contains("Pick a folder"));
    assert_ne!(models_page.rgb, speed.rgb, "the Models tab shows its page");
    save("1b-models.png", &models_page);

    // The test pictures on the film page, each with its own choices.
    ui.set_page(0);
    let film = ui.global::<Film>();
    film.invoke_add_test();
    assert_eq!(film.get_shots().row_count(), 3);
    assert_eq!(
        film.get_shots().row_data(0).unwrap().camera,
        1,
        "slow push in"
    );
    let pictures = capture(&window);
    assert_ne!(pictures.rgb, empty.rgb);
    save("2-film-pictures.png", &pictures);

    // Make the film (on the build machine the encoder is a stand-in),
    // then open the app again: the film card shows with its facts.
    film.invoke_make();
    loop {
        let s = job::status();
        if !s.running {
            assert!(s.error.is_none(), "{:?}", s.error);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    ui.hide().unwrap();
    drop(ui);
    let ui = storyfilm::setup(root.clone()).unwrap();
    ui.show().unwrap();
    let film = ui.global::<Film>();
    assert!(film.get_has_film(), "the finished film is shown");
    assert!(film.get_results_text().contains("Render time"));
    assert_eq!(film.get_shots().row_count(), 3, "the pictures are kept");
    let ready = capture(&window);
    save("3-film-ready.png", &ready);
    ui.hide().unwrap();
    drop(ui);

    // A picture painted from a description: shown with its facts, ready
    // to add to the film.
    let painted_path = root.join("film/pictures/painted-1.img");
    let painted = Image {
        width: 568,
        height: 320,
        rgb: (0..568 * 320)
            .flat_map(|i| {
                let (x, y) = (i % 568, i / 568);
                [(60 + y / 3) as u8, (90 + x / 8) as u8, 140]
            })
            .collect(),
    };
    std::fs::write(&painted_path, painted.to_bytes()).unwrap();
    let facts = paint::Painted {
        description: "a calm river in Kerala at dawn with a wooden boat".into(),
        picture: painted_path.clone(),
        width: 568,
        height: 320,
        quality: paint::Quality::Draft,
        model: "Realistic Vision 6 + LCM".into(),
        steps: 6,
        load_s: 31.0,
        paint_s: 128.0,
        peak_memory_mb: 3100,
        ..paint::Painted::default()
    };
    std::fs::write(
        root.join("film/painted.json"),
        serde_json::to_vec(&facts).unwrap(),
    )
    .unwrap();
    let ui = storyfilm::setup(root.clone()).unwrap();
    ui.show().unwrap();
    let film = ui.global::<Film>();
    assert!(film.get_has_painted());
    assert!(!film.get_painted_added());
    // Draft is the default.
    assert_eq!(film.get_paint_quality(), 0);
    assert!(
        film.get_painted_facts().contains("Draft painted in 2 min"),
        "{}",
        film.get_painted_facts()
    );
    assert_eq!(film.get_description(), facts.description.as_str());
    save("6-film-painted.png", &capture(&window));
    film.invoke_add_painted();
    assert_eq!(film.get_shots().row_count(), 4);
    assert!(film.get_painted_added());
    // Painting checks the description before anything else.
    film.invoke_paint("അമ്മു".into());
    assert!(
        film.get_paint_note().contains("English"),
        "{}",
        film.get_paint_note()
    );
    ui.hide().unwrap();
    drop(ui);

    // Saved speed test results: a director, its shot script, a picture.
    let paths = speedtest::Paths::new(&root);
    std::fs::create_dir_all(paths.dir.join("pictures")).unwrap();
    let (bible, script) = speedtest::fallback_script();
    let mut r = Results {
        app_version: "test".into(),
        threads: 4,
        ..Results::default()
    };
    r.directors.push(DirectorResult {
        id: "gemma4_e2b".into(),
        name: "Gemma 4 E2B (director)".into(),
        ok: true,
        shots: 3,
        total_ms: 150_000,
        script_text: speedtest::readable_script(&bible, &script),
        ..DirectorResult::default()
    });
    let picture = Image {
        width: 96,
        height: 56,
        rgb: (0..96 * 56)
            .flat_map(|i| [(i % 96 * 2) as u8, 120, (i / 96 * 4) as u8])
            .collect(),
    };
    std::fs::write(paths.picture("test_1.img"), picture.to_bytes()).unwrap();
    r.pictures.push(PictureResult {
        id: "test".into(),
        name: "Test pictures (pictures)".into(),
        width: 96,
        height: 56,
        shots: vec![PictureShot {
            shot: 1,
            prompt: "wide shot, evening, clear sky. a village road".into(),
            total_ms: 60_000,
            steps: 4,
            file: "test_1.img".into(),
            ..PictureShot::default()
        }],
        ..PictureResult::default()
    });
    r.save(&paths.results()).unwrap();
    let ui = storyfilm::setup(root.clone()).unwrap();
    ui.set_page(1);
    ui.show().unwrap();
    assert_eq!(ui.get_directors().row_count(), 1);
    assert_eq!(ui.get_pictures().row_count(), 1);
    assert!(
        ui.get_results_text()
            .contains("Gemma 4 E2B (director): OK, 3 shots")
    );
    // Results are further down the page: draw it tall to see them.
    const TALL: u32 = 2400;
    window.set_size(PhysicalSize::new(W, TALL));
    let results = capture_at(&window, W, TALL);
    assert!(distinct_colours(&results) > 4);
    save("4-speed-results.png", &results);

    // While a model runs: the live panel at the top of the results.
    let run = Running {
        id: "flux2_klein_4b".into(),
        name: "FLUX.2 klein 4B (pictures)".into(),
        started_ms: 1_000_000,
        step: "picture 2 of 3: painting".into(),
        step_started_ms: 1_300_000,
        done: 3,
        total: 4,
        unit: "steps".into(),
        speed: 1.0 / 14.2,
        last_progress_ms: 1_340_000,
    };
    ui.set_speed_running(true);
    ui.set_speed_status("Painting with FLUX.2 klein 4B".into());
    ui.set_speed_progress(0.5);
    ui.set_speed_live(run.lines(1_343_000).join("\n").into());
    let running = capture_at(&window, W, TALL);
    assert_ne!(running.rgb, results.rgb, "the live panel shows");
    save("5-speed-running.png", &running);

    ui.hide().unwrap();
    drop(ui);

    // Other screens: a small phone (the whole page, very tall), a phone
    // turned sideways, and a tablet. Everything must fit the width.
    for (name, w, h) in [
        ("7-small-phone-whole-page.png", 340, 2600),
        ("8-landscape.png", 900, 420),
        ("9-tablet.png", 800, 1280),
    ] {
        window.set_size(PhysicalSize::new(w, h));
        let ui = storyfilm::setup(root.clone()).unwrap();
        ui.show().unwrap();
        let img = capture_at(&window, w, h);
        assert!(distinct_colours(&img) > 4, "{name} looks blank");
        save(name, &img);
        ui.hide().unwrap();
        drop(ui);
    }
    window.set_size(PhysicalSize::new(W, H));

    std::fs::remove_dir_all(root).unwrap();
}
