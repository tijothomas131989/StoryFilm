//! The light of a shot: colour grade for the time of day and weather, a
//! soft sun glow, vignette, fog and lightning. Everything is worked out
//! once per shot (or once per frame for tables), never per pixel.

use storyfilm_domain::{TimeOfDay, Weather};

use crate::rng::Rng;

/// Settings for one time of day and weather.
#[derive(Clone, Debug, PartialEq)]
pub struct Grade {
    pub gain: [f32; 3],
    pub lift: [f32; 3],
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// How dark the corners get, 0 to 1.
    pub vignette: f32,
    /// Sun or lamp glow: centre (parts of the frame), radius (parts of
    /// the frame height), colour (0 to 1) times strength.
    pub glow: Option<Glow>,
    pub fog: Fog,
    pub rain: Rain,
    pub lightning: bool,
    pub wind: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub color: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    /// 0 for none, up to about 0.6 for thick fog.
    pub density: f32,
    /// How patchy it is, 0 (even haze) to 1.
    pub patchy: f32,
    pub color: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rain {
    None,
    Light,
    Heavy,
}

pub fn grade(time: TimeOfDay, weather: Weather) -> Grade {
    let glow = |x, y, radius, color: [f32; 3], s: f32| {
        Some(Glow {
            x,
            y,
            radius,
            color: color.map(|c| c * s),
        })
    };
    let mut g = match time {
        TimeOfDay::Dawn => Grade {
            gain: [1.03, 0.97, 1.02],
            lift: [0.02, 0.01, 0.03],
            brightness: 0.95,
            contrast: 0.97,
            saturation: 0.92,
            vignette: 0.28,
            glow: glow(0.12, 0.42, 0.55, [1.0, 0.72, 0.62], 0.42),
            ..neutral()
        },
        TimeOfDay::Morning => Grade {
            gain: [1.03, 1.01, 0.96],
            brightness: 1.02,
            saturation: 1.05,
            vignette: 0.2,
            glow: glow(0.18, 0.1, 0.6, [1.0, 0.9, 0.7], 0.3),
            ..neutral()
        },
        TimeOfDay::Noon => Grade {
            contrast: 1.06,
            saturation: 1.06,
            vignette: 0.16,
            glow: glow(0.5, -0.1, 0.7, [1.0, 0.98, 0.92], 0.14),
            ..neutral()
        },
        TimeOfDay::Afternoon => Grade {
            gain: [1.05, 1.0, 0.93],
            contrast: 1.03,
            saturation: 1.05,
            vignette: 0.2,
            glow: glow(0.86, 0.18, 0.6, [1.0, 0.85, 0.6], 0.26),
            ..neutral()
        },
        TimeOfDay::Evening => Grade {
            gain: [1.12, 0.96, 0.8],
            lift: [0.02, 0.0, 0.0],
            contrast: 1.06,
            saturation: 1.1,
            vignette: 0.32,
            glow: glow(0.8, 0.38, 0.62, [1.0, 0.6, 0.28], 0.5),
            ..neutral()
        },
        TimeOfDay::Night => Grade {
            gain: [0.55, 0.66, 0.9],
            lift: [0.0, 0.01, 0.035],
            brightness: 0.68,
            contrast: 1.04,
            saturation: 0.65,
            vignette: 0.5,
            glow: glow(0.75, 0.05, 0.5, [0.45, 0.55, 0.8], 0.18),
            ..neutral()
        },
    };
    let fog_color = match time {
        TimeOfDay::Dawn => [222, 208, 212],
        TimeOfDay::Evening => [214, 186, 168],
        TimeOfDay::Night => [52, 60, 82],
        _ => [208, 212, 218],
    };
    let dim_glow = |g: &mut Grade, k: f32| {
        if let Some(glow) = &mut g.glow {
            glow.color = glow.color.map(|c| c * k);
        }
    };
    let haze = |density, patchy| Fog {
        density,
        patchy,
        color: fog_color,
    };
    match weather {
        Weather::Clear => {}
        Weather::Cloudy => {
            g.saturation *= 0.8;
            g.contrast *= 0.93;
            g.gain = [g.gain[0] * 0.97, g.gain[1] * 0.99, g.gain[2] * 1.02];
            dim_glow(&mut g, 0.35);
            g.fog = haze(0.08, 0.3);
        }
        Weather::Rain => {
            g.saturation *= 0.75;
            g.brightness *= 0.86;
            g.gain = [g.gain[0] * 0.95, g.gain[1] * 0.99, g.gain[2] * 1.04];
            dim_glow(&mut g, 0.2);
            g.fog = haze(0.14, 0.4);
            g.rain = Rain::Light;
        }
        Weather::Storm => {
            g.saturation *= 0.62;
            g.brightness *= 0.72;
            g.contrast *= 1.05;
            g.gain = [g.gain[0] * 0.93, g.gain[1] * 0.98, g.gain[2] * 1.06];
            g.vignette = (g.vignette + 0.15).min(0.7);
            g.glow = None;
            g.fog = haze(0.2, 0.5);
            g.rain = Rain::Heavy;
            g.lightning = true;
        }
        Weather::Fog => {
            g.saturation *= 0.8;
            g.contrast *= 0.88;
            dim_glow(&mut g, 0.6);
            g.fog = haze(0.55, 1.0);
        }
        Weather::Wind => {
            g.wind = true;
        }
    }
    g
}

fn neutral() -> Grade {
    Grade {
        gain: [1.0; 3],
        lift: [0.0; 3],
        brightness: 1.0,
        contrast: 1.0,
        saturation: 1.0,
        vignette: 0.2,
        glow: None,
        fog: Fog {
            density: 0.0,
            patchy: 0.0,
            color: [0; 3],
        },
        rain: Rain::None,
        lightning: false,
        wind: false,
    }
}

/// Per-shot tables for one frame size.
pub struct Look {
    pub grade: Grade,
    /// Saturation, 256 = unchanged.
    pub saturation: i32,
    /// Vignette darkening per column and row (subtracted from 256).
    pub vig_x: Vec<u16>,
    pub vig_y: Vec<u16>,
    /// Glow strength per column and row (multiplied, 256 = full).
    pub glow_x: Vec<u16>,
    pub glow_y: Vec<u16>,
    /// Glow colour, 0 to 255 per channel.
    pub glow_color: [u32; 3],
}

impl Look {
    pub fn new(time: TimeOfDay, weather: Weather, width: u32, height: u32) -> Self {
        let grade = grade(time, weather);
        let (w, h) = (width.max(1) as f32, height.max(1) as f32);
        let half = grade.vignette * 128.0;
        let vig = |n: u32, len: f32| -> Vec<u16> {
            (0..n)
                .map(|i| {
                    let d = (i as f32 + 0.5) / len * 2.0 - 1.0;
                    // Flat in the middle, darker towards the edges.
                    (half * d * d * (0.6 + 0.4 * d * d)) as u16
                })
                .collect()
        };
        let (glow_x, glow_y, glow_color) = match grade.glow {
            Some(g) => {
                // A round glow: exp(-(dx²+dy²)/r²) splits into a column
                // part and a row part. Distances in frame heights.
                let r2 = g.radius * g.radius;
                let gx = (0..width)
                    .map(|x| {
                        let d = ((x as f32 + 0.5) - g.x * w) / h;
                        ((-d * d / r2).exp() * 256.0) as u16
                    })
                    .collect();
                let gy = (0..height)
                    .map(|y| {
                        let d = (y as f32 + 0.5) / h - g.y;
                        ((-d * d / r2).exp() * 256.0) as u16
                    })
                    .collect();
                let c = g.color.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u32);
                (gx, gy, c)
            }
            None => (vec![0; width as usize], vec![0; height as usize], [0; 3]),
        };
        Self {
            saturation: (grade.saturation * 256.0) as i32,
            vig_x: vig(width, w),
            vig_y: vig(height, h),
            glow_x,
            glow_y,
            glow_color,
            grade,
        }
    }

