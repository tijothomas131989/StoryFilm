//! Moving pictures with AnimateDiff, through stable-diffusion.cpp's DGL
//! scripts (the only way it runs AnimateDiff). One clip: an SD 1.5 picture
//! model (Realistic Vision) plus a motion module, optionally a camera
//! MotionLoRA on the motion module, and optionally the LCM LoRA on the
//! picture model for fewer steps.

use std::ffi::{c_char, c_void};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use libloading::Library;

use crate::ffi::{self, err_buffer, err_text};
use crate::image::{ImageStage, Progress, ProgressCb, report_progress};
use crate::{EngineError, FdCounts, IMAGE_LIBRARY, Result};

type DglRunFn = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *mut u8,
    usize,
    *mut i32,
    *mut i32,
    *mut i32,
    Option<ProgressCb>,
    *mut c_void,
    *mut c_char,
    usize,
) -> i32;

/// What to make.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPlan {
    /// The SD 1.5 picture model (text encoder, UNet and VAE in one file).
    pub weights: PathBuf,
    /// The AnimateDiff motion module.
    pub motion: PathBuf,
    /// A camera MotionLoRA for the motion module, and its strength.
    pub camera: Option<(PathBuf, f32)>,
    /// The LCM LoRA for the picture model: few steps, no negative prompt.
    pub lcm: Option<PathBuf>,
    pub prompt: String,
    pub negative: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub steps: u32,
    pub cfg: f32,
    pub seed: i64,
    /// Decode the pictures in tiles (less memory). Full decoder only.
    pub tiled_decode: bool,
    /// TAESD: a tiny decoder, much faster than the model's own.
    pub tiny_decoder: Option<PathBuf>,
}

/// The frames, one after another, each `width * height * 3` bytes.
pub struct Clip {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub rgb: Vec<u8>,
}

impl Clip {
    pub fn frame(&self, i: u32) -> &[u8] {
        let n = (self.width * self.height * 3) as usize;
        &self.rgb[i as usize * n..(i as usize + 1) * n]
    }
}

/// A string in a DGL script.
fn dgl_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' | '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn path_string(p: &Path) -> String {
    dgl_string(&p.to_string_lossy())
}

impl ClipPlan {
    /// The DGL script. Models load on the CPU; each is released after its
    /// last use (the text encoder before sampling, the UNet before decoding).
    pub fn script(&self) -> String {
        let w = path_string(&self.weights);
        let mut s = String::from("fn main() {\n");
        let _ = writeln!(
            s,
            "    unet0 = load_unet({w}, family = \"sd1\", params_backend = \"cpu\", flash_attn_mode = \"on\")"
        );
        let unet = if let Some(lcm) = &self.lcm {
            let _ = writeln!(
                s,
                "    unet1 = apply_loras(unet0, load_loras([{}]), weights = [1.0])",
                path_string(lcm)
            );
            "unet1"
        } else {
            "unet0"
        };
        let _ = writeln!(
            s,
            "    motion0 = animatediff::load({}, params_backend = \"cpu\", flash_attn_mode = \"on\")",
            path_string(&self.motion)
        );
        let motion = if let Some((lora, strength)) = &self.camera {
            let _ = writeln!(
                s,
                "    motion1 = apply_loras(motion0, load_loras([{}]), weights = [{strength:.2}])",
                path_string(lora)
            );
            "motion1"
        } else {
            "motion0"
        };
        let _ = writeln!(s, "    unet = animatediff::apply({unet}, {motion})");
        let _ = writeln!(
            s,
            "    text = load_text_encoder({w}, family = \"sd1\", params_backend = \"cpu\")"
        );
        match &self.tiny_decoder {
            Some(tae) => writeln!(
                s,
                "    vae = load_tae({}, family = \"sd1\", decode_only = true)",
                path_string(tae)
            ),
            None => writeln!(
                s,
                "    vae = load_vae({w}, family = \"sd1\", params_backend = \"cpu\")"
            ),
        }
        .ok();
        let _ = writeln!(
            s,
            "    base = tensor::zeros(latent_shape(vae, width = {}, height = {}, batch = {}))",
            self.width, self.height, self.frames
        );
        let _ = writeln!(s, "    rng = make_rng(\"cuda\", seed = {})", self.seed);
        let _ = writeln!(
            s,
            "    pos = predictor(unet, encode_prompt(text, {}), prediction = \"eps\")",
            dgl_string(&self.prompt)
        );
        let guided = if self.cfg > 1.0 {
            let _ = writeln!(
                s,
                "    neg = predictor(unet, encode_prompt(text, {}), prediction = \"eps\")",
                dgl_string(&self.negative)
            );
            let _ = writeln!(s, "    guided = cfg(pos, neg, scale = {:.2})", self.cfg);
            "guided"
        } else {
            "pos"
        };
        let method = if self.lcm.is_some() { "lcm" } else { "euler" };
        let _ = writeln!(
            s,
            "    sigmas = make_sigmas({guided}, latent = base, scheduler = \"discrete\", steps = {})",
            self.steps
        );
        let _ = writeln!(
            s,
            "    start = add_noise({guided}, base, tensor::randn_like(base, rng = rng), sigma = sigmas[0])"
        );
        let _ = writeln!(
            s,
            "    latent = sample(start, sigmas, predict = {guided}, method = \"{method}\", rng = rng)"
        );
        let tiling = if self.tiled_decode && self.tiny_decoder.is_none() {
            ", tiling = tiling(tile_size_w = 32, tile_size_h = 32)"
        } else {
            ""
        };
        let _ = writeln!(
            s,
            "    video = vae_decode(vae, unet_to_vae_latents(vae, latent){tiling})"
        );
        s.push_str("    return {frames = video}\n}\n");
        s
    }
}

