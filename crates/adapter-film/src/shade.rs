//! The per-pixel pass: sample the picture through the camera, then grade,
//! vignette, glow, fog, fade and caption shade. Pure integer maths per
//! pixel; every table is ready before the pass starts. Rows are split
//! across threads; the result does not depend on how many.

use crate::camera::Window;
use crate::grain::{Grain, TILE};
use crate::look::{FOG_MAX_COLS, FogField, Look};

/// Where one output column samples the picture, and the fog grid.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tap {
    /// Byte offsets of the two picture columns.
    pub i0: u32,
    pub i1: u32,
    /// Weight of the second column, 0 to 256.
    pub f: u32,
    /// Fog grid column and weight of the next one (0 to 256).
    pub fog_i: u16,
    pub fog_f: u16,
}

/// Fills `taps` for `window` over a picture `img_w` wide.
pub fn columns(taps: &mut [Tap], window: &Window, img_w: u32, fog_cell: u32) {
    let w = taps.len() as f32;
    let step = window.width / w;
    let last = img_w.saturating_sub(1) as f32;
    for (x, tap) in taps.iter_mut().enumerate() {
        let sx = (window.left + (x as f32 + 0.5) * step - 0.5).clamp(0.0, last);
        let x0 = sx as u32;
        let x1 = (x0 + 1).min(img_w.saturating_sub(1));
        let x = x as u32;
        *tap = Tap {
            i0: x0 * 3,
            i1: x1 * 3,
            f: ((sx - x0 as f32) * 256.0) as u32,
            fog_i: (x / fog_cell) as u16,
            fog_f: ((x % fog_cell) * 256 / fog_cell) as u16,
        };
    }
}

/// What to mix the shot with during a fade.
#[derive(Clone, Copy)]
pub enum Mix<'a> {
    None,
    /// The previous shot's last frame; weight of the new shot, 0 to 256.
    Previous(&'a [u8], u32),
    /// Black; weight of the new shot, 0 to 256.
    Black(u32),
}

