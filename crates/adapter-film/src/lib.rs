//! StoryFilm's film renderer. It turns one still picture and its shot
//! script entry into video frames:
//!
//! - a slow zoom or pan ([`camera`]),
//! - a cross-fade from the shot before (or from black for the first),
//! - the light of the time of day and weather: colour grade, sun glow,
//!   vignette, fog, rain, lightning, wind ([`look`], [`overlay`]),
//! - the caption, fading in and out,
//! - light film grain; small pictures are first enlarged sharply
//!   ([`upscale`]).
//!
//! It runs on the CPU, splits each frame across a few threads and reuses
//! its buffers: no allocation per frame. Same request, same frames.

pub mod camera;
pub mod framing;
pub mod grain;
pub mod look;
pub mod overlay;
mod rng;
mod shade;
pub mod upscale;

use storyfilm_application::media::{Frame, Image};
use storyfilm_application::{PortError, RenderRequest, Renderer};
use storyfilm_domain::Shot;

use grain::Grain;
use look::{FogField, Look, Rain};
use shade::{Mix, Pass, Tap};
use upscale::Upscaler;

/// Cross-fade from the shot before, at most this long.
pub const FADE_MS: u32 = 600;
/// The first shot fades in from black, at most this long.
pub const FADE_IN_MS: u32 = 500;
/// Caption fade in and out.
const CAPTION_IN_S: (f32, f32) = (0.2, 0.6);
const CAPTION_OUT_S: f32 = 0.35;
/// Darkest the caption shading gets, out of 256.
const CAPTION_SHADE: f32 = 80.0;

pub struct FilmRenderer {
    threads: usize,
    frame: Frame,
    /// The shot before's last frame, for the cross-fade.
    previous: Vec<u8>,
    taps: Vec<Tap>,
    fog: FogField,
    tables: [[u8; 256]; 3],
    shade_rows: Vec<u16>,
    grain: Option<Grain>,
    upscaler: Upscaler,
    /// This shot's and the shot before's pictures, enlarged when small.
    big: Image,
    big_before: Image,
}

impl Default for FilmRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FilmRenderer {
    /// Uses up to 4 threads: budget phones have 4 fast cores at most.
    pub fn new() -> Self {
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
        Self::with_threads(threads)
    }

    pub fn with_threads(threads: usize) -> Self {
        Self {
            threads: threads.max(1),
            frame: Frame::new(0, 0),
            previous: Vec::new(),
            taps: Vec::new(),
            fog: FogField::new(0, 0),
            tables: [[0; 256]; 3],
            shade_rows: Vec::new(),
            grain: Some(Grain::new()),
            upscaler: Upscaler::default(),
            big: empty_image(),
            big_before: empty_image(),
        }
    }

    /// No film grain: every frame of a still shot is the same (tests).
    pub fn without_grain(mut self) -> Self {
        self.grain = None;
        self
    }

    fn fit(&mut self, w: u32, h: u32) {
        if self.frame.width != w || self.frame.height != h {
            self.frame = Frame::new(w, h);
            self.previous = vec![0; (w * h * 3) as usize];
            self.taps = vec![Tap::default(); w as usize];
            self.fog = FogField::new(w, h);
            self.shade_rows = vec![256; h as usize];
        }
    }
}

fn empty_image() -> Image {
    Image {
        width: 0,
        height: 0,
        rgb: Vec::new(),
    }
}

/// `img`, or `img` enlarged into `big` when it is small for the frame.
fn sharp<'a>(img: &'a Image, big: &'a mut Image, up: &mut Upscaler, w: u32, h: u32) -> &'a Image {
    let k = upscale::factor(img.width, img.height, w, h);
    if k > 1.0 {
        up.run(img, k, big);
        big
    } else {
        img
    }
}

/// One shot's fixed settings, for drawing any of its frames.
struct ShotPlan<'a> {
    shot: &'a Shot,
    image: &'a Image,
    look: Look,
    seed: u64,
    duration_s: f32,
}