type DglCheckFn = unsafe extern "C" fn(*const c_char, *mut c_char, usize) -> i32;

/// Checks a DGL script's syntax and types without loading any model.
pub fn check_script(script: &str) -> Result<()> {
    let lib = ffi::open(IMAGE_LIBRARY)?;
    let check: DglCheckFn = ffi::symbol(&lib, b"sf_image_dgl_check\0")?;
    let s = ffi::c_string("script", script)?;
    let mut err = err_buffer();
    // SAFETY: a valid C string and an error buffer of the stated length.
    let code = unsafe { check(s.as_ptr(), err.as_mut_ptr(), err.len()) };
    if code != 0 {
        return Err(EngineError(err_text(&err)));
    }
    Ok(())
}

/// Runs DGL scripts through `libsf_image.so`.
pub struct DglEngine {
    run: DglRunFn,
    lib: Library,
    /// More "key=value" context settings (see `sd_dgl_ctx_set`).
    extra: String,
}

impl DglEngine {
    pub fn open() -> Result<Self> {
        let lib = ffi::open(IMAGE_LIBRARY)?;
        let run: DglRunFn = ffi::symbol(&lib, b"sf_image_dgl_run\0")?;
        Ok(Self {
            run,
            lib,
            extra: String::new(),
        })
    }

    /// How picked model files were opened (see [`FdCounts`]).
    pub fn fd_counts(&self) -> FdCounts {
        FdCounts::read(&self.lib, "sf_image")
    }

    /// Adds context settings, one "key=value" a line.
    pub fn with_settings(mut self, lines: &str) -> Self {
        self.extra.push_str(lines);
        if !self.extra.ends_with('\n') {
            self.extra.push('\n');
        }
        self
    }

    /// Makes the clip. `on_progress(stage, done, total)` runs as the work
    /// moves on; return false to stop (then the result is `Ok(None)`).
    pub fn make(
        &self,
        plan: &ClipPlan,
        threads: u32,
        on_progress: &mut dyn FnMut(ImageStage, u32, u32) -> bool,
    ) -> Result<Option<Clip>> {
        let max = (plan.width, plan.height, plan.frames);
        self.run_script(&plan.script(), max, threads, on_progress)
    }

