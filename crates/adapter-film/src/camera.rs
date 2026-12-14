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

/// Gentle ease in and out that never quite stops, so moves feel smooth
/// but alive. `t` from 0 to 1.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let smooth = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
    0.4 * t + 0.6 * smooth
}

/// Size (1 = the whole picture, cover-fitted) and centre (0 to 1) of the
/// view at `t` (0 to 1, already eased).
fn path(movement: CameraMove, t: f32) -> (f32, f32, f32) {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    match movement {
        CameraMove::Still => (0.96, 0.5, 0.5),
        CameraMove::SlowPush => (lerp(1.0, 0.82), 0.5, 0.5),
        CameraMove::SlowPull => (lerp(0.82, 1.0), 0.5, 0.5),
        CameraMove::PanLeft => (0.84, lerp(0.62, 0.38), 0.5),
        CameraMove::PanRight => (0.84, lerp(0.38, 0.62), 0.5),
        CameraMove::TiltUp => (0.84, 0.5, lerp(0.62, 0.38)),
        CameraMove::TiltDown => (0.84, 0.5, lerp(0.38, 0.62)),
        CameraMove::Drift => (lerp(0.93, 0.87), lerp(0.46, 0.54), lerp(0.53, 0.47)),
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
        assert!((at(CameraMove::SlowPush, 1.0).width - 1280.0 * 0.82).abs() < 0.01);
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
    fn ease_starts_and_ends_in_place() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(1.0) - 1.0).abs() < 1e-6);
        assert!(ease(0.25) < 0.25 && ease(0.75) > 0.75);
    }
}
