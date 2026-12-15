//! The film job: runs every step in order, saves after each step (and after
//! each shot inside per-shot steps), and skips what an earlier run already
//! finished. Stopping is safe at any time; the next run carries on.
//!
//! Rules this runner keeps:
//! - At most one AI model is loaded at a time.
//! - Voice comes before pictures: shot lengths follow the narration.
//! - Model answers are checked strictly; a wrong answer is sent back with
//!   its problems, up to [`MAX_MODEL_ATTEMPTS`] times.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use storyfilm_domain::{
    Issue, MAX_FILM_MS, Project, SceneList, ScriptContext, Shot, ShotScript, Step, StoryBible,
    issues_to_text, parse_json,
};

use crate::media::{Audio, DepthMap, EncodedClip, Image};
use crate::ports::{
    Model, PaintRequest, PortError, Ports, PreviousShot, ProjectStore, RenderRequest, Role,
};
use crate::prompts;
use crate::stop::StopSignal;

/// How long a shot lasts: the script's length, or longer if its spoken
/// line (`audio_ms`) needs more time.
pub fn shot_length(shot: &Shot, audio_ms: u32) -> u32 {
    let needed = match shot.line {
        Some(_) => (audio_ms + LINE_PAD_MS).max(MIN_SHOT_MS),
        None => audio_ms.max(SILENT_SHOT_MS),
    };
    needed.max(shot.script_ms())
}

/// Captions use at most 86% of the frame width.
pub fn caption_width(frame_width: u32) -> u32 {
    frame_width * 86 / 100
}

/// Caption letter size: 4.6% of the frame height (33 px at 720p).
pub fn caption_font_px(frame_height: u32) -> u32 {
    (frame_height * 46 / 1000).max(8)
}

/// How many times a model may answer before the job gives up.
pub const MAX_MODEL_ATTEMPTS: u32 = 3;
/// Shortest shot with a spoken line.
pub const MIN_SHOT_MS: u32 = 2_000;
/// Shortest shot without a line (the script's "seconds" decides).
pub const SILENT_SHOT_MS: u32 = 1_500;
/// Quiet time added after each spoken line.
pub const LINE_PAD_MS: u32 = 600;
/// Sample rate for the silence of shots without a line.
pub const SILENCE_SAMPLE_RATE: u32 = 16_000;

/// What the job reports while it runs, for the screen and the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobEvent {
    Started(Step),
    /// Finished in an earlier run, so not done again.
    Skipped(Step),
    Progress {
        step: Step,
        done: u32,
        total: u32,
    },
    /// The model's answer was wrong; asking again with the problems.
    Retrying {
        step: Step,
        attempt: u32,
        problems: String,
    },
    Note {
        step: Step,
        text: String,
    },
    Finished {
        step: Step,
        note: String,
    },
    Stopped(Step),
    Failed {
        step: Step,
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobOutcome {
    Finished(FilmSummary),
    /// Stopped on request. Run again to carry on from `at`.
    Stopped {
        at: Step,
    },
}

/// Saved as `film.json` next to the film.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilmSummary {
    /// Store key of the film file.
    pub file: String,
    pub frames: u32,
    pub duration_ms: u32,
    pub shots: u32,
}

/// Saved as `timing.json` after narration: how long each shot lasts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timing {
    pub shot_ms: Vec<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("project \"{0}\" not found")]
    ProjectNotFound(String),
    #[error("{}: {source}", .step.label())]
    Port { step: Step, source: PortError },
    #[error("{}: the model's answer was still wrong after {attempts} tries:\n{}", .step.label(), issues_to_text(.issues))]
    BadModelOutput {
        step: Step,
        attempts: u32,
        issues: Vec<Issue>,
    },
    #[error("the chapter has no text")]
    EmptyText,
    #[error("the film would be {} s long; version 1 allows {} s. Use a shorter chapter.", .ms / 1000, MAX_FILM_MS / 1000)]
    TooLong { ms: u32 },
    #[error("{}: saved file {key} is missing or damaged: {reason}", .step.label())]
    Damaged {
        step: Step,
        key: String,
        reason: String,
    },
}

impl JobError {
    pub fn step(&self) -> Option<Step> {
        match self {
            JobError::Port { step, .. }
            | JobError::BadModelOutput { step, .. }
            | JobError::Damaged { step, .. } => Some(*step),
            JobError::EmptyText => Some(Step::ExtractText),
            JobError::TooLong { .. } => Some(Step::Narrate),
            JobError::ProjectNotFound(_) => None,
        }
    }
}

