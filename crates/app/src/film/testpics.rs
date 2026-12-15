//! Three drawn test pictures (a village by day, a river at evening, a
//! house at night), so a film can be made with no gallery and no AI: used
//! by the emulator test and the "Try with test pictures" button.

use storyfilm_application::media::Image;

/// Picture `n` (0, 1 or 2), `w`×`h`.
pub fn picture(n: u32, w: u32, h: u32) -> Image {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            rgb.extend_from_slice(&match n % 3 {
                0 => village(u, v),
                1 => river(u, v),
                _ => house(u, v),
            });
        }
    }
    Image {
        width: w,
        height: h,
        rgb,
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn px(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| v.clamp(0.0, 255.0) as u8)
}

/// Coconut palm: a trunk and a few fronds, as a mask.
fn palm(u: f32, v: f32, x: f32, base: f32, height: f32) -> bool {
    let top = base - height;
    let lean = (base - v) / height * 0.025;
    if v > top && v < base && (u - x - lean).abs() < 0.006 {
        return true;
    }
    let (dx, dy) = (u - x - 0.025, v - top);
    let r = (dx * dx * 0.6 + dy * dy * 4.0).sqrt();
    r < 0.07 && (dx.atan2(dy) * 5.0).sin().abs() > 0.35
}

fn village(u: f32, v: f32) -> [u8; 3] {
    let hill = 0.52 + 0.05 * (u * 6.0).sin() + 0.02 * (u * 19.0).cos();
    let road = (u - 0.5).abs() < 0.04 + (v - 0.55) * 0.5 && v > 0.55;
    let c = if palm(u, v, 0.18, 0.62, 0.35) || palm(u, v, 0.82, 0.6, 0.3) {
        [40.0, 70.0, 35.0]
    } else if (0.62..0.74).contains(&u) && (0.44..0.58).contains(&v) {
        if v < 0.49 - (u - 0.68).abs() * 0.4 {
            [150.0, 60.0, 40.0]
        } else {
            [225.0, 210.0, 180.0]
        }
    } else if road {
        [165.0, 90.0, 60.0]
    } else if v < hill {
        mix([95.0, 150.0, 230.0], [200.0, 220.0, 240.0], v / hill)
    } else {
        let g = 110.0 + 40.0 * ((u * 50.0).sin() * (v * 40.0).cos());
        [45.0, g, 40.0]
    };
    px(c)
}

fn river(u: f32, v: f32) -> [u8; 3] {
    let bank = 0.5 + 0.03 * (u * 8.0).sin();
    let c = if palm(u, v, 0.1, 0.5, 0.32) || palm(u, v, 0.3, 0.48, 0.26) {
        [30.0, 45.0, 30.0]
    } else if v < 0.42 {
        let d = ((u - 0.7).powi(2) + (v - 0.33).powi(2)).sqrt();
        if d < 0.05 {
            [255.0, 220.0, 150.0]
        } else {
            mix([120.0, 140.0, 200.0], [240.0, 180.0, 120.0], v / 0.42)
        }
    } else if v < bank {
        [50.0, 90.0, 45.0]
    } else {
        let ripple = 15.0 * ((v * 120.0).sin() * (u * 9.0).cos());
        let glow = (1.0 - (u - 0.7).abs() * 6.0).max(0.0) * 80.0;
        [
            60.0 + glow + ripple,
            100.0 + glow * 0.6 + ripple,
            140.0 + ripple,
        ]
    };
    px(c)
}

fn house(u: f32, v: f32) -> [u8; 3] {
    let wall = (0.3..0.7).contains(&u) && (0.4..0.85).contains(&v);
    let roof = v < 0.4 && v > 0.22 && (u - 0.5).abs() < 0.25 - (0.4 - v) * 1.2;
    let window = (0.4..0.48).contains(&u) && (0.52..0.64).contains(&v);
    let door = (0.54..0.62).contains(&u) && (0.6..0.85).contains(&v);
    let c = if window {
        [255.0, 200.0, 110.0]
    } else if door {
        [90.0, 55.0, 35.0]
    } else if roof {
        [130.0, 70.0, 50.0]
    } else if wall {
        [205.0, 190.0, 160.0]
    } else if v > 0.85 {
        [70.0, 95.0, 50.0]
    } else {
        let star = ((u * 997.0).sin() * (v * 991.0).cos()).abs() > 0.9995;
        if star {
            [255.0, 255.0, 240.0]
        } else {
            mix([70.0, 100.0, 170.0], [150.0, 170.0, 200.0], v)
        }
    };
    px(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_different_pictures_of_any_size() {
        let a = picture(0, 64, 36);
        let b = picture(1, 64, 36);
        let c = picture(2, 64, 36);
        assert_eq!(a.rgb.len(), 64 * 36 * 3);
        assert_ne!(a.rgb, b.rgb);
        assert_ne!(b.rgb, c.rgb);
        assert_eq!(picture(0, 3, 300).rgb.len(), 3 * 300 * 3);
    }
}