    /// Runs any DGL script whose main() returns `{frames = video}`, of at
    /// most `max` (width, height, frames).
    pub fn run_script(
        &self,
        script: &str,
        max: (u32, u32, u32),
        threads: u32,
        on_progress: &mut dyn FnMut(ImageStage, u32, u32) -> bool,
    ) -> Result<Option<Clip>> {
        let script = ffi::c_string("script", script)?;
        let settings = ffi::c_string(
            "settings",
            &format!(
                "n_threads={}\nenable_mmap=true\nbatched_cfg=false\nlog_execution_time=false\n{}",
                threads.max(1),
                self.extra
            ),
        )?;
        let cap = (max.0 as usize) * (max.1 as usize) * 3 * (max.2 as usize);
        let mut rgb = vec![0u8; cap];
        let (mut w, mut h, mut f) = (0i32, 0i32, 0i32);
        let mut progress = Progress { on_progress };
        let mut err = err_buffer();
        // SAFETY: valid C strings; the buffer holds `cap` bytes; `progress`
        // outlives the call.
        let code = unsafe {
            (self.run)(
                script.as_ptr(),
                settings.as_ptr(),
                rgb.as_mut_ptr(),
                cap,
                &raw mut w,
                &raw mut h,
                &raw mut f,
                Some(report_progress),
                std::ptr::from_mut(&mut progress).cast(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        match code {
            0 => {
                let (width, height, frames) = (w.max(0) as u32, h.max(0) as u32, f.max(0) as u32);
                rgb.truncate((width * height * 3 * frames) as usize);
                Ok(Some(Clip {
                    width,
                    height,
                    frames,
                    rgb,
                }))
            }
            1 => Ok(None),
            _ => Err(EngineError(err_text(&err))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> ClipPlan {
        ClipPlan {
            weights: "/m/rv.gguf".into(),
            motion: "/proc/self/fd/7".into(),
            camera: None,
            lcm: None,
            prompt: "a \"kite\"\nover a river".into(),
            negative: "blurry".into(),
            width: 384,
            height: 384,
            frames: 16,
            steps: 20,
            cfg: 8.0,
            seed: 42,
            tiled_decode: true,
            tiny_decoder: None,
        }
    }

    #[test]
    fn reference_script() {
        let s = plan().script();
        assert!(
            s.contains("encode_prompt(text, \"a \\\"kite\\\" over a river\")"),
            "{s}"
        );
        assert!(s.contains("animatediff::load(\"/proc/self/fd/7\""), "{s}");
        assert!(s.contains("guided = cfg(pos, neg, scale = 8.00)"), "{s}");
        assert!(s.contains("method = \"euler\""), "{s}");
        assert!(s.contains("batch = 16"), "{s}");
        assert!(s.contains("tiling = tiling("), "{s}");
        assert!(!s.contains("motion1"), "{s}");
    }

    #[test]
    fn camera_and_lcm() {
        let mut p = plan();
        p.camera = Some(("/m/zoom.ckpt".into(), 0.8));
        p.lcm = Some("/m/lcm.safetensors".into());
        p.cfg = 1.0;
        p.steps = 6;
        let s = p.script();
        assert!(
            s.contains(
                "motion1 = apply_loras(motion0, load_loras([\"/m/zoom.ckpt\"]), weights = [0.80])"
            ),
            "{s}"
        );
        assert!(
            s.contains("unet = animatediff::apply(unet1, motion1)"),
            "{s}"
        );
        assert!(!s.contains("neg ="), "{s}");
        assert!(s.contains("predict = pos, method = \"lcm\""), "{s}");
    }

    #[test]
    fn tiny_decoder() {
        let mut p = plan();
        p.tiny_decoder = Some("/m/taesd.safetensors".into());
        let s = p.script();
        assert!(
            s.contains(
                "vae = load_tae(\"/m/taesd.safetensors\", family = \"sd1\", decode_only = true)"
            ),
            "{s}"
        );
        // Tiles are only for the full decoder.
        assert!(!s.contains("tiling"), "{s}");
    }
}