impl ShotPlan<'_> {
    fn sway(&self, s: f32) -> (f32, f32) {
        if self.look.grade.wind {
            ((s * 1.9).sin() * 0.004, (s * 1.3).cos() * 0.003)
        } else {
            (0.0, 0.0)
        }
    }

    fn flash(&self, s: f32) -> f32 {
        if self.look.grade.lightning {
            look::lightning(self.seed, self.duration_s, s)
        } else {
            0.0
        }
    }

    fn overlays(&self, rgb: &mut [u8], w: u32, h: u32, s: f32, strength: f32) {
        let g = &self.look.grade;
        match g.rain {
            Rain::None => {}
            Rain::Light => overlay::rain(rgb, w, h, false, self.seed, s, strength),
            Rain::Heavy => overlay::rain(rgb, w, h, true, self.seed, s, strength),
        }
        if g.wind {
            overlay::wind(rgb, w, h, self.seed, s, strength);
        }
    }
}

impl FilmRenderer {
    /// Shades one frame of `plan` at camera time `t` (0 to 1) and `s`
    /// seconds into `out`.
    #[allow(clippy::too_many_arguments)]
    fn shade(
        threads: usize,
        plan: &ShotPlan<'_>,
        t: f32,
        s: f32,
        (w, h): (u32, u32),
        taps: &mut [Tap],
        fog: &mut FogField,
        tables: &mut [[u8; 256]; 3],
        mix: Mix<'_>,
        shade_rows: Option<&[u16]>,
        grain: Option<(&Grain, (u32, u32))>,
        out: &mut [u8],
    ) {
        let img = plan.image;
        let window = camera::window(
            (img.width, img.height),
            (w, h),
            plan.shot.camera.movement,
            plan.shot.camera.framing,
            plan.shot.camera.focus,
            t,
            plan.sway(s),
        );
        shade::columns(taps, &window, img.width, fog.cell);
        plan.look.tables(plan.flash(s), tables);
        let g = &plan.look.grade;
        let fog = if g.fog.density > 0.0 {
            fog.update(&g.fog, h, plan.seed, s);
            Some((&*fog, g.fog.color))
        } else {
            None
        };
        let pass = Pass {
            img: &img.rgb,
            img_w: img.width,
            img_h: img.height,
            window,
            width: w,
            height: h,
            taps,
            look: &plan.look,
            tables,
            fog,
            mix,
            shade_rows,
            grain,
        };
        shade::run(&pass, out, threads);
    }
}

/// Caption strength (0 to 1) at `s` seconds into a `duration_s` shot.
pub fn caption_alpha(s: f32, duration_s: f32) -> f32 {
    let (start, full) = (
        CAPTION_IN_S.0.min(duration_s * 0.15),
        CAPTION_IN_S.1.min(duration_s * 0.3),
    );
    let fade_in = ((s - start) / (full - start).max(0.01)).clamp(0.0, 1.0);
    let fade_out = ((duration_s - s) / CAPTION_OUT_S.min(duration_s * 0.2)).clamp(0.0, 1.0);
    fade_in.min(fade_out)
}

fn check(req: &RenderRequest<'_>) -> Result<(), PortError> {
    let img = req.image;
    if img.width == 0 || img.height == 0 || img.rgb.len() != (img.width * img.height * 3) as usize {
        return Err(PortError::new(format!(
            "shot {}: the picture is damaged",
            req.shot.shot
        )));
    }
    if let Some(p) = &req.previous {
        let img = p.image;
        if img.width == 0
            || img.height == 0
            || img.rgb.len() != (img.width * img.height * 3) as usize
        {
            return Err(PortError::new("the picture before is damaged"));
        }
    }
    if let Some(c) = req.caption
        && c.rgba.len() != (c.width * c.height * 4) as usize
    {
        return Err(PortError::new("the caption picture is damaged"));
    }
    let v = req.video;
    if v.width < 2 || v.height < 2 || v.fps == 0 {
        return Err(PortError::new("video size is not valid"));
    }
    Ok(())
}