/// Store keys, in one place.
pub mod keys {
    pub const DEVICE: &str = "device.json";
    pub const TEXT: &str = "text.txt";
    pub const SCENES: &str = "scenes.json";
    pub const BIBLE: &str = "bible.json";
    pub const SHOT_SCRIPT: &str = "shotscript.json";
    pub const TIMING: &str = "timing.json";
    pub const FILM_SUMMARY: &str = "film.json";

    pub fn audio(shot: u32) -> String {
        format!("audio/{shot:03}.bin")
    }
    pub fn image(shot: u32) -> String {
        format!("image/{shot:03}.bin")
    }
    pub fn depth(shot: u32) -> String {
        format!("depth/{shot:03}.bin")
    }
    pub fn clip(shot: u32) -> String {
        format!("clips/{shot:03}.bin")
    }
    pub fn film(extension: &str) -> String {
        format!("film.{extension}")
    }
}

/// Runs (or resumes) the film job for one project.
pub fn run_job(
    project_id: &str,
    ports: &mut Ports,
    store: &mut dyn ProjectStore,
    stop: &StopSignal,
    on_event: &mut dyn FnMut(JobEvent),
) -> Result<JobOutcome, JobError> {
    let project = store
        .load_project(project_id)
        .map_err(|e| JobError::Port {
            step: Step::ProbeDevice,
            source: e,
        })?
        .ok_or_else(|| JobError::ProjectNotFound(project_id.to_string()))?;
    let mut runner = Runner {
        ports,
        store,
        stop,
        emit: on_event,
        project,
        loaded: None,
    };
    let result = runner.run_all();
    // Free model memory whatever happened.
    runner.unload_current();
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModelKind {
    Language,
    Voice,
    Image,
    Depth,
}

enum StepEnd {
    Done(String),
    Stopped,
}

struct Runner<'a> {
    ports: &'a mut Ports,
    store: &'a mut dyn ProjectStore,
    stop: &'a StopSignal,
    emit: &'a mut dyn FnMut(JobEvent),
    project: Project,
    loaded: Option<ModelKind>,
}

fn port(step: Step) -> impl Fn(PortError) -> JobError {
    move |source| JobError::Port { step, source }
}

