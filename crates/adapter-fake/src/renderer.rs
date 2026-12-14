//! A fake renderer: real camera moves (push, pull, pan, tilt, drift) over
//! the still picture, a little depth parallax and rain streaks. Simple, but
//! it really draws every frame, so timing and frame counts are honest.

use storyfilm_application::media::Frame;
use storyfilm_application::{PortError, RenderRequest, Renderer, StopSignal};
use storyfilm_domain::{CameraMove, Framing, Weather};

use crate::{FakeWorld, Rng};

pub struct FakeRenderer {
    world: FakeWorld,
    stop_at: Option<(u32, u32, StopSignal)>,
    /// Reused for every frame: no allocation per frame.
    frame: Frame,
    xmap: Vec<u32>,
}

impl FakeRenderer {
    pub fn new(world: &FakeWorld, stop_at: Option<(u32, u32, StopSignal)>) -> Self {
        Self {
            world: world.clone(),
            stop_at,
            frame: Frame::new(0, 0),
            xmap: Vec::new(),
        }
    }
}

/// Visible part of the picture (`scale`, 1 = all) and its centre, at time
/// `t` from 0 to 1.
fn camera(movement: CameraMove, framing: Framing, t: f32) -> (f32, f32, f32) {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let (scale, cx, cy) = match movement {
        CameraMove::Still => (0.92, 0.5, 0.5),
        CameraMove::SlowPush => (lerp(0.95, 0.80), 0.5, 0.5),
        CameraMove::SlowPull => (lerp(0.80, 0.95), 0.5, 0.5),
        CameraMove::PanLeft => (0.85, lerp(0.58, 0.42), 0.5),
        CameraMove::PanRight => (0.85, lerp(0.42, 0.58), 0.5),
        CameraMove::TiltUp => (0.85, 0.5, lerp(0.58, 0.42)),
        CameraMove::TiltDown => (0.85, 0.5, lerp(0.42, 0.58)),
        CameraMove::Drift => (0.9, lerp(0.47, 0.53), lerp(0.52, 0.48)),
    };
    let zoom = match framing {
        Framing::Wide => 1.0,
        Framing::Medium => 0.85,
        Framing::Close => 0.7,
    };
    (scale * zoom, cx, cy)
}

impl Renderer for FakeRenderer {
    fn render_shot(
        &mut self,
        req: &RenderRequest<'_>,
        sink: &mut dyn FnMut(&Frame) -> Result<(), PortError>,
    ) -> Result<u32, PortError> {
        let n_shot = req.shot.shot;
        self.world.call(format!("render.shot {n_shot}"));
        let (w, h) = (req.video.width, req.video.height);
        let img = req.image;
        if img.width == 0 || img.height == 0 {
            return Err(PortError::new("empty picture"));
        }
        if self.frame.width != w || self.frame.height != h {
            self.frame = Frame::new(w, h);
            self.xmap = vec![0; w as usize];
        }
        let total = req.video.frames_for(req.duration_ms);
        let rainy = matches!(req.shot.weather, Weather::Rain | Weather::Storm);
        let pan_dir = match req.shot.camera.movement {
            CameraMove::PanLeft => -1.0,
            CameraMove::PanRight => 1.0,
            _ => 0.0,
        };
        for index in 0..total {
            if let Some((shot, at, stop)) = &self.stop_at
                && *shot == n_shot
                && *at == index
            {
                stop.request();
            }
            let t = if total > 1 {
                index as f32 / (total - 1) as f32
            } else {
                0.0
            };
            let (scale, cx, cy) = camera(req.shot.camera.movement, req.shot.camera.framing, t);
            let win_w = img.width as f32 * scale;
            let win_h = img.height as f32 * scale;
            let left = (cx * img.width as f32 - win_w / 2.0).clamp(0.0, img.width as f32 - win_w);
            let top = (cy * img.height as f32 - win_h / 2.0).clamp(0.0, img.height as f32 - win_h);
            for (x, sx) in self.xmap.iter_mut().enumerate() {
                *sx = ((left + x as f32 * win_w / w as f32) as u32).min(img.width - 1);
            }
            // Near things slide a little further than far things.
            let parallax = pan_dir * (t - 0.5) * img.width as f32 * 0.02;
            let out = &mut self.frame.rgb;
            for y in 0..h {
                let sy = ((top + y as f32 * win_h / h as f32) as u32).min(img.height - 1);
                let row = (sy * img.width) as usize;
                // The depth map may be smaller than the picture (a flat
                // 1×1 map for picked pictures): scale the row.
                let d = req.depth;
                let dy = (u64::from(sy) * u64::from(d.height) / u64::from(img.height)) as usize;
                let near = 1.0 - f32::from(d.depth[dy * d.width as usize]) / 255.0;
                let shift = (parallax * near) as i64;
                let out_row =
                    &mut out[y as usize * w as usize * 3..(y as usize + 1) * w as usize * 3];
                for (px, &mx) in out_row.as_chunks_mut::<3>().0.iter_mut().zip(&self.xmap) {
                    let sx = (i64::from(mx) + shift).clamp(0, i64::from(img.width) - 1);
                    let si = (row + sx as usize) * 3;
                    px.copy_from_slice(&img.rgb[si..si + 3]);
                }
            }
            if rainy {
                let mut rng = Rng::new(req.seed ^ u64::from(index));
                let len = (h / 12).max(2);
                for _ in 0..(w / 10).max(1) {
                    let x = rng.below(w);
                    let y0 = rng.below(h);
                    for y in y0..(y0 + len).min(h) {
                        let di = ((y * w + x) * 3) as usize;
                        for c in &mut out[di..di + 3] {
                            *c = c.saturating_add(70);
                        }
                    }
                }
            }
            self.frame.index = index;
            sink(&self.frame)?;
        }
        Ok(total)
    }
}
