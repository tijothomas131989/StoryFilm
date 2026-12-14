//! The film renderer, frame by frame, on a drawn test scene.
//!
//! Set STORYFILM_TEST_OUTPUT to a folder to also save sample frames (PNG)
//! for every time of day and weather, to look at by eye.

use storyfilm_adapter_fake::{block_caption, png};
use storyfilm_adapter_film::{FADE_MS, FilmRenderer, caption_alpha};
use storyfilm_application::media::{Caption, DepthMap, Frame, Image};
use storyfilm_application::{PortError, PreviousShot, RenderRequest, Renderer};
use storyfilm_domain::{
    CameraMove, Framing, Language, Line, Shot, ShotCamera, TimeOfDay, VideoSettings, Weather,
};

const VIDEO: VideoSettings = VideoSettings {
    width: 160,
    height: 90,
    fps: 30,
};

/// A simple landscape: sky, sun, hills, a house. Any size.
fn scene(w: u32, h: u32) -> Image {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let hill = 0.55 + 0.08 * (u * 7.0).sin() + 0.04 * (u * 17.0).cos();
            let px = if (0.38..0.56).contains(&u) && (0.5..0.72).contains(&v) {
                if (0.44..0.5).contains(&u) && v > 0.6 {
                    [70, 45, 30]
                } else {
                    [200, 180, 150]
                }
            } else if v < hill {
                let d = ((u - 0.75).powi(2) + (v - 0.2).powi(2)).sqrt();
                if d < 0.06 {
                    [250, 240, 200]
                } else {
                    [(110.0 + 80.0 * v) as u8, (160.0 + 50.0 * v) as u8, 235]
                }
            } else {
                let g = 120.0 + 60.0 * ((u * 40.0).sin() * (v * 30.0).cos());
                [(50.0 + 20.0 * v) as u8, g as u8, 50]
            };
            rgb.extend_from_slice(&px);
        }
    }
    Image {
        width: w,
        height: h,
        rgb,
    }
}

fn shot(n: u32, movement: CameraMove, time: TimeOfDay, weather: Weather) -> Shot {
    Shot {
        shot: n,
        scene: 1,
        set: "picture".into(),
        time,
        weather,
        cast: Vec::new(),
        camera: ShotCamera {
            movement,
            framing: Framing::Wide,
            focus: None,
        },
        duration_ms: Some(2_000),
        line: Some(Line {
            speaker: "narrator".into(),
            lang: Language::English,
            text: "x".into(),
        }),
    }
}

const FLAT: DepthMap = DepthMap {
    width: 1,
    height: 1,
    depth: Vec::new(),
};

fn flat() -> DepthMap {
    DepthMap {
        depth: vec![128],
        ..FLAT
    }
}

struct Req<'a> {
    shot: &'a Shot,
    image: &'a Image,
    ms: u32,
    caption: Option<&'a Caption>,
    previous: Option<PreviousShot<'a>>,
}

fn render(r: &mut FilmRenderer, q: Req<'_>) -> Vec<Frame> {
    let depth = flat();
    let req = RenderRequest {
        shot: q.shot,
        image: q.image,
        depth: &depth,
        duration_ms: q.ms,
        video: VIDEO,
        seed: 42,
        caption: q.caption,
        previous: q.previous,
    };
    let mut frames = Vec::new();
    let n = r
        .render_shot(&req, &mut |f| {
            frames.push(f.clone());
            Ok(())
        })
        .unwrap();
    assert_eq!(n as usize, frames.len());
    frames
}

fn simple(shot: &Shot, image: &Image) -> Vec<Frame> {
    simple_with(FilmRenderer::with_threads(2), shot, image)
}

/// Without film grain, so frames can be compared exactly.
fn plain(shot: &Shot, image: &Image) -> Vec<Frame> {
    simple_with(FilmRenderer::with_threads(2).without_grain(), shot, image)
}

fn simple_with(mut r: FilmRenderer, shot: &Shot, image: &Image) -> Vec<Frame> {
    render(
        &mut r,
        Req {
            shot,
            image,
            ms: 2_000,
            caption: None,
            previous: None,
        },
    )
}

fn mean(f: &Frame) -> [f64; 3] {
    let mut sum = [0u64; 3];
    for p in f.rgb.as_chunks::<3>().0 {
        for c in 0..3 {
            sum[c] += u64::from(p[c]);
        }
    }
    let n = (f.rgb.len() / 3) as f64;
    sum.map(|s| s as f64 / n)
}

fn luma(f: &Frame) -> f64 {
    let [r, g, b] = mean(f);
    0.3 * r + 0.59 * g + 0.11 * b
}

fn diff(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| f64::from(x.abs_diff(y)))
        .sum::<f64>()
        / a.len() as f64
}