    /// Colour tables for one frame. `flash` (0 to 1) is lightning.
    pub fn tables(&self, flash: f32, out: &mut [[u8; 256]; 3]) {
        let g = &self.grade;
        let flash_color = [0.85, 0.9, 1.0];
        for (c, table) in out.iter_mut().enumerate() {
            for (v, slot) in table.iter_mut().enumerate() {
                let mut x = v as f32 / 255.0;
                x = (x - 0.5) * g.contrast + 0.5;
                x = x * g.brightness * g.gain[c] + g.lift[c];
                // Lightning lifts the darks most, like a real flash.
                x += flash * flash_color[c] * (1.0 - 0.5 * x);
                *slot = (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
}

/// Lightning brightness (0 to 1) at `s` seconds into a `duration_s` shot:
/// one or two strikes, each a bright flash, a short dip and a second
/// flicker. Same seed, same strikes.
pub fn lightning(seed: u64, duration_s: f32, s: f32) -> f32 {
    let mut rng = Rng::new(seed ^ 0x4c49_4748_544e);
    let strikes = 1 + (rng.next() % 2) as u32;
    let mut total = 0.0;
    for k in 0..strikes {
        let at = duration_s * (0.2 + 0.55 * (k as f32 + rng.unit()) / strikes as f32);
        let dt = s - at;
        if (0.0..0.5).contains(&dt) {
            total += 0.7 * (-dt * 18.0).exp();
            let dt2 = dt - 0.12;
            if (0.0..0.4).contains(&dt2) {
                total += 0.45 * (-dt2 * 12.0).exp();
            }
        }
    }
    f32::min(total, 1.0)
}

/// A patchy fog field on a coarse grid, drifting slowly with time.
pub struct FogField {
    /// Grid cell size in frame pixels.
    pub cell: u32,
    pub cols: usize,
    pub rows: usize,
    /// Fog amount per grid point, 0 to 255.
    pub amount: Vec<u8>,
}

/// Most grid columns, so a row of them fits on the stack.
pub const FOG_MAX_COLS: usize = 256;

impl FogField {
    pub fn new(width: u32, height: u32) -> Self {
        let cell = 16u32.max(width.div_ceil(FOG_MAX_COLS as u32 - 4));
        let cols = (width / cell + 2) as usize;
        let rows = (height / cell + 2) as usize;
        Self {
            cell,
            cols,
            rows,
            amount: vec![0; cols * rows],
        }
    }

    /// Fills the grid for `fog` at `s` seconds.
    pub fn update(&mut self, fog: &Fog, height: u32, seed: u64, s: f32) {
        let h = height.max(1) as f32;
        let seed = (seed as u32) ^ (seed >> 32) as u32;
        for j in 0..self.rows {
            let v = (j as u32 * self.cell) as f32 / h;
            // Thicker near the ground (bottom of the frame).
            let low = 0.65 + 0.5 * v.min(1.0);
            for i in 0..self.cols {
                let u = (i as u32 * self.cell) as f32 / h;
                let n1 = value_noise(u * 2.2 + s * 0.045, v * 2.2, seed);
                let n2 = value_noise(u * 5.5 - s * 0.03, v * 5.5 + s * 0.01, seed ^ 0x9e37);
                let n = 0.65 * n1 + 0.35 * n2;
                let d = fog.density * (1.0 - fog.patchy * 0.8 + fog.patchy * 1.6 * n) * low;
                self.amount[j * self.cols + i] = (d.clamp(0.0, 0.92) * 255.0) as u8;
            }
        }
    }
}

/// Smooth noise from 0 to 1.
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (xi, yi) = (xi as i32, yi as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(fx), s(fy));
    let h = |a: i32, b: i32| hash(a, b, seed);
    let top = h(xi, yi) + (h(xi + 1, yi) - h(xi, yi)) * sx;
    let bottom = h(xi, yi + 1) + (h(xi + 1, yi + 1) - h(xi, yi + 1)) * sx;
    top + (bottom - top) * sy
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed;
    h ^= h >> 13;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 16;
    (h & 0xffff) as f32 / 65535.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_time_and_weather_has_a_sensible_grade() {
        for &t in TimeOfDay::ALL {
            for &w in Weather::ALL {
                let g = grade(t, w);
                assert!(g.brightness > 0.4 && g.brightness <= 1.1, "{t:?} {w:?}");
                assert!(g.fog.density < 0.7);
                let look = Look::new(t, w, 64, 36);
                let mut lut = [[0u8; 256]; 3];
                look.tables(0.0, &mut lut);
                // Brighter in, brighter out.
                for table in &lut {
                    assert!(table.windows(2).all(|p| p[0] <= p[1]), "{t:?} {w:?}");
                }
            }
        }
    }

    #[test]
    fn lightning_strikes_briefly() {
        let lit: Vec<f32> = (0..120)
            .map(|i| lightning(7, 4.0, i as f32 / 30.0))
            .collect();
        let flashing = lit.iter().filter(|&&f| f > 0.1).count();
        assert!((2..30).contains(&flashing), "{flashing}");
        assert!(lit.iter().cloned().fold(0.0, f32::max) > 0.5);
        assert_eq!(lightning(7, 4.0, 1.3), lightning(7, 4.0, 1.3));
    }

    #[test]
    fn fog_grid_fits_and_moves() {
        let mut f = FogField::new(1280, 720);
        assert!(f.cols <= FOG_MAX_COLS);
        assert!((f.cols as u32 - 1) * f.cell >= 1280 && (f.rows as u32 - 1) * f.cell >= 720);
        let fog = grade(TimeOfDay::Morning, Weather::Fog).fog;
        f.update(&fog, 720, 1, 0.0);
        let a = f.amount.clone();
        f.update(&fog, 720, 1, 2.0);
        assert_ne!(a, f.amount);
        let mean = a.iter().map(|&v| u32::from(v)).sum::<u32>() / a.len() as u32;
        assert!((60..200).contains(&mean), "{mean}");
    }
}
