//! Tall pictures in a wide film. A phone photo is tall; the film is 16:9.
//! Cutting the middle 16:9 strip out of a tall photo keeps only about 40%
//! of its height and often cuts off heads. When no faces were found to
//! aim at, the whole photo is shown instead, in the middle, with a soft,
//! dark, blurred copy of itself filling the sides (as phone video apps
//! show tall photos).

use storyfilm_application::media::Image;
use storyfilm_domain::Focus;

/// Pictures narrower than this many times their height count as tall.
pub const TALL: f32 = 1.2;

/// Height of the framed picture; width is 16:9 of it.
pub const FRAMED_HEIGHT: u32 = 900;

/// How much of the photo's height (from its top) the camera must keep in
/// view: all of it but a little at the bottom, so a slow push still fits.
const KEEP: u32 = 850;

/// Whether `img` is tall enough to be shown whole.
pub fn is_tall(img: &Image) -> bool {
    (img.width as f32) < TALL * img.height as f32
}

/// The whole of `img` in the middle of a 16:9 picture `FRAMED_HEIGHT`
/// high, the sides filled with a blurred, darker copy, and the part of
/// the photo the camera must keep in view.
pub fn show_whole(img: &Image) -> (Image, Focus) {
    let (out_h, out_w) = (FRAMED_HEIGHT, FRAMED_HEIGHT * 16 / 9);
    let fg_w =
        ((img.width as u64 * out_h as u64 / img.height.max(1) as u64) as u32).clamp(1, out_w);
    let x0 = (out_w - fg_w) / 2;

    // The sides: the middle 16:9 part, shrunk to a few dozen pixels,
    // blurred, enlarged again: only soft colour is left.
    let (cw, ch) = if img.width as u64 * 9 > img.height as u64 * 16 {
        (img.height * 16 / 9, img.height)
    } else {
        (img.width, img.width * 9 / 16)
    };
    let middle = crop(
        img,
        (img.width - cw) / 2,
        (img.height - ch) / 2,
        cw.max(1),
        ch.max(1),
    );
    let mut small = shrink(&middle, 48, 27);
    for _ in 0..3 {
        blur(&mut small);
    }
    let mut out = enlarge(&small, out_w, out_h);
    for (i, px) in out.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = (i as u32) % out_w;
        // Darker, a little greyer, and darker still near the photo's edges
        // (a soft shadow), so the eye stays on the photo.
        let gap = if x < x0 {
            x0 - x
        } else {
            x.saturating_sub(x0 + fg_w)
        };
        let shadow = 1.0 - 0.25 * (1.0 - (gap as f32 / 40.0).min(1.0));
        let luma = 0.3 * px[0] as f32 + 0.59 * px[1] as f32 + 0.11 * px[2] as f32;
        for c in px.iter_mut() {
            let v = (*c as f32 * 0.7 + luma * 0.3) * 0.55 * shadow;
            *c = v.round().clamp(0.0, 255.0) as u8;
        }
    }

    // The photo itself, whole.
    let fg = shrink(img, fg_w, out_h);
    for y in 0..out_h as usize {
        let src = &fg.rgb[y * fg_w as usize * 3..(y + 1) * fg_w as usize * 3];
        let at = (y * out_w as usize + x0 as usize) * 3;
        out.rgb[at..at + src.len()].copy_from_slice(src);
    }

    let k = |v: u32| (v as u64 * 1000 / out_w as u64) as u16;
    let focus = Focus {
        left: k(x0),
        top: 0,
        right: k(x0 + fg_w),
        bottom: KEEP as u16,
    };
    (out, focus)
}

fn crop(img: &Image, x: u32, y: u32, w: u32, h: u32) -> Image {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for row in y..y + h {
        let at = ((row * img.width + x) * 3) as usize;
        rgb.extend_from_slice(&img.rgb[at..at + (w * 3) as usize]);
    }
    Image {
        width: w,
        height: h,
        rgb,
    }
}

