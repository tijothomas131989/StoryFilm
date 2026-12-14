//! Fake picture and depth models. The "painting" is a simple stage: sky
//! coloured by the time of day, ground by the set, and one block figure per
//! character, so each shot looks different in test outputs.

use storyfilm_application::media::{DepthMap, Image};
use storyfilm_application::{DepthModel, ImageModel, Model, PaintRequest, PortError};
use storyfilm_domain::{StagePosition, TimeOfDay, Weather};

use crate::{FakeWorld, Rng, fnv1a};

pub struct FakeImageModel {
    world: FakeWorld,
    loaded: bool,
    fail_on_shot: Option<u32>,
}

impl FakeImageModel {
    pub fn new(world: &FakeWorld, fail_on_shot: Option<u32>) -> Self {
        Self {
            world: world.clone(),
            loaded: false,
            fail_on_shot,
        }
    }
}

impl Model for FakeImageModel {
    fn name(&self) -> String {
        "fake image model 1".into()
    }

    fn load(&mut self) -> Result<(), PortError> {
        self.loaded = true;
        self.world.loaded("image");
        Ok(())
    }

    fn unload(&mut self) {
        self.loaded = false;
        self.world.unloaded("image");
    }
}

fn sky(time: TimeOfDay) -> [u8; 3] {
    match time {
        TimeOfDay::Dawn => [246, 182, 150],
        TimeOfDay::Morning => [150, 200, 240],
        TimeOfDay::Noon => [118, 178, 250],
        TimeOfDay::Afternoon => [140, 190, 232],
        TimeOfDay::Evening => [240, 150, 90],
        TimeOfDay::Night => [22, 30, 72],
    }
}

fn from_hash(h: u64, lo: u8) -> [u8; 3] {
    let span = 255 - lo;
    [
        lo + (h % u64::from(span)) as u8,
        lo + ((h >> 8) % u64::from(span)) as u8,
        lo + ((h >> 16) % u64::from(span)) as u8,
    ]
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let f = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t) as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

impl ImageModel for FakeImageModel {
    fn paint(&mut self, req: &PaintRequest) -> Result<Image, PortError> {
        if !self.loaded {
            return Err(PortError::new("image model used before loading"));
        }
        let n = req.shot.shot;
        self.world.call(format!("image.paint {n}"));
        if self.fail_on_shot == Some(n) {
            self.fail_on_shot = None;
            return Err(PortError::new(format!(
                "fake crash while painting shot {n}"
            )));
        }
        let (w, h) = (req.width, req.height);
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        let top = sky(req.shot.time);
        let horizon_color = mix(top, [255, 255, 255], 0.35);
        let mut ground = from_hash(fnv1a(0, req.set.id.as_bytes()), 40);
        ground = mix(ground, [60, 50, 30], 0.4);
        let gloom = match req.shot.weather {
            Weather::Clear | Weather::Wind => 0.0,
            Weather::Cloudy => 0.3,
            Weather::Fog => 0.5,
            Weather::Rain => 0.4,
            Weather::Storm => 0.55,
        };
        let horizon = h * 55 / 100;
        let mut rng = Rng::new(req.seed);
        for y in 0..h {
            let color = if y < horizon {
                mix(top, horizon_color, y as f32 / horizon as f32)
            } else {
                mix(
                    ground,
                    [20, 20, 20],
                    (y - horizon) as f32 / (h - horizon) as f32 * 0.5,
                )
            };
            let color = mix(color, [128, 128, 135], gloom);
            for x in 0..w {
                let i = ((y * w + x) * 3) as usize;
                let noise = rng.below(9) as i16 - 4;
                for c in 0..3 {
                    rgb[i + c] = (i16::from(color[c]) + noise).clamp(0, 255) as u8;
                }
            }
        }
        // One block figure per character, standing on the ground.
        for (cast, ch) in req.shot.cast.iter().zip(&req.cast) {
            let cx = match cast.from {
                StagePosition::Left => w / 4,
                StagePosition::Center => w / 2,
                StagePosition::Right => w * 3 / 4,
            };
            let body = from_hash(fnv1a(1, ch.id.as_bytes()), 30);
            let fw = (w / 14).max(2);
            let fh = (h * 3 / 10).max(4);
            let feet = h * 82 / 100;
            let head = (fw * 2 / 3).max(1);
            fill(
                &mut rgb,
                w,
                h,
                cx.saturating_sub(fw / 2),
                feet - fh,
                fw,
                fh,
                body,
            );
            fill(
                &mut rgb,
                w,
                h,
                cx.saturating_sub(head / 2),
                (feet - fh).saturating_sub(head),
                head,
                head,
                [222, 184, 135],
            );
        }
        Ok(Image {
            width: w,
            height: h,
            rgb,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn fill(rgb: &mut [u8], w: u32, h: u32, x0: u32, y0: u32, fw: u32, fh: u32, c: [u8; 3]) {
    for y in y0..(y0 + fh).min(h) {
        for x in x0..(x0 + fw).min(w) {
            let i = ((y * w + x) * 3) as usize;
            rgb[i..i + 3].copy_from_slice(&c);
        }
    }
}

/// Depth: the sky is far, the ground gets nearer toward the bottom.
pub struct FakeDepthModel {
    world: FakeWorld,
    loaded: bool,
}

impl FakeDepthModel {
    pub fn new(world: &FakeWorld) -> Self {
        Self {
            world: world.clone(),
            loaded: false,
        }
    }
}

impl Model for FakeDepthModel {
    fn name(&self) -> String {
        "fake depth model 1".into()
    }

    fn load(&mut self) -> Result<(), PortError> {
        self.loaded = true;
        self.world.loaded("depth");
        Ok(())
    }

    fn unload(&mut self) {
        self.loaded = false;
        self.world.unloaded("depth");
    }
}

impl DepthModel for FakeDepthModel {
    fn estimate(&mut self, image: &Image) -> Result<DepthMap, PortError> {
        if !self.loaded {
            return Err(PortError::new("depth model used before loading"));
        }
        self.world.call("depth.estimate");
        let (w, h) = (image.width, image.height);
        let horizon = h * 55 / 100;
        let mut depth = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let d = if y < horizon {
                255
            } else {
                200 - ((y - horizon) * 200 / (h - horizon).max(1)) as u8
            };
            depth.extend(std::iter::repeat_n(d, w as usize));
        }
        Ok(DepthMap {
            width: w,
            height: h,
            depth,
        })
    }
}
