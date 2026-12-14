//! Slow zoom and pan ("Ken Burns") over a still picture.

use storyfilm_domain::{CameraMove, Focus, Framing};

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
///
/// It aims at `focus` (the faces) when there is one, and keeps it in view
/// from the first frame to the last: it zooms out as far as needed (never
/// past the whole picture), and if the faces are too tall to fit, it keeps
/// their top (heads, not chins). Without faces it aims at the middle, a
/// little higher on tall pictures, where heads usually are.
pub fn window(
    img: (u32, u32),
    out: (u32, u32),
    movement: CameraMove,
    framing: Framing,
    focus: Option<Focus>,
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
    let face = focus.map(|f| {
        let [l, t, r, b] = f.unit();
        [l * iw, t * ih, r * iw, b * ih]
    });
    let aim = match face {
        Some([l, t, r, b]) => ((l + r) / 2.0 / iw, (t + b) / 2.0 / ih),
        None if ih > iw => (0.5, TALL_AIM),
        None => (0.5, 0.5),
    };
    // Zoom out just enough for the faces, keeping the move: the closest
    // view of the move becomes `need`, the whole picture stays the whole
    // picture, and everything between scales evenly.
    let zoom = framing_zoom(framing);
    let closest = path(movement, 0.0).0.min(path(movement, 1.0).0) * zoom;
    let need = face.map_or(0.0, |[l, t, r, b]| {
        ((r - l) / base_w).max((b - t) / base_h).min(1.0)
    });
    let fit = |s: f32| {
        if need > closest {
            need + (s - closest) * (1.0 - need) / (1.0 - closest).max(1e-6)
        } else {
            s
        }
    };
    // The view at eased time `e`, before shifting: left, top, width, height.
    let view = |e: f32| {
        let (scale, cx, cy) = path(movement, e);
        let scale = fit(scale * zoom).min(1.0);
        let (w, h) = (base_w * scale, base_h * scale);
        (
            (aim.0 + cx - 0.5) * iw - w / 2.0,
            (aim.1 + cy - 0.5) * ih - h / 2.0,
            w,
            h,
        )
    };
    // The first and last views; every view between lies between them
    // (sizes and positions change evenly with eased time).
    let (a, b) = (view(0.0), view(1.0));
    let fx = face.map(|f| (f[0], f[2]));
    let fy = face.map(|f| (f[1], f[3]));
    let e = ease(t);
    // Best: move the whole path, so the move keeps its full length and
    // the faces and the picture edges hold at both ends.
    let shifted = shift((a.0, a.0 + a.2), (b.0, b.0 + b.2), iw, fx).zip(shift(
        (a.1, a.1 + a.3),
        (b.1, b.1 + b.3),
        ih,
        fy,
    ));
    let (left, top, width, height) = match shifted {
        Some((dx, dy)) => {
            let v = view(e);
            (v.0 + dx, v.1 + dy, v.2, v.3)
        }
        // Near an edge there is not room for the whole move: place the
        // first and last views each on their own (the move gets shorter)
        // and glide between them.
        None => {
            let place = |v: (f32, f32, f32, f32)| {
                (
                    place(v.0, v.2, iw, fx, false),
                    place(v.1, v.3, ih, fy, true),
                )
            };
            let ((al, at), (bl, bt)) = (place(a), place(b));
            let lerp = |x: f32, y: f32| x + (y - x) * e;
            (lerp(al, bl), lerp(at, bt), lerp(a.2, b.2), lerp(a.3, b.3))
        }
    };
    Window {
        left: (left + sway.0 * iw).clamp(0.0, (iw - width).max(0.0)),
        top: (top + sway.1 * ih).clamp(0.0, (ih - height).max(0.0)),
        width,
        height,
    }
}

/// Where tall pictures without faces are aimed (0 top, 1 bottom).
const TALL_AIM: f32 = 0.42;

/// The smallest move along one side that keeps both views `a` and `b`
/// (start, end) inside `0..size` and around `face` (start, end). None if
/// there is no such move.
fn shift(a: (f32, f32), b: (f32, f32), size: f32, face: Option<(f32, f32)>) -> Option<f32> {
    let mut lo = (-a.0).max(-b.0);
    let mut hi = (size - a.1).min(size - b.1);
    if let Some((f0, f1)) = face {
        // View end past the face end, view start before the face start.
        lo = lo.max((f1 - a.1).max(f1 - b.1));
        hi = hi.min((f0 - a.0).min(f0 - b.0));
    }
    (lo <= hi + 1e-3).then(|| 0.0_f32.clamp(lo.min(hi), hi))
}

