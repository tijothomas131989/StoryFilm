//! The real picture model (stable-diffusion.cpp) behind the film job's
//! [`ImageModel`] port.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use storyfilm_application::StopSignal;
use storyfilm_application::media::Image;
use storyfilm_application::ports::{ImageModel, Model, PaintRequest, PortError};
use storyfilm_domain::models::PictureSetup;
use storyfilm_domain::shotscript::{Framing, Pose, Weather};

use crate::image::{self, ImageEngine, ImageOptions, ImageStage};

/// Model files on the phone for one [`PictureSetup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureFiles {
    pub diffusion: PathBuf,
    pub llm: Option<PathBuf>,
    pub vae: Option<PathBuf>,
    pub lora: Option<PathBuf>,
}

/// One picture, for the speed test report.
#[derive(Clone, Debug)]
pub struct PaintRecord {
    pub shot: u32,
    pub prompt: String,
    /// From the call to the first finished step: loading the model (first
    /// picture only) and reading the prompt.
    pub first_step_ms: u64,
    pub total_ms: u64,
    pub steps: u32,
}

#[derive(Clone, Debug, Default)]
pub struct PaintLog {
    pub pictures: Vec<PaintRecord>,
}

/// Called with what the engine is doing, done and total (steps while
/// painting, tensors while loading).
pub type StepProgress = Box<dyn FnMut(ImageStage, u32, u32) + Send>;

pub struct SdImageModel {
    label: String,
    setup: PictureSetup,
    files: PictureFiles,
    threads: u32,
    stop: StopSignal,
    engine: Option<ImageEngine>,
    log: Arc<Mutex<PaintLog>>,
    progress: Option<StepProgress>,
    low_memory: bool,
}

const STYLE: &str = "photorealistic cinematic film still, natural light, sharp focus, 35mm photo";
const NEGATIVE: &str = "cartoon, anime, drawing, painting, illustration, text, letters, watermark, \
                        logo, blurry, lowres, deformed, extra fingers, extra limbs";

fn pose_words(p: Pose) -> &'static str {
    match p {
        Pose::Stand => "standing",
        Pose::Walk => "walking",
        Pose::Run => "running",
        Pose::Sit => "sitting",
        Pose::Talk => "talking",
        Pose::Point => "pointing",
        Pose::Look => "looking ahead",
        Pose::Wave => "waving",
        Pose::Kneel => "kneeling",
        Pose::Sleep => "sleeping",
    }
}

fn framing_words(f: Framing) -> &'static str {
    match f {
        Framing::Wide => "wide shot",
        Framing::Medium => "medium shot",
        Framing::Close => "close-up",
    }
}

fn weather_words(w: Weather) -> &'static str {
    match w {
        Weather::Clear => "clear sky",
        Weather::Cloudy => "cloudy sky",
        Weather::Rain => "raining",
        Weather::Storm => "stormy dark sky",
        Weather::Fog => "foggy",
        Weather::Wind => "windy",
    }
}

/// The English picture prompt for one shot, built from the bible's looks
/// and the shot's fixed words.
pub fn picture_prompt(r: &PaintRequest) -> String {
    let mut p = format!(
        "{}, {}, {}. {}.",
        framing_words(r.shot.camera.framing),
        r.shot.time.word(),
        weather_words(r.shot.weather),
        r.set.look.trim().trim_end_matches('.')
    );
    for (who, c) in r.cast.iter().zip(&r.shot.cast) {
        p.push_str(&format!(
            " {}, {}, {} expression, on the {}.",
            who.look.trim().trim_end_matches('.'),
            pose_words(c.pose),
            c.mood.word(),
            c.from.word()
        ));
    }
    p.push(' ');
    p.push_str(STYLE);
    p
}

impl SdImageModel {
    pub fn new(
        label: impl Into<String>,
        setup: PictureSetup,
        files: PictureFiles,
        threads: u32,
        stop: StopSignal,
    ) -> Self {
        Self {
            label: label.into(),
            setup,
            files,
            threads,
            stop,
            engine: None,
            log: Arc::default(),
            progress: None,
            low_memory: false,
        }
    }

    /// Flash attention and a tiled picture decoder: about half the
    /// memory (4.2 to 2.4 GB peak for Realistic Vision at 768×448 on the
    /// build machine), same picture quality.
    pub fn with_low_memory(mut self) -> Self {
        self.low_memory = true;
        self
    }

    pub fn with_progress(mut self, progress: StepProgress) -> Self {
        self.progress = Some(progress);
        self
    }

    /// The stop button of the job using the model now.
    pub fn set_stop(&mut self, stop: StopSignal) {
        self.stop = stop;
    }

    /// Replaces the progress reporter (a model kept in memory is reused
    /// by the next job, which reports to its own screen).
    pub fn set_progress(&mut self, progress: Option<StepProgress>) {
        self.progress = progress;
    }

    pub fn log(&self) -> Arc<Mutex<PaintLog>> {
        self.log.clone()
    }

    /// How picked model files were opened, once loaded.
    pub fn fd_counts(&self) -> Option<crate::FdCounts> {
        self.engine.as_ref().map(ImageEngine::fd_counts)
    }

    /// Loads every weight now, by painting a tiny picture in one step, so
    /// the next real picture starts at once. Not kept in the log.
    pub fn warm_up(&mut self) -> Result<(), PortError> {
        self.load()?;
        let steps = self.setup.steps;
        self.setup.steps = 1;
        let done = self.generate("a photo".into(), NEGATIVE, (64, 64), 1, 0);
        self.setup.steps = steps;
        if let Ok(mut log) = self.log.lock() {
            log.pictures.pop();
        }
        done.map(|_| ())
    }