#[test]
fn frame_count_follows_the_shot_length_and_indexes_count_up() {
    let image = scene(320, 180);
    let s = shot(1, CameraMove::SlowPush, TimeOfDay::Noon, Weather::Clear);
    let frames = render(
        &mut FilmRenderer::with_threads(3),
        Req {
            shot: &s,
            image: &image,
            ms: 4_500,
            caption: None,
            previous: None,
        },
    );
    assert_eq!(frames.len(), 135);
    assert!(frames.iter().enumerate().all(|(i, f)| f.index == i as u32));
    assert!(frames.iter().all(|f| f.width == 160 && f.height == 90));
}

#[test]
fn same_request_same_frames_whatever_the_thread_count() {
    let image = scene(300, 200);
    let s = shot(2, CameraMove::Drift, TimeOfDay::Evening, Weather::Storm);
    let one = simple(&s, &image);
    let four = render(
        &mut FilmRenderer::with_threads(4),
        Req {
            shot: &s,
            image: &image,
            ms: 2_000,
            caption: None,
            previous: None,
        },
    );
    assert!(one == four, "frames differ between 1 and 4 threads");
    assert!(one == simple(&s, &image));
}

#[test]
fn the_camera_really_moves() {
    let image = scene(320, 180);
    for &m in &[
        CameraMove::SlowPush,
        CameraMove::SlowPull,
        CameraMove::PanLeft,
        CameraMove::PanRight,
        CameraMove::TiltUp,
        CameraMove::TiltDown,
        CameraMove::Drift,
    ] {
        let f = simple(&shot(1, m, TimeOfDay::Noon, Weather::Clear), &image);
        let (a, b) = (&f[20].rgb, &f[59].rgb);
        assert!(diff(a, b) > 1.0, "{m:?} hardly moved: {}", diff(a, b));
        // Smooth: neighbouring frames are close.
        assert!(diff(&f[30].rgb, &f[31].rgb) < 6.0, "{m:?} jumps");
    }
    let still_shot = shot(1, CameraMove::Still, TimeOfDay::Noon, Weather::Clear);
    let still = plain(&still_shot, &image);
    assert!(diff(&still[20].rgb, &still[59].rgb) < 0.01);
    // Film grain: a still shot is alive, but only just.
    let grainy = simple(&still_shot, &image);
    let d = diff(&grainy[20].rgb, &grainy[59].rgb);
    assert!((0.3..4.0).contains(&d), "grain {d}");
    assert!(diff(&grainy[30].rgb, &still[30].rgb) < 3.0);
}

#[test]
fn first_shot_fades_in_from_black() {
    let image = scene(320, 180);
    let f = simple(
        &shot(1, CameraMove::Still, TimeOfDay::Noon, Weather::Clear),
        &image,
    );
    assert!(luma(&f[0]) < 1.0, "{}", luma(&f[0]));
    assert!(luma(&f[5]) > luma(&f[1]));
    assert!(luma(&f[30]) > 60.0);
}

#[test]
fn next_shot_cross_fades_from_the_last_frame_of_the_one_before() {
    let a_img = scene(320, 180);
    let b_img = Image {
        rgb: a_img.rgb.iter().map(|&v| 255 - v).collect(),
        ..a_img.clone()
    };
    let a = shot(1, CameraMove::SlowPush, TimeOfDay::Evening, Weather::Clear);
    let b = shot(2, CameraMove::PanLeft, TimeOfDay::Noon, Weather::Clear);
    let mut r = FilmRenderer::with_threads(2).without_grain();
    let first = render(
        &mut r,
        Req {
            shot: &a,
            image: &a_img,
            ms: 2_000,
            caption: None,
            previous: None,
        },
    );
    let second = render(
        &mut r,
        Req {
            shot: &b,
            image: &b_img,
            ms: 2_000,
            caption: None,
            previous: Some(PreviousShot {
                shot: &a,
                image: &a_img,
                duration_ms: 2_000,
                seed: 42,
            }),
        },
    );
    // No jump at the cut: the new shot starts exactly where the old ended.
    assert_eq!(second[0].rgb, first.last().unwrap().rgb);
    // Halfway through the fade it is a mix of both...
    let fade_frames = (FADE_MS * VIDEO.fps / 1000) as usize;
    let mid = &second[fade_frames / 2].rgb;
    assert!(diff(mid, &first.last().unwrap().rgb) > 5.0);
    // ...and after it, only the new shot.
    let alone = plain(&b, &b_img);
    assert_eq!(second[fade_frames + 1].rgb, alone[fade_frames + 1].rgb);
}