impl Runner<'_> {
    fn run_all(&mut self) -> Result<JobOutcome, JobError> {
        for step in Step::ALL {
            if self.project.progress.is_done(step) {
                (self.emit)(JobEvent::Skipped(step));
                continue;
            }
            if self.stop.is_requested() {
                (self.emit)(JobEvent::Stopped(step));
                return Ok(JobOutcome::Stopped { at: step });
            }
            (self.emit)(JobEvent::Started(step));
            match self.run_step(step) {
                Ok(StepEnd::Done(note)) => {
                    self.project.progress.mark_done(step);
                    self.save_project(step)?;
                    (self.emit)(JobEvent::Finished { step, note });
                }
                Ok(StepEnd::Stopped) => {
                    (self.emit)(JobEvent::Stopped(step));
                    return Ok(JobOutcome::Stopped { at: step });
                }
                Err(e) => {
                    (self.emit)(JobEvent::Failed {
                        step,
                        message: e.to_string(),
                    });
                    return Err(e);
                }
            }
        }
        let summary: FilmSummary = self.load_json(Step::JoinVideo, keys::FILM_SUMMARY)?;
        Ok(JobOutcome::Finished(summary))
    }

    fn run_step(&mut self, step: Step) -> Result<StepEnd, JobError> {
        match step {
            Step::ProbeDevice => self.probe_device(),
            Step::ExtractText => self.extract_text(),
            Step::ReadScenes => self.read_scenes(),
            Step::BuildStoryBible => self.build_bible(),
            Step::DirectShots => self.direct_shots(),
            Step::Narrate => self.narrate(),
            Step::PaintImages => self.paint_images(),
            Step::EstimateDepth => self.estimate_depth(),
            Step::RenderClips => self.render_clips(),
            Step::JoinVideo => self.join_video(),
        }
    }

    // ---- helpers ---------------------------------------------------------

    fn note(&mut self, step: Step, text: impl Into<String>) {
        (self.emit)(JobEvent::Note {
            step,
            text: text.into(),
        });
    }

    fn save_project(&mut self, step: Step) -> Result<(), JobError> {
        self.store.save_project(&self.project).map_err(port(step))
    }

    fn put(&mut self, step: Step, key: &str, bytes: &[u8]) -> Result<(), JobError> {
        self.store
            .put(&self.project.id, key, bytes)
            .map_err(port(step))
    }

    fn put_json<T: Serialize>(&mut self, step: Step, key: &str, value: &T) -> Result<(), JobError> {
        let json = serde_json::to_vec_pretty(value).expect("our types always serialize");
        self.put(step, key, &json)
    }

    fn get(&self, step: Step, key: &str) -> Result<Vec<u8>, JobError> {
        self.store
            .get(&self.project.id, key)
            .map_err(port(step))?
            .ok_or_else(|| JobError::Damaged {
                step,
                key: key.to_string(),
                reason: "not found".into(),
            })
    }

    fn damaged(step: Step, key: &str, reason: impl ToString) -> JobError {
        JobError::Damaged {
            step,
            key: key.to_string(),
            reason: reason.to_string(),
        }
    }

    fn load_json<T: DeserializeOwned>(&self, step: Step, key: &str) -> Result<T, JobError> {
        let bytes = self.get(step, key)?;
        serde_json::from_slice(&bytes).map_err(|e| Self::damaged(step, key, e))
    }

    fn load_text(&self, step: Step) -> Result<String, JobError> {
        let bytes = self.get(step, keys::TEXT)?;
        String::from_utf8(bytes).map_err(|e| Self::damaged(step, keys::TEXT, e))
    }

    fn load_script(&self, step: Step) -> Result<ShotScript, JobError> {
        let bytes = self.get(step, keys::SHOT_SCRIPT)?;
        let text =
            std::str::from_utf8(&bytes).map_err(|e| Self::damaged(step, keys::SHOT_SCRIPT, e))?;
        ShotScript::parse_shape(text).map_err(|e| Self::damaged(step, keys::SHOT_SCRIPT, e))
    }

    fn load_media<T>(
        &self,
        step: Step,
        key: &str,
        read: fn(&[u8]) -> Result<T, PortError>,
    ) -> Result<T, JobError> {
        let bytes = self.get(step, key)?;
        read(&bytes).map_err(|e| Self::damaged(step, key, e))
    }

    fn model(&mut self, kind: ModelKind) -> &mut dyn Model {
        match kind {
            ModelKind::Language => &mut *self.ports.language,
            ModelKind::Voice => &mut *self.ports.voice,
            ModelKind::Image => &mut *self.ports.image,
            ModelKind::Depth => &mut *self.ports.depth,
        }
    }

    /// Loads `kind`, unloading any other model first.
    fn use_model(&mut self, step: Step, kind: ModelKind) -> Result<(), JobError> {
        if self.loaded == Some(kind) {
            return Ok(());
        }
        self.unload_current();
        let model = self.model(kind);
        model.load().map_err(port(step))?;
        let name = model.name();
        self.loaded = Some(kind);
        self.note(step, format!("loaded {name}"));
        Ok(())
    }

    fn unload_current(&mut self) {
        if let Some(kind) = self.loaded.take() {
            self.model(kind).unload();
        }
    }

    /// Asks the language model for JSON and checks it. A wrong answer is
    /// sent back with its problems.
    fn ask<T>(
        &mut self,
        step: Step,
        role: Role,
        input: Value,
        check: impl Fn(&str) -> Result<T, Vec<Issue>>,
    ) -> Result<T, JobError> {
        self.use_model(step, ModelKind::Language)?;
        let mut current_input = input.clone();
        for attempt in 1..=MAX_MODEL_ATTEMPTS {
            let prompt = prompts::build(role, &current_input);
            let answer = self
                .ports
                .language
                .generate(role, &prompt)
                .map_err(port(step))?;
            match check(prompts::extract_json(&answer)) {
                Ok(value) => return Ok(value),
                Err(issues) if attempt == MAX_MODEL_ATTEMPTS => {
                    return Err(JobError::BadModelOutput {
                        step,
                        attempts: attempt,
                        issues,
                    });
                }
                Err(issues) => {
                    (self.emit)(JobEvent::Retrying {
                        step,
                        attempt: attempt + 1,
                        problems: issues_to_text(&issues),
                    });
                    current_input = prompts::with_fix(&input, &answer, &issues);
                }
            }
        }
        unreachable!("the loop always returns")
    }

    /// Runs `work` for every shot not yet done in this step, saving after
    /// each one. Stops between shots when asked.
    fn per_shot(
        &mut self,
        step: Step,
        shots: &[Shot],
        mut work: impl FnMut(&mut Self, &Shot) -> Result<Option<()>, JobError>,
    ) -> Result<StepEnd, JobError> {
        let total = shots.len() as u32;
        let already = shots
            .iter()
            .filter(|s| self.project.progress.is_shot_done(step, s.shot))
            .count() as u32;
        if already > 0 {
            self.note(step, format!("{already} of {total} shots saved earlier"));
        }
        let mut done = already;
        for shot in shots {
            if self.project.progress.is_shot_done(step, shot.shot) {
                continue;
            }
            if self.stop.is_requested() {
                return Ok(StepEnd::Stopped);
            }
            if work(self, shot)?.is_none() {
                return Ok(StepEnd::Stopped);
            }
            self.project.progress.mark_shot_done(step, shot.shot);
            self.save_project(step)?;
            done += 1;
            (self.emit)(JobEvent::Progress { step, done, total });
        }
        Ok(StepEnd::Done(format!("{total} shots")))
    }

    // ---- steps -----------------------------------------------------------

    fn probe_device(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::ProbeDevice;
        let info = self.ports.probe.probe().map_err(port(step))?;
        self.put_json(step, keys::DEVICE, &info)?;
        Ok(StepEnd::Done(format!(
            "{}, {} cores, {} MB",
            info.model, info.cpu_cores, info.ram_mb
        )))
    }

    fn extract_text(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::ExtractText;
        let text = self
            .ports
            .text
            .extract(&self.project.source)
            .map_err(port(step))?;
        let text = text.trim();
        if text.is_empty() {
            return Err(JobError::EmptyText);
        }
        self.put(step, keys::TEXT, text.as_bytes())?;
        Ok(StepEnd::Done(format!(
            "{} characters",
            text.chars().count()
        )))
    }

    fn read_scenes(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::ReadScenes;
        let text = self.load_text(step)?;
        let input = json!({"language": self.project.language.code(), "text": text});
        let scenes: SceneList = self.ask(step, Role::Reader, input, |answer| {
            let list: SceneList = parse_json(answer).map_err(|i| vec![i])?;
            list.validate()?;
            Ok(list)
        })?;
        self.put_json(step, keys::SCENES, &scenes)?;
        Ok(StepEnd::Done(format!("{} scenes", scenes.scenes.len())))
    }

    fn build_bible(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::BuildStoryBible;
        let scenes: SceneList = self.load_json(step, keys::SCENES)?;
        let input = json!({"language": self.project.language.code(), "scenes": scenes.scenes});
        let bible: StoryBible = self.ask(step, Role::StoryKeeper, input, |answer| {
            let bible: StoryBible = parse_json(answer).map_err(|i| vec![i])?;
            bible.validate()?;
            Ok(bible)
        })?;
        self.put_json(step, keys::BIBLE, &bible)?;
        Ok(StepEnd::Done(format!(
            "{} characters, {} places",
            bible.characters.len(),
            bible.sets.len()
        )))
    }

    fn direct_shots(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::DirectShots;
        let scenes: SceneList = self.load_json(step, keys::SCENES)?;
        let bible: StoryBible = self.load_json(step, keys::BIBLE)?;
        let language = self.project.language;
        let input = json!({
            "language": language.code(),
            "scenes": scenes.scenes,
            "bible": bible,
            "allowed": prompts::allowed_words(language),
        });
        let ctx = ScriptContext {
            bible: &bible,
            scene_count: scenes.scenes.len() as u32,
            language,
        };
        let script = self.ask(step, Role::Director, input, |answer| {
            ShotScript::parse(answer, &ctx).map_err(|e| e.issues())
        })?;
        self.put(step, keys::SHOT_SCRIPT, script.to_json_pretty().as_bytes())?;
        Ok(StepEnd::Done(format!("{} shots", script.shots.len())))
    }

    fn narrate(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::Narrate;
        let script = self.load_script(step)?;
        let language = self.project.language;
        let end = self.per_shot(step, &script.shots, |r, shot| {
            let audio = match &shot.line {
                Some(line) => {
                    r.use_model(step, ModelKind::Voice)?;
                    r.ports
                        .voice
                        .speak(&line.text, language)
                        .map_err(port(step))?
                }
                None => Audio::silence(SILENCE_SAMPLE_RATE, shot.script_ms()),
            };
            if audio.sample_rate == 0 {
                return Err(JobError::Port {
                    step,
                    source: PortError::new("voice returned sound with no sample rate"),
                });
            }
            r.put(step, &keys::audio(shot.shot), &audio.to_bytes())?;
            Ok(Some(()))
        })?;
        if let StepEnd::Stopped = end {
            return Ok(end);
        }
        // All lines are spoken: now the length of every shot is known. The
        // script's length, made longer if the narration needs more time.
        let mut shot_ms = Vec::with_capacity(script.shots.len());
        for shot in &script.shots {
            let audio = self.load_media(step, &keys::audio(shot.shot), Audio::from_bytes)?;
            shot_ms.push(shot_length(shot, audio.duration_ms()));
        }
        let total: u32 = shot_ms.iter().sum();
        if total > MAX_FILM_MS {
            return Err(JobError::TooLong { ms: total });
        }
        self.put_json(step, keys::TIMING, &Timing { shot_ms })?;
        Ok(StepEnd::Done(format!(
            "{} shots, film is {:.1} s",
            script.shots.len(),
            f64::from(total) / 1000.0
        )))
    }

    fn paint_images(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::PaintImages;
        let script = self.load_script(step)?;
        let bible: StoryBible = self.load_json(step, keys::BIBLE)?;
        let video = self.project.video;
        let seed = self.project.seed;
        self.per_shot(step, &script.shots, |r, shot| {
            let set = bible
                .set(&shot.set)
                .ok_or_else(|| Self::damaged(step, keys::SHOT_SCRIPT, "unknown set"))?
                .clone();
            let cast = shot
                .cast
                .iter()
                .map(|c| bible.character(&c.id).cloned())
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| Self::damaged(step, keys::SHOT_SCRIPT, "unknown character"))?;
            let request = PaintRequest {
                shot: shot.clone(),
                set,
                cast,
                width: video.width,
                height: video.height,
                seed: seed.wrapping_add(u64::from(shot.shot)),
            };
            r.use_model(step, ModelKind::Image)?;
            let image = r.ports.image.paint(&request).map_err(port(step))?;
            if image.width != video.width
                || image.height != video.height
                || image.rgb.len() != (video.width * video.height * 3) as usize
            {
                return Err(JobError::Port {
                    step,
                    source: PortError::new(format!(
                        "picture for shot {} has the wrong size",
                        shot.shot
                    )),
                });
            }
            r.put(step, &keys::image(shot.shot), &image.to_bytes())?;
            Ok(Some(()))
        })
    }

    fn estimate_depth(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::EstimateDepth;
        let script = self.load_script(step)?;
        self.per_shot(step, &script.shots, |r, shot| {
            let image = r.load_media(step, &keys::image(shot.shot), Image::from_bytes)?;
            r.use_model(step, ModelKind::Depth)?;
            let depth = r.ports.depth.estimate(&image).map_err(port(step))?;
            if depth.width != image.width || depth.height != image.height {
                return Err(JobError::Port {
                    step,
                    source: PortError::new("depth map size does not match the picture"),
                });
            }
            r.put(step, &keys::depth(shot.shot), &depth.to_bytes())?;
            Ok(Some(()))
        })
    }

    fn render_clips(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::RenderClips;
        let script = self.load_script(step)?;
        let timing: Timing = self.load_json(step, keys::TIMING)?;
        if timing.shot_ms.len() != script.shots.len() {
            return Err(Self::damaged(step, keys::TIMING, "wrong number of shots"));
        }
        let video = self.project.video;
        let seed = self.project.seed;
        let language = self.project.language;
        let stop = self.stop.clone();
        let shots = script.shots.clone();
        self.per_shot(step, &script.shots, |r, shot| {
            let n = shot.shot;
            let index = (n - 1) as usize;
            let duration_ms = timing.shot_ms[index];
            let image = r.load_media(step, &keys::image(n), Image::from_bytes)?;
            let depth = r.load_media(step, &keys::depth(n), DepthMap::from_bytes)?;
            let audio = r.load_media(step, &keys::audio(n), Audio::from_bytes)?;
            // The shot before, to fade from (loaded again after a restart).
            let previous_image = match index.checked_sub(1) {
                Some(p) => {
                    Some(r.load_media(step, &keys::image(shots[p].shot), Image::from_bytes)?)
                }
                None => None,
            };
            let Ports {
                renderer,
                encoder,
                captions,
                ..
            } = &mut *r.ports;
            let caption = match &shot.line {
                Some(line) if !line.text.trim().is_empty() => Some(
                    captions
                        .paint(
                            &line.text,
                            language,
                            caption_width(video.width),
                            caption_font_px(video.height),
                        )
                        .map_err(port(step))?,
                ),
                _ => None,
            };
            let previous = previous_image.as_ref().map(|image| PreviousShot {
                shot: &shots[index - 1],
                image,
                duration_ms: timing.shot_ms[index - 1],
                seed: seed.wrapping_add(u64::from(shots[index - 1].shot)),
            });
            let request = RenderRequest {
                shot,
                image: &image,
                depth: &depth,
                duration_ms,
                video,
                seed: seed.wrapping_add(u64::from(n)),
                caption: caption.as_ref(),
                previous,
            };
            let mut writer = encoder
                .begin_clip(n, video, duration_ms)
                .map_err(port(step))?;
            let rendered = renderer.render_shot(&request, &mut |frame| {
                if stop.is_requested() {
                    return Err(PortError::new("stopped"));
                }
                writer.push_frame(frame)
            });
            let frames = match rendered {
                Ok(frames) => frames,
                // Half a clip is thrown away; this shot renders again next run.
                Err(_) if stop.is_requested() => return Ok(None),
                Err(e) => return Err(JobError::Port { step, source: e }),
            };
            let want = video.frames_for(duration_ms);
            if frames != want {
                return Err(JobError::Port {
                    step,
                    source: PortError::new(format!(
                        "shot {n}: renderer drew {frames} frames, expected {want}"
                    )),
                });
            }
            let clip = writer.finish(&audio).map_err(port(step))?;
            r.put(step, &keys::clip(n), &clip.to_bytes())?;
            Ok(Some(()))
        })
    }

    fn join_video(&mut self) -> Result<StepEnd, JobError> {
        let step = Step::JoinVideo;
        let script = self.load_script(step)?;
        let mut clips = Vec::with_capacity(script.shots.len());
        for shot in &script.shots {
            clips.push(self.load_media(step, &keys::clip(shot.shot), EncodedClip::from_bytes)?);
        }
        let film = self
            .ports
            .encoder
            .join(&clips, self.project.video)
            .map_err(port(step))?;
        let file = keys::film(&film.file_extension);
        self.put(step, &file, &film.bytes)?;
        let summary = FilmSummary {
            file,
            frames: film.frames,
            duration_ms: film.duration_ms,
            shots: clips.len() as u32,
        };
        self.put_json(step, keys::FILM_SUMMARY, &summary)?;
        Ok(StepEnd::Done(format!(
            "{} frames, {:.1} s",
            film.frames,
            f64::from(film.duration_ms) / 1000.0
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use storyfilm_domain::{CameraMove, Framing, Language, Line, ShotCamera, TimeOfDay, Weather};

    fn shot(seconds: Option<u32>, line: bool) -> Shot {
        Shot {
            shot: 1,
            scene: 1,
            set: "x".into(),
            time: TimeOfDay::Noon,
            weather: Weather::Clear,
            cast: Vec::new(),
            camera: ShotCamera {
                movement: CameraMove::Still,
                framing: Framing::Wide,
                focus: None,
            },
            duration_ms: seconds,
            line: line.then(|| Line {
                speaker: "narrator".into(),
                lang: Language::English,
                text: "Hi.".into(),
            }),
        }
    }

    #[test]
    fn script_length_is_kept_unless_the_voice_needs_more() {
        // The script asks for 6 s; a 2 s line fits.
        assert_eq!(shot_length(&shot(Some(6_000), true), 2_000), 6_000);
        // A 7 s line makes the shot longer than the script.
        assert_eq!(
            shot_length(&shot(Some(6_000), true), 7_000),
            7_000 + LINE_PAD_MS
        );
        // No seconds in the script: the default.
        assert_eq!(
            shot_length(&shot(None, false), 0),
            storyfilm_domain::shotscript::DEFAULT_SHOT_MS
        );
        // A silent shot asking for 1.5 s gets 1.5 s.
        assert_eq!(shot_length(&shot(Some(1_500), false), 0), 1_500);
    }

    #[test]
    fn caption_sizes_at_720p() {
        assert_eq!(caption_width(1280), 1100);
        assert_eq!(caption_font_px(720), 33);
    }
}