/// Where one view of length `len` starts along a side of `size`: as near
/// `start` as it can while around `face`; a face longer than the view
/// keeps its start in view (`keep_start`: heads, not chins) or its middle.
fn place(start: f32, len: f32, size: f32, face: Option<(f32, f32)>, keep_start: bool) -> f32 {
    let s = match face {
        Some((f0, f1)) if f1 - f0 <= len => start.clamp(f1 - len, f0),
        Some((f0, _)) if keep_start => f0,
        Some((f0, f1)) => (f0 + f1 - len) / 2.0,
        None => start,
    };
    s.clamp(0.0, (size - len).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_gets_closer_and_pull_goes_back() {
        let at = |m, t| {
            window(
                (1280, 720),
                (1280, 720),
                m,
                Framing::Wide,
                None,
                t,
                (0.0, 0.0),
            )
        };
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
                    let w = window(img, (1280, 720), m, Framing::Close, None, t, (0.01, -0.01));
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
            let at = |t| {
                window(
                    (1280, 720),
                    (1280, 720),
                    m,
                    Framing::Wide,
                    None,
                    t,
                    (0.0, 0.0),
                )
            };
            let (a, b) = (at(0.97), at(1.0));
            assert!(a != b, "{m:?} stops early: {a:?}");
        }
    }

    fn contains(w: &Window, f: Focus, img: (u32, u32)) -> bool {
        let [l, t, r, b] = f.unit();
        let (iw, ih) = (img.0 as f32, img.1 as f32);
        w.left <= l * iw + 0.5
            && w.top <= t * ih + 0.5
            && w.left + w.width >= r * iw - 0.5
            && w.top + w.height >= b * ih - 0.5
    }

    #[test]
    fn faces_stay_in_view_for_the_whole_move() {
        // A tall phone photo, a face near the top: the middle strip would
        // cut it off.
        let img = (720, 1280);
        let face = Focus {
            left: 400,
            top: 90,
            right: 600,
            bottom: 260,
        };
        let middle = window(
            img,
            (1280, 720),
            CameraMove::Still,
            Framing::Wide,
            None,
            0.0,
            (0.0, 0.0),
        );
        assert!(!contains(&middle, face, img), "{middle:?}");
        for &m in CameraMove::ALL {
            for framing in [Framing::Wide, Framing::Close] {
                for i in 0..=20 {
                    let t = i as f32 / 20.0;
                    let w = window(img, (1280, 720), m, framing, Some(face), t, (0.0, 0.0));
                    assert!(contains(&w, face, img), "{m:?} {framing:?} t={t}: {w:?}");
                    assert!(w.left >= 0.0 && w.top >= 0.0);
                    assert!(w.left + w.width <= 720.0 + 1e-3 && w.top + w.height <= 1280.0 + 1e-3);
                }
            }
        }
        // Faces in a corner of a wide picture, too.
        let img = (1600, 900);
        let face = Focus {
            left: 20,
            top: 30,
            right: 140,
            bottom: 250,
        };
        for &m in CameraMove::ALL {
            for i in 0..=20 {
                let t = i as f32 / 20.0;
                let w = window(
                    img,
                    (1280, 720),
                    m,
                    Framing::Wide,
                    Some(face),
                    t,
                    (0.0, 0.0),
                );
                assert!(contains(&w, face, img), "{m:?} t={t}: {w:?}");
            }
        }
    }

    #[test]
    fn moves_with_faces_never_stop_part_way() {
        let img = (720, 1280);
        let face = Focus {
            left: 100,
            top: 60,
            right: 300,
            bottom: 200,
        };
        for &m in CameraMove::ALL {
            if m == CameraMove::Still {
                continue;
            }
            let at = |t| {
                window(
                    img,
                    (1280, 720),
                    m,
                    Framing::Wide,
                    Some(face),
                    t,
                    (0.0, 0.0),
                )
            };
            // A move may get shorter near an edge, but it never stops part
            // way: it runs to the last frame, or it stands still.
            assert!(
                at(0.97) != at(1.0) || at(0.0) == at(1.0),
                "{m:?} stops early"
            );
        }
    }

    #[test]
    fn a_big_group_zooms_out_and_keeps_the_heads() {
        // Faces across the whole width: the view zooms out to the full
        // width and keeps their top.
        let img = (720, 1280);
        let group = Focus {
            left: 0,
            top: 200,
            right: 1000,
            bottom: 900,
        };
        for &m in CameraMove::ALL {
            let w = window(
                img,
                (1280, 720),
                m,
                Framing::Close,
                Some(group),
                0.5,
                (0.0, 0.0),
            );
            assert!((w.width - 720.0).abs() < 1e-3, "{m:?}: {w:?}");
            assert!(w.top <= 0.2 * 1280.0 + 0.5, "{m:?}: heads cut: {w:?}");
        }
        // No faces on a tall picture: aimed a little above the middle.
        let w = window(
            img,
            (1280, 720),
            CameraMove::Still,
            Framing::Wide,
            None,
            0.0,
            (0.0, 0.0),
        );
        assert!(w.top + w.height / 2.0 < 0.45 * 1280.0, "{w:?}");
        // No faces on a wide picture: the middle, as before.
        let w = window(
            (1280, 720),
            (1280, 720),
            CameraMove::Still,
            Framing::Wide,
            None,
            0.0,
            (0.0, 0.0),
        );
        assert!(
            (w.left + w.width / 2.0 - 640.0).abs() < 1e-3
                && (w.top + w.height / 2.0 - 360.0).abs() < 1e-3
        );
    }
}