#[test]
fn time_of_day_sets_the_light() {
    let image = scene(320, 180);
    let at = |t| simple(&shot(1, CameraMove::Still, t, Weather::Clear), &image)[40].clone();
    let (noon, evening, night) = (
        at(TimeOfDay::Noon),
        at(TimeOfDay::Evening),
        at(TimeOfDay::Night),
    );
    assert!(luma(&night) < luma(&noon) * 0.75, "night is not darker");
    let warmth = |f: &Frame| mean(f)[0] - mean(f)[2];
    assert!(
        warmth(&evening) > warmth(&noon) + 15.0,
        "evening is not warmer"
    );
    assert!(warmth(&night) < warmth(&noon), "night is not cooler");
}

#[test]
fn weather_shows() {
    let image = scene(320, 180);
    let at =
        |w, i: usize| simple(&shot(1, CameraMove::Still, TimeOfDay::Noon, w), &image)[i].clone();
    let clear = at(Weather::Clear, 40);
    // Rain: streaks change from frame to frame even with a still camera.
    let (r1, r2) = (at(Weather::Rain, 40), at(Weather::Rain, 41));
    let changed = r1.rgb.iter().zip(&r2.rgb).filter(|(a, b)| a != b).count();
    assert!(changed > 100, "{changed}");
    assert!(
        diff(&clear.rgb, &r1.rgb) > 3.0,
        "{}",
        diff(&clear.rgb, &r1.rgb)
    );
    // Fog flattens the picture: less spread between pixels.
    let spread = |f: &Frame| {
        let m = luma(f);
        f.rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                let l = 0.3 * f64::from(p[0]) + 0.59 * f64::from(p[1]) + 0.11 * f64::from(p[2]);
                (l - m).abs()
            })
            .sum::<f64>()
            / (f.rgb.len() / 3) as f64
    };
    assert!(spread(&at(Weather::Fog, 40)) < spread(&clear) * 0.7);
    // Storm: lightning makes some frames much brighter than others.
    let storm = simple(
        &shot(1, CameraMove::Still, TimeOfDay::Noon, Weather::Storm),
        &image,
    );
    let l: Vec<f64> = storm[15..].iter().map(luma).collect();
    let (lo, hi) = l
        .iter()
        .fold((f64::MAX, 0.0f64), |(a, b), &v| (a.min(v), b.max(v)));
    assert!(hi > lo + 25.0, "no lightning: {lo} to {hi}");
    // Wind: specks move.
    let w1 = at(Weather::Wind, 40);
    assert!(diff(&w1.rgb, &at(Weather::Wind, 45).rgb) > 0.05);
}

#[test]
fn caption_fades_in_and_out_over_the_picture() {
    let image = scene(320, 180);
    let s = shot(1, CameraMove::Still, TimeOfDay::Noon, Weather::Clear);
    let cap = block_caption("Hello there", 120, 10);
    let with = render(
        &mut FilmRenderer::with_threads(2),
        Req {
            shot: &s,
            image: &image,
            ms: 2_000,
            caption: Some(&cap),
            previous: None,
        },
    );
    let without = simple(&s, &image);
    assert!(
        diff(&with[0].rgb, &without[0].rgb) < 0.01,
        "caption at frame 0"
    );
    assert!(
        diff(&with[30].rgb, &without[30].rgb) > 2.0,
        "no caption mid-shot"
    );
    assert!(
        diff(&with[59].rgb, &without[59].rgb) < 0.01,
        "caption at the end"
    );
    // It is at the bottom: the top half is untouched.
    let half = with[30].rgb.len() / 2;
    assert_eq!(with[30].rgb[..half], without[30].rgb[..half]);
    assert_eq!(caption_alpha(1.0, 2.0), 1.0);
    assert_eq!(caption_alpha(2.0, 2.0), 0.0);
}

#[test]
fn odd_pictures_and_tiny_shots_work() {
    for (w, h) in [(1, 1), (7, 300), (1000, 3), (768, 448)] {
        let image = scene(w, h);
        let s = shot(1, CameraMove::PanRight, TimeOfDay::Dawn, Weather::Fog);
        let f = render(
            &mut FilmRenderer::with_threads(2),
            Req {
                shot: &s,
                image: &image,
                ms: 100,
                caption: None,
                previous: None,
            },
        );
        assert_eq!(f.len(), 3);
    }
}

