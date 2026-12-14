//! Slow zoom and pan ("Ken Burns") over a still picture.

use storyfilm_domain::{CameraMove, Framing};

/// The part of the picture that fills the frame, in picture pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// Part of the move spent speeding up (and the same slowing down).
const RAMP: f32 = 0.3;

/// Smooth start and stop: the camera speeds up gently over the first 30%
/// of the shot, glides at an even speed, and slows to a stop over the
/// last 30%. Speed follows a half cosine on each ramp, so it never jumps.
/// `t` from 0 to 1.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    // Distance covered after `t` while speeding up (top speed 1).
    let ramp = |t: f32| {
        t / 2.0 - RAMP / (2.0 * std::f32::consts::PI) * (std::f32::consts::PI * t / RAMP).sin()
    };
    let total = 1.0 - RAMP;
    let d = if t < RAMP {
        ramp(t)
    } else if t <= 1.0 - RAMP {
        RAMP / 2.0 + (t - RAMP)
    } else {
        total - ramp(1.0 - t)
    };
    (d / total).clamp(0.0, 1.0)
}

/// Size (1 = the whole picture, cover-fitted) and centre (0 to 1) of the
/// view at `t` (0 to 1, already eased). Moves are small (about a tenth of
/// the picture) and every path stays inside the picture, so a move never
/// runs into the edge and stops short.
fn path(movement: CameraMove, t: f32) -> (f32, f32, f32) {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    match movement {
        CameraMove::Still => (0.97, 0.5, 0.5),
        CameraMove::SlowPush => (lerp(1.0, 0.88), 0.5, 0.5),
        CameraMove::SlowPull => (lerp(0.88, 1.0), 0.5, 0.5),
        CameraMove::PanLeft => (0.88, lerp(0.555, 0.445), 0.5),
        CameraMove::PanRight => (0.88, lerp(0.445, 0.555), 0.5),
        CameraMove::TiltUp => (0.88, 0.5, lerp(0.555, 0.445)),
        CameraMove::TiltDown => (0.88, 0.5, lerp(0.445, 0.555)),
        CameraMove::Drift => (lerp(0.95, 0.9), lerp(0.48, 0.52), lerp(0.515, 0.485)),
    }
}

fn framing_zoom(framing: Framing) -> f32 {
    match framing {
        Framing::Wide => 1.0,
        Framing::Medium => 0.88,
        Framing::Close => 0.76,
    }
}

/// The view of a `img_w`×`img_h` picture in a `out_w`×`out_h` frame at
/// time `t` (0 to 1). `sway` nudges the centre (for wind), in parts of the
/// picture. The view always has the frame's shape and stays inside the
/// picture, so any picture size works.
pub fn window(
    img: (u32, u32),
    out: (u32, u32),
    movement: CameraMove,
    framing: Framing,
    t: f32,
    sway: (f32, f32),
) -> Window {
    let (iw, ih) = (img.0.max(1) as f32, img.1.max(1) as f32);
    let aspect = out.0.max(1) as f32 / out.1.max(1) as f32;
    // Biggest frame-shaped area of the picture ("cover").
    let (base_w, base_h) = if iw / ih > aspect {
        (ih * aspect, ih)
    } else {
        (iw, iw / aspect)
    };
    let (scale, cx, cy) = path(movement, ease(t));
    let scale = scale * framing_zoom(framing);
    let (width, height) = (base_w * scale, base_h * scale);
    let left = ((cx + sway.0) * iw - width / 2.0).clamp(0.0, iw - width);
    let top = ((cy + sway.1) * ih - height / 2.0).clamp(0.0, ih - height);
    Window {
        left,
        top,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_gets_closer_and_pull_goes_back() {
        let at = |m, t| window((1280, 720), (1280, 720), m, Framing::Wide, t, (0.0, 0.0));
        assert_eq!(at(CameraMove::SlowPush, 0.0).width, 1280.0);
        assert!((at(CameraMove::SlowPush, 1.0).width - 1280.0 * 0.88).abs() < 0.01);
        assert!(at(CameraMove::SlowPull, 0.0).width < at(CameraMove::SlowPull, 1.0).width);
        // Pan left: the view moves left.
        assert!(at(CameraMove::PanLeft, 1.0).left < at(CameraMove::PanLeft, 0.0).left);
        assert!(at(CameraMove::TiltUp, 1.0).top < at(CameraMove::TiltUp, 0.0).top);
    }

    #[test]
    fn any_picture_shape_fills_the_frame_and_stays_inside() {
        for img in [(768, 448), (400, 900), (1, 1), (5000, 200)] {
            for &m in CameraMove::ALL {
                for t in [0.0, 0.3, 1.0] {
                    let w = window(img, (1280, 720), m, Framing::Close, t, (0.01, -0.01));
                    assert!(
                        (w.width / w.height - 1280.0 / 720.0).abs() < 1e-3,
                        "{img:?}"
                    );
                    assert!(w.left >= 0.0 && w.top >= 0.0);
                    assert!(w.left + w.width <= img.0 as f32 + 1e-3);
                    assert!(w.top + w.height <= img.1 as f32 + 1e-3);
                }
            }
        }
    }

    #[test]
    fn ease_starts_and_stops_softly() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(1.0) - 1.0).abs() < 1e-6);
        assert!(ease(0.25) < 0.25 && ease(0.75) > 0.75);
        assert!((ease(0.5) - 0.5).abs() < 1e-5);
        // Speed: near zero at both ends, never jumping, steady in the middle.
        let speed = |t: f32| (ease(t + 0.001) - ease(t)) / 0.001;
        assert!(speed(0.0) < 0.05 && speed(0.999) < 0.05);
        let mut last = 0.0;
        for i in 0..1000 {
            let v = speed(i as f32 / 1000.0);
            assert!(v >= 0.0 && (v - last).abs() < 0.02, "{i}: {v} after {last}");
            last = v;
        }
        assert!((speed(0.4) - speed(0.6)).abs() < 1e-2);
    }

    #[test]
    fn moves_never_run_into_the_edge() {
        // Each move keeps changing until its last frame: nothing is
        // clamped flat at the picture edge.
        for &m in CameraMove::ALL {
            if m == CameraMove::Still {
                continue;
            }
            let at = |t| window((1280, 720), (1280, 720), m, Framing::Wide, t, (0.0, 0.0));
            let (a, b) = (at(0.97), at(1.0));
            assert!(a != b, "{m:?} stops early: {a:?}");
        }
    }
}
