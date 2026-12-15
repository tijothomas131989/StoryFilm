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

/// One depth layer of rain. Sizes are parts of the frame height, so rain
/// looks the same at any video size.
#[derive(Clone, Copy, Debug)]
struct RainLayer {
    /// Frame pixels per drop (more = fewer drops).
    area_per_drop: u32,
    length: f32,
    /// Fall speed, frame heights per second.
    speed: f32,
    /// Streak width in pixels at 720 lines.
    width: f32,
    alpha: f32,
    /// Sideways lean per pixel of fall.
    slant: f32,
}

/// Far rain: many short, thin, faint streaks falling slowly. Near rain:
/// a few long, wide, soft streaks rushing past (blurred, as a camera sees
/// drops close to the lens). Heavy rain adds a middle layer.
const LIGHT_RAIN: [RainLayer; 2] = [
    RainLayer {
        area_per_drop: 2_600,
        length: 0.03,
        speed: 1.3,
        width: 1.0,
        alpha: 0.1,
        slant: 0.1,
    },
    RainLayer {
        area_per_drop: 16_000,
        length: 0.16,
        speed: 2.8,
        width: 2.4,
        alpha: 0.09,
        slant: 0.16,
    },
];
const HEAVY_RAIN: [RainLayer; 3] = [
    RainLayer {
        area_per_drop: 1_300,
        length: 0.035,
        speed: 1.5,
        width: 1.0,
        alpha: 0.12,
        slant: 0.16,
    },
    RainLayer {
        area_per_drop: 5_000,
        length: 0.08,
        speed: 2.2,
        width: 1.5,
        alpha: 0.12,
        slant: 0.22,
    },
    RainLayer {
        area_per_drop: 8_000,
        length: 0.2,
        speed: 3.2,
        width: 2.8,
        alpha: 0.11,
        slant: 0.28,
    },
];

/// Falling rain at `s` seconds, in depth layers. `strength` 0 to 1 fades
/// it. The same seed gives the same drops, moving smoothly frame to frame.
pub fn rain(rgb: &mut [u8], w: u32, h: u32, heavy: bool, seed: u64, s: f32, strength: f32) {
    if strength <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let layers: &[RainLayer] = if heavy { &HEAVY_RAIN } else { &LIGHT_RAIN };
    for (k, layer) in layers.iter().enumerate() {
        let seed = seed ^ 0x5241_494e ^ ((k as u64 + 1) << 40);
        streaks(rgb, w, h, layer, seed, s, strength);
    }
}

fn streaks(rgb: &mut [u8], w: u32, h: u32, layer: &RainLayer, seed: u64, s: f32, strength: f32) {
    let (wf, hf) = (w as f32, h as f32);
    let count = ((w * h) / layer.area_per_drop).max(2);
    let color = [206, 213, 224];
    let half = (layer.width * hf / 720.0 / 2.0).max(0.5);
    let mut rng = Rng::new(seed);
    for _ in 0..count {
        let (r1, r2, r3, r4, r5) = (rng.unit(), rng.unit(), rng.unit(), rng.unit(), rng.unit());
        let len = hf * layer.length * (0.75 + 0.5 * r3);
        let speed = hf * layer.speed * (0.85 + 0.3 * r4);
        let span = hf + len;
        let head = (r2 * span + speed * s) % span - len;
        let x = r1 * wf + layer.slant * head;
        let alpha = layer.alpha * (0.6 + 0.8 * r5) * strength;
        let first = head.max(0.0) as u32;
        let last = ((head + len) as u32).min(h);
        for y in first..last {
            // Soft at both ends, strongest just below the middle.
            let k = ((y as f32 - head) / len).clamp(0.0, 1.0);
            let a = alpha * (std::f32::consts::PI * k).sin().sqrt();
            let xc = x + layer.slant * (y as f32 - head);
            let row = (y * w) as usize;
            // Box-filtered coverage across the streak width: smooth edges.
            let x0 = (xc - half - 1.0).floor() as i32;
            let x1 = (xc + half + 1.0).ceil() as i32;
            for px in x0..=x1 {
                let cover = (half + 0.5 - (px as f32 + 0.5 - xc).abs()).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let px = px.rem_euclid(w as i32) as usize;
                blend(rgb, (row + px) * 3, color, a * cover);
            }
        }
    }
}

/// Dust and bits of leaf blown across the frame: small soft specks,
/// stretched a little by their speed.
pub fn wind(rgb: &mut [u8], w: u32, h: u32, seed: u64, s: f32, strength: f32) {
    if strength <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let (wf, hf) = (w as f32, h as f32);
    let count = ((w * h) / 24_000).max(3);
    let mut rng = Rng::new(seed ^ 0x5749_4e44);
    for _ in 0..count {
        let (r1, r2, r3, r4, r5) = (rng.unit(), rng.unit(), rng.unit(), rng.unit(), rng.unit());
        let margin = hf * 0.03;
        let speed = wf * (0.12 + 0.2 * r3);
        let x = (r1 * (wf + 2.0 * margin) + speed * s) % (wf + 2.0 * margin) - margin;
        let wobble = (s * (1.2 + 1.6 * r4) + r5 * std::f32::consts::TAU).sin();
        let y = r2 * hf + wobble * hf * 0.02;
        let r = (0.9 + 1.5 * r5) * hf / 720.0;
        let (rx, ry) = (r * 1.8, r);
        let color = if r4 > 0.5 {
            [178, 162, 128]
        } else {
            [104, 118, 72]
        };
        let alpha = 0.32 * strength;
        let (x0, x1) = (
            (x - rx - 1.0).max(0.0) as u32,
            ((x + rx + 1.0).max(0.0) as u32).min(w),
        );
        let (y0, y1) = (
            (y - ry - 1.0).max(0.0) as u32,
            ((y + ry + 1.0).max(0.0) as u32).min(h),
        );
        for py in y0..y1 {
            for px in x0..x1 {
                let dx = (px as f32 + 0.5 - x) / rx;
                let dy = (py as f32 + 0.5 - y) / ry;
                let d2 = dx * dx + dy * dy;
                if d2 < 1.0 {
                    let a = alpha * (1.0 - d2) * (1.0 - d2);
                    blend(rgb, ((py * w + px) * 3) as usize, color, a);
                }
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