pub struct Pass<'a> {
    pub img: &'a [u8],
    pub img_w: u32,
    pub img_h: u32,
    pub window: Window,
    pub width: u32,
    pub height: u32,
    pub taps: &'a [Tap],
    pub look: &'a Look,
    pub tables: &'a [[u8; 256]; 3],
    pub fog: Option<(&'a FogField, [u8; 3])>,
    pub mix: Mix<'a>,
    /// Darkening behind the caption per row, 256 = none.
    pub shade_rows: Option<&'a [u16]>,
    /// Film grain and this frame's offset into its tile.
    pub grain: Option<(&'a Grain, (u32, u32))>,
}

impl Pass<'_> {
    /// Shades rows `first..` into `out` (whole rows).
    pub fn run(&self, first: u32, out: &mut [u8]) {
        let w = self.width as usize;
        let step_y = self.window.height / self.height as f32;
        let last_y = self.img_h.saturating_sub(1);
        let row_bytes = (self.img_w * 3) as usize;
        let sat = self.look.saturation;
        let glow_color = self.look.glow_color;
        let mut fog_row = [0u16; FOG_MAX_COLS];
        for (k, out_row) in out.chunks_exact_mut(w * 3).enumerate() {
            let y = first + k as u32;
            let sy = (self.window.top + (y as f32 + 0.5) * step_y - 0.5).clamp(0.0, last_y as f32);
            let y0 = sy as u32;
            let fy = ((sy - y0 as f32) * 256.0) as u32;
            let y1 = (y0 + 1).min(last_y);
            let r0 = &self.img[y0 as usize * row_bytes..][..row_bytes];
            let r1 = &self.img[y1 as usize * row_bytes..][..row_bytes];
            let vig_y = u32::from(self.look.vig_y[y as usize]);
            let glow_y = u32::from(self.look.glow_y[y as usize]);
            let row_shade = self.shade_rows.map_or(256, |r| u32::from(r[y as usize]));
            let fog_color = self.fog.map(|(field, color)| {
                let j = (y / field.cell) as usize;
                let fj = (y % field.cell) * 256 / field.cell;
                let a = &field.amount[j * field.cols..][..field.cols];
                let b = &field.amount[(j + 1) * field.cols..][..field.cols];
                for (slot, (&a, &b)) in fog_row.iter_mut().zip(a.iter().zip(b)) {
                    *slot = ((u32::from(a) * (256 - fj) + u32::from(b) * fj) >> 8) as u16;
                }
                color
            });
            let grain_row = self.grain.map(|(g, (ox, oy))| (g, g.row(y, oy), ox));
            let prev_row = match self.mix {
                Mix::Previous(prev, _) => Some(&prev[y as usize * w * 3..][..w * 3]),
                _ => None,
            };
            for (x, px) in out_row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let tap = self.taps[x];
                let (i0, i1) = (tap.i0 as usize, tap.i1 as usize);
                let mut rgb = [0i32; 3];
                for c in 0..3 {
                    let top = u32::from(r0[i0 + c]) * (256 - tap.f) + u32::from(r0[i1 + c]) * tap.f;
                    let bot = u32::from(r1[i0 + c]) * (256 - tap.f) + u32::from(r1[i1 + c]) * tap.f;
                    rgb[c] = ((top * (256 - fy) + bot * fy) >> 16) as i32;
                }
                let luma = (77 * rgb[0] + 150 * rgb[1] + 29 * rgb[2]) >> 8;
                let vig = 256u32.saturating_sub(u32::from(self.look.vig_x[x]) + vig_y);
                let glow = (u32::from(self.look.glow_x[x]) * glow_y) >> 8;
                let grain = grain_row.map_or(0, |(g, row, ox)| {
                    g.add(row[(x + ox as usize) & (TILE - 1)], luma)
                });
                let fog = if fog_color.is_some() {
                    let i = tap.fog_i as usize;
                    let f = u32::from(tap.fog_f);
                    (u32::from(fog_row[i]) * (256 - f) + u32::from(fog_row[i + 1]) * f) >> 8
                } else {
                    0
                };
                for c in 0..3 {
                    let v = (luma + (((rgb[c] - luma) * sat) >> 8)).clamp(0, 255) as usize;
                    let mut v = u32::from(self.tables[c][v]);
                    v = (v * vig) >> 8;
                    // Screen blend: glow brightens darks more than lights.
                    let add = (glow * glow_color[c]) >> 8;
                    v += add * (255 - v) / 255;
                    if let Some(color) = fog_color {
                        let t = u32::from(color[c]);
                        v = (v * (256 - fog) + t * fog) >> 8;
                    }
                    v = match self.mix {
                        Mix::None => v,
                        Mix::Black(a) => (v * a) >> 8,
                        Mix::Previous(_, a) => {
                            let p = u32::from(prev_row.map_or(0, |r| r[x * 3 + c]));
                            (v * a + p * (256 - a)) >> 8
                        }
                    };
                    let v = (v as i32 + grain).clamp(0, 255) as u32;
                    px[c] = ((v * row_shade) >> 8).min(255) as u8;
                }
            }
        }
    }
}

/// Runs `pass` over `out` (a whole frame) on up to `threads` threads.
pub fn run(pass: &Pass<'_>, out: &mut [u8], threads: usize) {
    let row = pass.width as usize * 3;
    let rows = pass.height as usize;
    let threads = threads.clamp(1, rows.max(1));
    if threads == 1 {
        pass.run(0, out);
        return;
    }
    let per = rows.div_ceil(threads);
    std::thread::scope(|scope| {
        let mut bands = out.chunks_mut(per * row).enumerate();
        let mine = bands.next();
        for (i, band) in bands {
            scope.spawn(move || pass.run((i * per) as u32, band));
        }
        if let Some((_, band)) = mine {
            pass.run(0, band);
        }
    });
}