#[test]
fn damaged_input_is_an_error_and_a_stop_stops() {
    let s = shot(1, CameraMove::Still, TimeOfDay::Noon, Weather::Clear);
    let bad = Image {
        width: 10,
        height: 10,
        rgb: vec![0; 5],
    };
    let depth = flat();
    let req = RenderRequest {
        shot: &s,
        image: &bad,
        depth: &depth,
        duration_ms: 1_000,
        video: VIDEO,
        seed: 1,
        caption: None,
        previous: None,
    };
    let mut r = FilmRenderer::with_threads(2);
    assert!(r.render_shot(&req, &mut |_| Ok(())).is_err());
    let good = scene(32, 18);
    let req = RenderRequest {
        image: &good,
        ..req
    };
    let mut seen = 0;
    let err = r
        .render_shot(&req, &mut |_| {
            seen += 1;
            if seen == 5 {
                Err(PortError::new("stopped"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert_eq!(err.to_string(), "stopped");
    assert_eq!(seen, 5);
}

/// Speed at 720p, printed. Run with --release --ignored to measure.
#[test]
#[ignore = "speed measurement; run by hand"]
fn speed_at_720p() {
    let image = scene(1280, 720);
    let video = VideoSettings {
        width: 1280,
        height: 720,
        fps: 30,
    };
    let depth = flat();
    let cap = block_caption("A caption of medium length here", 1100, 33);
    for weather in [Weather::Clear, Weather::Storm, Weather::Fog] {
        let s = shot(1, CameraMove::SlowPush, TimeOfDay::Evening, weather);
        let req = RenderRequest {
            shot: &s,
            image: &image,
            depth: &depth,
            duration_ms: 3_000,
            video,
            seed: 1,
            caption: Some(&cap),
            previous: None,
        };
        let mut r = FilmRenderer::new();
        let start = std::time::Instant::now();
        let n = r.render_shot(&req, &mut |_| Ok(())).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
        println!("{weather:?}: {ms:.1} ms per frame");
    }
}

/// Saves sample frames as PNG when STORYFILM_TEST_OUTPUT is set.
#[test]
fn save_sample_frames() {
    let Some(dir) = std::env::var_os("STORYFILM_TEST_OUTPUT") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir).join("frames");
    std::fs::create_dir_all(&dir).unwrap();
    // STORYFILM_TEST_PICTURE: a real picture (SFIM) to look at, at 720p.
    let real = std::env::var_os("STORYFILM_TEST_PICTURE")
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| Image::from_bytes(&b).ok());
    let video = if real.is_some() {
        VideoSettings::HD_720
    } else {
        VideoSettings {
            width: 640,
            height: 360,
            fps: 30,
        }
    };
    let image = real.unwrap_or_else(|| scene(768, 448));
    let depth = flat();
    let cap = block_caption("Caption here", 500, 17);
    let mut r = FilmRenderer::new();
    for &time in TimeOfDay::ALL {
        for &weather in Weather::ALL {
            let s = shot(1, CameraMove::SlowPush, time, weather);
            let req = RenderRequest {
                shot: &s,
                image: &image,
                depth: &depth,
                duration_ms: 2_000,
                video,
                seed: 9,
                caption: Some(&cap),
                previous: None,
            };
            let mut keep = None;
            r.render_shot(&req, &mut |f| {
                if f.index == 30 {
                    keep = Some(f.clone());
                }
                Ok(())
            })
            .unwrap();
            let f = keep.unwrap();
            let img = Image {
                width: f.width,
                height: f.height,
                rgb: f.rgb,
            };
            let name = format!("{}-{}.png", time.word(), weather.word());
            std::fs::write(dir.join(name), png::encode(&img)).unwrap();
        }
    }
}

/// With STORYFILM_TEST_OUTPUT and a tall STORYFILM_TALL_PICTURE (SFIM):
/// the first, middle and last frames of a slow push and a tilt over the
/// picture shown whole (framing::show_whole), to look at.
#[test]
fn save_tall_picture_frames() {
    let (Some(dir), Some(path)) = (
        std::env::var_os("STORYFILM_TEST_OUTPUT"),
        std::env::var_os("STORYFILM_TALL_PICTURE"),
    ) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir).join("frames");
    std::fs::create_dir_all(&dir).unwrap();
    let photo = Image::from_bytes(&std::fs::read(path).unwrap()).unwrap();
    assert!(storyfilm_adapter_film::framing::is_tall(&photo));
    let (image, focus) = storyfilm_adapter_film::framing::show_whole(&photo);
    let depth = flat();
    let mut r = FilmRenderer::new();
    for movement in [CameraMove::SlowPush, CameraMove::TiltDown] {
        let mut s = shot(1, movement, TimeOfDay::Evening, Weather::Clear);
        s.camera.focus = Some(focus);
        let req = RenderRequest {
            shot: &s,
            image: &image,
            depth: &depth,
            duration_ms: 2_000,
            video: VideoSettings::HD_720,
            seed: 9,
            caption: None,
            previous: None,
        };
        r.render_shot(&req, &mut |f| {
            if [15, 30, 59].contains(&f.index) {
                let img = Image {
                    width: f.width,
                    height: f.height,
                    rgb: f.rgb.clone(),
                };
                let name = format!("tall-{}-{}.png", movement.word(), f.index);
                std::fs::write(dir.join(name), png::encode(&img)).unwrap();
            }
            Ok(())
        })
        .unwrap();
    }
}
