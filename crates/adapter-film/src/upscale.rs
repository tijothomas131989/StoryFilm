//! Sharper enlarging for small pictures. A 768×432 painted picture filling
//! a 1280×720 frame, then zoomed, would be stretched more than twice by
//! the per-frame (bilinear) sampling, which looks soft and smeared. So a
//! small picture is first enlarged once per shot with a Catmull-Rom
//! (bicubic) filter, which keeps edges crisp, and the frames sample that.

use storyfilm_application::media::Image;

/// Enlarge until the picture's frame-shaped area is this many times the
/// frame (so even zoomed-in views stay near 1:1).
pub const TARGET: f32 = 1.25;

/// How much to enlarge a `img_w`×`img_h` picture for a `w`×`h` frame;
/// 1 (none) when it is already big enough.
pub fn factor(img_w: u32, img_h: u32, w: u32, h: u32) -> f32 {
    let (iw, ih) = (img_w.max(1) as f32, img_h.max(1) as f32);
    let aspect = w.max(1) as f32 / h.max(1) as f32;
    // Width of the biggest frame-shaped part of the picture.
    let base_w = if iw / ih > aspect { ih * aspect } else { iw };
    let k = TARGET * w as f32 / base_w;
    if k > 1.05 { k.min(4.0) } else { 1.0 }
}

/// Catmull-Rom weights (out of 256) for a sample `t` (0 to 1) past the
/// pixel at offset 0, for offsets -1, 0, 1 and 2.
fn weights(t: f32) -> [i32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    let w = [
        (-t3 + 2.0 * t2 - t) / 2.0,
        (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0,
        (-3.0 * t3 + 4.0 * t2 + t) / 2.0,
        (t3 - t2) / 2.0,
    ];
    let mut q = w.map(|v| (v * 256.0).round() as i32);
    // Sum exactly 256, so flat areas stay exactly flat.
    q[1] += 256 - q.iter().sum::<i32>();
    q
}

/// Where each output position samples: first source index and weights.
fn taps(src: u32, dst: u32, out: &mut Vec<(u32, [i32; 4])>) {
    out.clear();
    let scale = src as f32 / dst as f32;
    for i in 0..dst {
        let x = (i as f32 + 0.5) * scale - 0.5;
        let x0 = x.floor();
        out.push((x0 as i32 as u32, weights(x - x0)));
    }
}

#[inline]
fn clamp_index(i: i64, n: u32) -> usize {
    i.clamp(0, i64::from(n) - 1) as usize
}

/// Reusable buffers, so enlarging allocates only when sizes grow.
#[derive(Default)]
pub struct Upscaler {
    across: Vec<u8>,
    x_taps: Vec<(u32, [i32; 4])>,
    y_taps: Vec<(u32, [i32; 4])>,
}

impl Upscaler {
    /// Enlarges `src` by `k` into `out`.
    pub fn run(&mut self, src: &Image, k: f32, out: &mut Image) {
        let (sw, sh) = (src.width, src.height);
        let dw = ((sw as f32 * k).round() as u32).max(1);
        let dh = ((sh as f32 * k).round() as u32).max(1);
        taps(sw, dw, &mut self.x_taps);
        taps(sh, dh, &mut self.y_taps);
        // Across: sw×sh → dw×sh.
        self.across.resize((dw * sh * 3) as usize, 0);
        for y in 0..sh as usize {
            let row = &src.rgb[y * sw as usize * 3..][..sw as usize * 3];
            let out_row = &mut self.across[y * dw as usize * 3..][..dw as usize * 3];
            for (px, &(x0, w)) in out_row.as_chunks_mut::<3>().0.iter_mut().zip(&self.x_taps) {
                let x0 = i64::from(x0 as i32);
                let idx = [-1, 0, 1, 2].map(|d| clamp_index(x0 + d, sw) * 3);
                for c in 0..3 {
                    let v: i32 = (0..4).map(|k| i32::from(row[idx[k] + c]) * w[k]).sum();
                    px[c] = ((v + 128) >> 8).clamp(0, 255) as u8;
                }
            }
        }
        // Down: dw×sh → dw×dh.
        out.width = dw;
        out.height = dh;
        out.rgb.resize((dw * dh * 3) as usize, 0);
        let stride = dw as usize * 3;
        for (y, &(y0, w)) in self.y_taps.iter().enumerate() {
            let y0 = i64::from(y0 as i32);
            let rows = [-1, 0, 1, 2].map(|d| clamp_index(y0 + d, sh) * stride);
            let out_row = &mut out.rgb[y * stride..][..stride];
            for (i, v) in out_row.iter_mut().enumerate() {
                let s: i32 = (0..4)
                    .map(|k| i32::from(self.across[rows[k] + i]) * w[k])
                    .sum();
                *v = ((s + 128) >> 8).clamp(0, 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_small_pictures_are_enlarged() {
        assert_eq!(factor(1920, 1080, 1280, 720), 1.0);
        assert_eq!(factor(1600, 900, 1280, 720), 1.0);
        let k = factor(768, 432, 1280, 720);
        assert!((k - 1280.0 * 1.25 / 768.0).abs() < 1e-3, "{k}");
        // Tall picture: the frame-shaped part is its full width.
        assert!((factor(400, 900, 1280, 720) - 4.0).abs() < 1e-3);
    }

    #[test]
    fn flat_stays_flat_and_edges_stay_sharp() {
        let flat = Image {
            width: 4,
            height: 3,
            rgb: vec![77; 36],
        };
        let mut up = Upscaler::default();
        let mut out = Image {
            width: 0,
            height: 0,
            rgb: Vec::new(),
        };
        up.run(&flat, 2.5, &mut out);
        assert_eq!((out.width, out.height), (10, 8));
        assert!(out.rgb.iter().all(|&v| v == 77));

        // A black/white edge: bicubic keeps the step steep.
        let mut rgb = Vec::new();
        for _ in 0..8 {
            for x in 0..8 {
                rgb.extend_from_slice(&[if x < 4 { 0 } else { 255 }; 3]);
            }
        }
        let edge = Image {
            width: 8,
            height: 8,
            rgb,
        };
        up.run(&edge, 4.0, &mut out);
        let row: Vec<u8> = (0..out.width).map(|x| out.rgb[(x * 3) as usize]).collect();
        let soft = row.iter().filter(|&&v| (40..215).contains(&v)).count();
        assert!(soft <= 4, "{row:?}");
    }
}
