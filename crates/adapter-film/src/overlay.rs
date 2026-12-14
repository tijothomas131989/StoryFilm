//! Things drawn on top of the shaded frame: rain, wind-blown specks and
//! the caption. Few pixels each, so one thread is enough.

use storyfilm_application::media::Caption;

use crate::rng::Rng;

/// Blends `color` into pixel `i` (byte offset) by `a` (0 to 1).
#[inline]
fn blend(rgb: &mut [u8], i: usize, color: [u8; 3], a: f32) {
    let a = (a.clamp(0.0, 1.0) * 256.0) as i32;
    for c in 0..3 {
        let v = i32::from(rgb[i + c]);
        rgb[i + c] = (v + (((i32::from(color[c]) - v) * a) >> 8)) as u8;
    }
}

/// Falling rain streaks at `s` seconds. `strength` 0 to 1 fades them.
/// The same seed gives the same drops, moving smoothly frame to frame.
pub fn rain(rgb: &mut [u8], w: u32, h: u32, heavy: bool, seed: u64, s: f32, strength: f32) {
    if strength <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let (wf, hf) = (w as f32, h as f32);
    let count = ((w * h) / if heavy { 1_300 } else { 2_600 }).max(4);
    let slant = if heavy { 0.28 } else { 0.15 };
    let color = [212, 220, 232];
    let mut rng = Rng::new(seed ^ 0x5241_494e);
    for _ in 0..count {
        let (r1, r2, r3, r4, r5) = (rng.unit(), rng.unit(), rng.unit(), rng.unit(), rng.unit());
        let len = hf * if heavy { 0.065 } else { 0.045 } * (0.7 + 0.6 * r3);
        let speed = hf * if heavy { 2.3 } else { 1.7 } * (0.85 + 0.3 * r4);
        let span = hf + len;
        let head = (r2 * span + speed * s) % span - len;
        let x = r1 * wf + slant * head;
        let alpha = (0.14 + 0.16 * r5) * strength * if heavy { 1.25 } else { 1.0 };
        let first = head.max(0.0) as u32;
        let last = ((head + len) as u32).min(h);
        for y in first..last {
            let k = (y as f32 - head) / len;
            let xf = (x + slant * (y as f32 - head)).rem_euclid(wf);
            let xi = xf as u32;
            let frac = xf - xi as f32;
            let a = alpha * (0.25 + 0.75 * k);
            let row = (y * w) as usize;
            blend(
                rgb,
                (row + xi.min(w - 1) as usize) * 3,
                color,
                a * (1.0 - frac),
            );
            blend(rgb, (row + ((xi + 1) % w) as usize) * 3, color, a * frac);
        }
    }
}

/// Leaves and dust blown across the frame.
pub fn wind(rgb: &mut [u8], w: u32, h: u32, seed: u64, s: f32, strength: f32) {
    if strength <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let (wf, hf) = (w as f32, h as f32);
    let count = ((w * h) / 14_000).max(3);
    let mut rng = Rng::new(seed ^ 0x5749_4e44);
    for _ in 0..count {
        let (r1, r2, r3, r4, r5) = (rng.unit(), rng.unit(), rng.unit(), rng.unit(), rng.unit());
        let margin = hf * 0.03;
        let speed = wf * (0.16 + 0.24 * r3);
        let x = (r1 * (wf + 2.0 * margin) + speed * s) % (wf + 2.0 * margin) - margin;
        let wobble = (s * (1.5 + 2.0 * r4) + r5 * std::f32::consts::TAU).sin();
        let y = r2 * hf + wobble * hf * 0.025;
        let size = ((1.2 + 2.2 * r5) * hf / 720.0).max(1.0);
        let color = if r4 > 0.5 {
            [188, 166, 118]
        } else {
            [118, 136, 70]
        };
        let alpha = 0.6 * strength;
        let (x0, y0) = (
            (x - size / 2.0).max(0.0) as u32,
            (y - size / 2.0).max(0.0) as u32,
        );
        let (x1, y1) = (
            ((x + size / 2.0) as u32).min(w),
            ((y + size / 2.0) as u32).min(h),
        );
        for py in y0..y1 {
            for px in x0..x1 {
                blend(rgb, ((py * w + px) * 3) as usize, color, alpha);
            }
        }
    }
}

/// Top row of the caption: centred, a little above the bottom edge.
pub fn caption_top(frame_h: u32, caption_h: u32) -> u32 {
    frame_h.saturating_sub(frame_h * 6 / 100 + caption_h)
}

/// Draws `cap` (premultiplied alpha) centred near the bottom, at `alpha` 0 to 1.
pub fn caption(rgb: &mut [u8], w: u32, h: u32, cap: &Caption, alpha: f32) {
    let alpha = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
    if alpha == 0 || cap.width == 0 || cap.height == 0 {
        return;
    }
    let top = caption_top(h, cap.height);
    let (left, skip) = if cap.width <= w {
        ((w - cap.width) / 2, 0)
    } else {
        (0, (cap.width - w) / 2)
    };
    let cols = cap.width.min(w);
    for cy in 0..cap.height.min(h - top) {
        let src = ((cy * cap.width + skip) * 4) as usize;
        let dst = (((top + cy) * w + left) * 3) as usize;
        let src = &cap.rgba[src..src + cols as usize * 4];
        let dst = &mut rgb[dst..dst + cols as usize * 3];
        for (d, s) in dst
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0)
        {
            let a = (u32::from(s[3]) * alpha) >> 8;
            if a == 0 {
                continue;
            }
            // Premultiplied: colour already carries its alpha.
            for c in 0..3 {
                let v = u32::from(d[c]);
                let t = (u32::from(s[c]) * alpha) >> 8;
                d[c] = ((v * (255 - a) + 127) / 255 + t).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_moves_between_frames_and_is_repeatable() {
        let (w, h) = (160, 90);
        let draw = |s| {
            let mut rgb = vec![40u8; (w * h * 3) as usize];
            rain(&mut rgb, w, h, true, 3, s, 1.0);
            rgb
        };
        let a = draw(0.5);
        assert_eq!(a, draw(0.5));
        assert_ne!(a, draw(0.53));
        assert!(a.iter().any(|&v| v > 60));
        // Nothing at strength 0.
        let mut rgb = vec![40u8; (w * h * 3) as usize];
        rain(&mut rgb, w, h, true, 3, 0.5, 0.0);
        assert!(rgb.iter().all(|&v| v == 40));
    }

    #[test]
    fn caption_lands_centred_at_the_bottom() {
        let (w, h) = (100, 50);
        let cap = Caption {
            width: 20,
            height: 4,
            rgba: [255, 255, 255, 255].repeat(80),
        };
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        caption(&mut rgb, w, h, &cap, 1.0);
        let top = caption_top(h, 4);
        assert_eq!(top, 43);
        let at = |x: u32, y: u32| rgb[((y * w + x) * 3) as usize];
        assert_eq!(at(50, top + 1), 255);
        assert_eq!(at(39, top + 1), 0);
        assert_eq!(at(40, top + 1), 255);
        assert_eq!(at(50, top - 1), 0);
        // A caption wider than the frame is cropped, not a crash.
        let wide = Caption {
            width: 300,
            height: 60,
            rgba: vec![255; 300 * 60 * 4],
        };
        caption(&mut rgb, w, h, &wide, 0.5);
    }
}
