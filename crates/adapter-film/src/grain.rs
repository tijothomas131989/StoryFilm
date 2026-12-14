//! Light film grain: a small tile of soft noise, laid over each frame at
//! a new random offset, strongest in the mid-tones (as on film). It is
//! made once; each pixel then costs one table read and an add.

use crate::rng::Rng;

/// Tile side in pixels (a power of two).
pub const TILE: usize = 128;
const MASK: u32 = TILE as u32 - 1;

pub struct Grain {
    /// Soft noise, mean 0, spread (standard deviation) about 40.
    tile: Vec<i8>,
    /// Grain strength per brightness, 0 to 256.
    weight: [u16; 256],
}

/// Grain spread in the mid-tones, in steps of 255. Light: visible on a
/// phone screen up close, gone at arm's length.
const STRENGTH: f32 = 2.6;

impl Default for Grain {
    fn default() -> Self {
        Self::new()
    }
}

impl Grain {
    pub fn new() -> Self {
        let n = TILE * TILE;
        let mut rng = Rng::new(0x0047_5241_494e);
        let white: Vec<f32> = (0..n).map(|_| rng.unit() - 0.5).collect();
        // A light blur makes the grain soft and round, not single-pixel
        // sparkle (which also costs the video encoder more).
        let at = |x: usize, y: usize| white[(y % TILE) * TILE + (x % TILE)];
        let mut soft = vec![0f32; n];
        for y in 0..TILE {
            for x in 0..TILE {
                let (xl, yu) = (x + TILE - 1, y + TILE - 1);
                soft[y * TILE + x] = 0.4 * at(x, y)
                    + 0.1 * (at(xl, y) + at(x + 1, y) + at(x, yu) + at(x, y + 1))
                    + 0.05 * (at(xl, yu) + at(x + 1, yu) + at(xl, y + 1) + at(x + 1, y + 1));
            }
        }
        let var = soft.iter().map(|v| v * v).sum::<f32>() / n as f32;
        let k = 40.0 / var.sqrt();
        let tile = soft
            .iter()
            .map(|v| (v * k).clamp(-127.0, 127.0) as i8)
            .collect();
        let mut weight = [0u16; 256];
        for (l, w) in weight.iter_mut().enumerate() {
            let x = l as f32 / 255.0;
            // Some grain in the shadows, most in the mid-tones, little in
            // bright highlights.
            let bell = 4.0 * x * (1.0 - x);
            *w = ((0.3 + 0.7 * bell) * 256.0) as u16;
        }
        Self { tile, weight }
    }

    /// Where frame `index` reads the tile, so the grain moves every frame.
    pub fn offset(seed: u64, index: u32) -> (u32, u32) {
        let mut rng = Rng::new(seed ^ 0x0067_7261_696e ^ (u64::from(index) << 32));
        ((rng.next() as u32) & MASK, (rng.next() as u32) & MASK)
    }

    /// The tile row for frame row `y` at offset `oy`.
    #[inline]
    pub fn row(&self, y: u32, oy: u32) -> &[i8] {
        let r = ((y + oy) & MASK) as usize;
        &self.tile[r * TILE..][..TILE]
    }

    /// The amount to add to a pixel of brightness `luma` (0 to 255) for
    /// tile value `g`.
    #[inline]
    pub fn add(&self, g: i8, luma: i32) -> i32 {
        let w = i32::from(self.weight[luma.clamp(0, 255) as usize]);
        // g spread 40, w up to 256: (40 * 256 * S) >> 16 ≈ S * 0.156 per
        // unit S; S = STRENGTH / 0.156.
        (i32::from(g) * w * SCALE) >> 16
    }
}

const SCALE: i32 = (STRENGTH / 0.156) as i32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grain_is_light_and_even() {
        let g = Grain::new();
        let mean = g.tile.iter().map(|&v| f64::from(v)).sum::<f64>() / g.tile.len() as f64;
        assert!(mean.abs() < 2.0, "{mean}");
        // Mid-tones move by about STRENGTH steps, never by much more.
        let spread = (g
            .tile
            .iter()
            .map(|&v| f64::from(g.add(v, 128)).powi(2))
            .sum::<f64>()
            / g.tile.len() as f64)
            .sqrt();
        assert!((1.5..4.0).contains(&spread), "{spread}");
        assert!(g.tile.iter().all(|&v| g.add(v, 128).abs() <= 12));
        // Highlights get less than mid-tones.
        assert!(g.add(100, 250).abs() < g.add(100, 128).abs());
        assert_ne!(Grain::offset(1, 0), Grain::offset(1, 1));
        assert_eq!(Grain::offset(1, 5), Grain::offset(1, 5));
    }
}