    fn context_options(&self) -> ImageOptions {
        let path = |p: &PathBuf| p.to_string_lossy().into_owned();
        let key = if self.setup.single_file {
            "model_path"
        } else {
            "diffusion_model_path"
        };
        let mut o = ImageOptions::new()
            .text(key, &path(&self.files.diffusion))
            .int("n_threads", i64::from(self.threads.max(1)))
            // Read weights straight from the file: less memory in use.
            .flag("enable_mmap", true);
        if self.low_memory {
            o = o.flag("flash_attn", true);
        }
        if let Some(p) = &self.files.llm {
            o = o.text("llm_path", &path(p));
        }
        if let Some(p) = &self.files.vae {
            o = o.text("vae_path", &path(p));
        }
        o
    }
}

impl Model for SdImageModel {
    fn name(&self) -> String {
        format!(
            "{} ({})",
            self.label,
            image::version().unwrap_or_else(|e| e.0)
        )
    }

    /// Sets up the engine. The weights load on the first picture.
    fn load(&mut self) -> Result<(), PortError> {
        if self.engine.is_none() {
            let engine = ImageEngine::create(&self.context_options())
                .map_err(|e| PortError::new(format!("could not set up {}: {e}", self.label)))?;
            self.engine = Some(engine);
        }
        Ok(())
    }

    fn unload(&mut self) {
        self.engine = None;
    }
}

/// Words added to a description typed by the person: Realistic Vision
/// gives its most natural, photo-like pictures with these.
const DESCRIPTION_STYLE: &str =
    "natural light, 35mm photograph, film grain, highly detailed, sharp focus";
const DESCRIPTION_NEGATIVE: &str = "cartoon, anime, drawing, painting, illustration, 3d render, \
                                    cgi, video game, text, letters, watermark, logo, frame, \
                                    blurry, lowres, oversaturated, deformed, extra fingers, \
                                    extra limbs";

/// Longest description, in characters. The picture model reads about 75
/// words; more would be cut off silently.
pub const MAX_DESCRIPTION: usize = 400;

/// The picture prompt for a scene described in English by the person.
pub fn description_prompt(description: &str) -> String {
    let d = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let d = d.trim_end_matches(['.', ',', ';', ' ']);
    format!("RAW photo, {d}, {DESCRIPTION_STYLE}")
}

impl SdImageModel {
    /// Paints `prompt` as it is. `shot` is only for the log.
    fn generate(
        &mut self,
        prompt: String,
        negative: &str,
        (width, height): (u32, u32),
        seed: u64,
        shot: u32,
    ) -> Result<Image, PortError> {
        let engine = self
            .engine
            .as_mut()
            .ok_or_else(|| PortError::new("the picture model is not loaded"))?;
        let mut o = ImageOptions::new()
            .text("prompt", &prompt)
            .int("width", i64::from(width))
            .int("height", i64::from(height))
            .int("seed", (seed & 0x7fff_ffff) as i64)
            .int("sample.steps", i64::from(self.setup.steps))
            .text("sample.method", self.setup.sampler)
            .number("sample.guidance.txt_cfg", f64::from(self.setup.cfg));
        if self.setup.cfg > 1.0 {
            o = o.text("negative_prompt", negative);
        }
        if self.low_memory {
            o = o.flag("vae_tiling.enabled", true);
        }
        if let Some(lora) = &self.files.lora {
            o = o.lora(&lora.to_string_lossy(), 1.0);
        }

        let started = Instant::now();
        let mut first_step_ms = 0u64;
        let mut steps = 0u32;
        let stop = self.stop.clone();
        let progress = &mut self.progress;
        let mut on_progress = |stage: ImageStage, done: u32, total: u32| {
            if stage == ImageStage::Sampling {
                if first_step_ms == 0 && done > 0 {
                    first_step_ms = started.elapsed().as_millis() as u64;
                }
                steps = total;
            }
            if let Some(p) = progress.as_mut() {
                p(stage, done, total);
            }
            !stop.is_requested()
        };
        let picture = engine
            .generate(&o, width, height, &mut on_progress)
            .map_err(|e| PortError::new(format!("the picture model failed: {e}")))?
            .ok_or_else(|| PortError::new("stopped"))?;
        let total_ms = started.elapsed().as_millis() as u64;
        if let Ok(mut log) = self.log.lock() {
            log.pictures.push(PaintRecord {
                shot,
                prompt,
                first_step_ms,
                total_ms,
                steps,
            });
        }
        Ok(Image {
            width: picture.width,
            height: picture.height,
            rgb: picture.rgb,
        })
    }

    /// Paints a scene the person described in English. The log's last
    /// record holds the prompt and times.
    pub fn paint_description(
        &mut self,
        description: &str,
        width: u32,
        height: u32,
        seed: u64,
    ) -> Result<Image, PortError> {
        self.generate(
            description_prompt(description),
            DESCRIPTION_NEGATIVE,
            (width, height),
            seed,
            0,
        )
    }
}

impl ImageModel for SdImageModel {
    fn paint(&mut self, r: &PaintRequest) -> Result<Image, PortError> {
        self.generate(
            picture_prompt(r),
            NEGATIVE,
            (r.width, r.height),
            r.seed,
            r.shot.shot,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_become_photo_prompts() {
        assert_eq!(
            description_prompt("  A river at dusk,\n with a boat.  "),
            format!("RAW photo, A river at dusk, with a boat, {DESCRIPTION_STYLE}")
        );
    }
}