impl Renderer for FilmRenderer {
    fn render_shot(
        &mut self,
        req: &RenderRequest<'_>,
        sink: &mut dyn FnMut(&Frame) -> Result<(), PortError>,
    ) -> Result<u32, PortError> {
        check(req)?;
        let (w, h) = (req.video.width, req.video.height);
        self.fit(w, h);
        let fps = req.video.fps as f32;
        let total = req.video.frames_for(req.duration_ms);
        let image = sharp(req.image, &mut self.big, &mut self.upscaler, w, h);
        let plan = ShotPlan {
            shot: req.shot,
            image,
            look: Look::new(req.shot.time, req.shot.weather, w, h),
            seed: req.seed,
            duration_s: req.duration_ms as f32 / 1000.0,
        };

        // The shot before, frozen on its last frame, to fade from.
        let big_before = &mut self.big_before;
        let upscaler = &mut self.upscaler;
        let before = req.previous.map(|p| {
            let frames = req.video.frames_for(p.duration_ms);
            let plan = ShotPlan {
                shot: p.shot,
                image: sharp(p.image, big_before, upscaler, w, h),
                look: Look::new(p.shot.time, p.shot.weather, w, h),
                seed: p.seed,
                duration_s: p.duration_ms as f32 / 1000.0,
            };
            (plan, frames.saturating_sub(1) as f32 / fps)
        });
        if let Some((prev, end_s)) = &before {
            Self::shade(
                self.threads,
                prev,
                1.0,
                *end_s,
                (w, h),
                &mut self.taps,
                &mut self.fog,
                &mut self.tables,
                Mix::None,
                None,
                None,
                &mut self.previous,
            );
        }
        let fade_s = match before {
            Some(_) => (FADE_MS as f32 / 1000.0).min(plan.duration_s / 3.0),
            None => (FADE_IN_MS as f32 / 1000.0).min(plan.duration_s / 4.0),
        };
        // The caption is gone by the last frame.
        let last_s = total.saturating_sub(1) as f32 / fps;
        let caption_top = req
            .caption
            .map(|c| overlay::caption_top(h, c.height) as f32);

        for index in 0..total {
            let s = index as f32 / fps;
            let t = if total > 1 {
                index as f32 / (total - 1) as f32
            } else {
                0.0
            };
            let a = if s < fade_s {
                camera::ease(s / fade_s)
            } else {
                1.0
            };
            let a256 = (a * 256.0) as u32;
            let mix = match (&before, a256 < 256) {
                (_, false) => Mix::None,
                (Some(_), true) => Mix::Previous(&self.previous, a256),
                (None, true) => Mix::Black(a256),
            };
            let cap_a = req.caption.map_or(0.0, |_| caption_alpha(s, last_s));
            let shade_rows = match caption_top {
                Some(top) if cap_a > 0.0 => {
                    let cap_h = h as f32 - top;
                    let from = top - cap_h * 0.8;
                    let full = top + cap_h * 0.4;
                    for (y, r) in self.shade_rows.iter_mut().enumerate() {
                        let k = ((y as f32 - from) / (full - from)).clamp(0.0, 1.0);
                        *r = (256.0 - CAPTION_SHADE * k * k * cap_a) as u16;
                    }
                    Some(self.shade_rows.as_slice())
                }
                _ => None,
            };
            Self::shade(
                self.threads,
                &plan,
                t,
                s,
                (w, h),
                &mut self.taps,
                &mut self.fog,
                &mut self.tables,
                mix,
                shade_rows,
                self.grain
                    .as_ref()
                    .map(|g| (g, Grain::offset(req.seed, index))),
                &mut self.frame.rgb,
            );
            if let Some((prev, end_s)) = &before
                && a < 1.0
            {
                prev.overlays(&mut self.frame.rgb, w, h, end_s + s, 1.0 - a);
            }
            plan.overlays(&mut self.frame.rgb, w, h, s, a);
            if let Some(cap) = req.caption {
                overlay::caption(&mut self.frame.rgb, w, h, cap, cap_a);
            }
            self.frame.index = index;
            sink(&self.frame)?;
        }
        Ok(total)
    }
}