/// Smaller (or the same size): each new pixel is the average of the old
/// pixels under it.
fn shrink(img: &Image, w: u32, h: u32) -> Image {
    let (sw, sh) = (img.width as u64, img.height as u64);
    let (w64, h64) = (w as u64, h as u64);
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for oy in 0..h64 {
        let (y0, y1) = (
            oy * sh / h64,
            ((oy + 1) * sh / h64).max(oy * sh / h64 + 1).min(sh),
        );
        for ox in 0..w64 {
            let (x0, x1) = (
                ox * sw / w64,
                ((ox + 1) * sw / w64).max(ox * sw / w64 + 1).min(sw),
            );
            let mut sum = [0u64; 3];
            for y in y0..y1 {
                let row = ((y * sw + x0) * 3) as usize;
                for p in img.rgb[row..row + ((x1 - x0) * 3) as usize]
                    .as_chunks::<3>()
                    .0
                {
                    sum[0] += p[0] as u64;
                    sum[1] += p[1] as u64;
                    sum[2] += p[2] as u64;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)).max(1);
            let at = ((oy * w64 + ox) * 3) as usize;
            for c in 0..3 {
                rgb[at + c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    }
    Image {
        width: w,
        height: h,
        rgb,
    }
}

/// Bigger, with smooth (bilinear) in-between pixels.
fn enlarge(img: &Image, w: u32, h: u32) -> Image {
    let (sw, sh) = (img.width as usize, img.height as usize);
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for oy in 0..h as usize {
        let fy = ((oy as f32 + 0.5) * sh as f32 / h as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for ox in 0..w as usize {
            let fx = ((ox as f32 + 0.5) * sw as f32 / w as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let at = (oy * w as usize + ox) * 3;
            for c in 0..3 {
                let p = |x: usize, y: usize| img.rgb[(y * sw + x) * 3 + c] as f32;
                let top = p(x0, y0) + (p(x1, y0) - p(x0, y0)) * tx;
                let bottom = p(x0, y1) + (p(x1, y1) - p(x0, y1)) * tx;
                rgb[at + c] = (top + (bottom - top) * ty).round() as u8;
            }
        }
    }
    Image {
        width: w,
        height: h,
        rgb,
    }
}

/// A small 3×3 blur, edges repeated.
fn blur(img: &mut Image) {
    let (w, h) = (img.width as i64, img.height as i64);
    let src = img.rgb.clone();
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let mut sum = 0u32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (sx, sy) = ((x + dx).clamp(0, w - 1), (y + dy).clamp(0, h - 1));
                        sum += src[((sy * w + sx) * 3 + c) as usize] as u32;
                    }
                }
                img.rgb[((y * w + x) * 3 + c) as usize] = ((sum + 4) / 9) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera;
    use storyfilm_domain::{CameraMove, Framing};

    /// A tall photo: red, with a white "head" band at the very top.
    fn tall() -> Image {
        let (w, h) = (300u32, 600u32);
        let rgb = (0..w * h)
            .flat_map(|i| {
                if i / w < 40 {
                    [255, 255, 255]
                } else {
                    [200, 30, 30]
                }
            })
            .collect();
        Image {
            width: w,
            height: h,
            rgb,
        }
    }

    #[test]
    fn tall_photos_are_shown_whole_with_soft_sides() {
        let img = tall();
        assert!(is_tall(&img));
        assert!(!is_tall(&Image {
            width: 1280,
            height: 720,
            rgb: vec![]
        }));
        assert!(is_tall(&Image {
            width: 1000,
            height: 1000,
            rgb: vec![]
        }));
        let (out, focus) = show_whole(&img);
        assert_eq!((out.width, out.height), (1600, 900));
        let px = |x: u32, y: u32| {
            let at = ((y * out.width + x) * 3) as usize;
            [out.rgb[at], out.rgb[at + 1], out.rgb[at + 2]]
        };
        // The photo fills the height in the middle: 450 wide.
        assert_eq!(px(800, 0), [255, 255, 255], "the top of the photo is kept");
        assert_eq!(px(800, 899), [200, 30, 30]);
        assert_eq!(px(576, 450), [200, 30, 30]);
        assert_eq!(px(1023, 450), [200, 30, 30]);
        // The sides: the same colours, blurred, much darker.
        let side = px(100, 450);
        assert!(side[0] > side[2] && side[0] < 140, "{side:?}");
        assert_eq!(
            (focus.left, focus.top, focus.right, focus.bottom),
            (359, 0, 640, KEEP as u16)
        );
    }

    #[test]
    fn the_camera_keeps_the_whole_top_of_a_tall_photo() {
        let (out, focus) = show_whole(&tall());
        for &m in CameraMove::ALL {
            for i in 0..=10 {
                let t = i as f32 / 10.0;
                let w = camera::window(
                    (out.width, out.height),
                    (1280, 720),
                    m,
                    Framing::Wide,
                    Some(focus),
                    t,
                    (0.0, 0.0),
                );
                // The photo's top edge (the white band) is always in view,
                // and so is its full width.
                assert!(w.top <= 0.5, "{m:?} t={t}: {w:?}");
                assert!(
                    w.left <= 575.5 && w.left + w.width >= 1024.5,
                    "{m:?} t={t}: {w:?}"
                );
            }
        }
    }

    #[test]
    fn shrinking_averages_and_enlarging_is_smooth() {
        let img = Image {
            width: 4,
            height: 2,
            rgb: vec![
                0, 0, 0, 100, 100, 100, 200, 200, 200, 50, 50, 50, 0, 0, 0, 100, 100, 100, 200,
                200, 200, 50, 50, 50,
            ],
        };
        let s = shrink(&img, 2, 1);
        assert_eq!(s.rgb, vec![50, 50, 50, 125, 125, 125]);
        let e = enlarge(&s, 4, 1);
        assert_eq!(e.rgb[0], 50);
        assert!(e.rgb[3] > 50 && e.rgb[6] < 125, "{:?}", e.rgb);
    }
}
