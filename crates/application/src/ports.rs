//! Ports: what the application needs from the outside world. Each trait
//! has one adapter per technology (a fake for tests, later a real one).

use storyfilm_domain::{Character, Language, Project, SetDef, Shot, Source, VideoSettings};

use crate::media::{Audio, Caption, DepthMap, DeviceInfo, EncodedClip, EncodedFilm, Frame, Image};

/// Something an adapter could not do, in words a person can read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct PortError {
    pub message: String,
}

impl PortError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// An AI model that takes memory while loaded. The job runner keeps at
/// most one model loaded at a time.
pub trait Model {
    /// Name and version, for logs and the credits screen.
    fn name(&self) -> String;
    fn load(&mut self) -> Result<(), PortError>;
    fn unload(&mut self);
}

/// The jobs one language model does, each with its own short prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Splits the chapter into scenes.
    Reader,
    /// Writes the story bible: characters and places.
    StoryKeeper,
    /// Writes the shot script.
    Director,
}

impl Role {
    pub fn id(self) -> &'static str {
        match self {
            Role::Reader => "reader",
            Role::StoryKeeper => "story_keeper",
            Role::Director => "director",
        }
    }
}

pub trait LanguageModel: Model + Send {
    /// Answers one prompt. The answer should be JSON; the job runner
    /// checks it and asks again if it is wrong.
    fn generate(&mut self, role: Role, prompt: &str) -> Result<String, PortError>;
}

/// Everything the image model needs to paint one shot.
#[derive(Clone, Debug)]
pub struct PaintRequest {
    pub shot: Shot,
    pub set: SetDef,
    pub cast: Vec<Character>,
    pub width: u32,
    pub height: u32,
    pub seed: u64,
}

pub trait ImageModel: Model + Send {
    fn paint(&mut self, request: &PaintRequest) -> Result<Image, PortError>;
}

pub trait DepthModel: Model + Send {
    fn estimate(&mut self, image: &Image) -> Result<DepthMap, PortError>;
}

pub trait Voice: Model + Send {
    fn speak(&mut self, text: &str, language: Language) -> Result<Audio, PortError>;
}

pub trait TextExtractor: Send {
    /// Gets the chapter text from pasted text or a PDF.
    fn extract(&mut self, source: &Source) -> Result<String, PortError>;
}

pub trait DeviceProbe: Send {
    fn probe(&mut self) -> Result<DeviceInfo, PortError>;
}

/// Draws caption letters with real text shaping (joined Malayalam and
/// Hindi letters, conjuncts, line breaks).
pub trait CaptionPainter: Send {
    /// White letters with a soft dark outline on a transparent background,
    /// `font_px` high, wrapped to at most `max_width` pixels, centred.
    fn paint(
        &mut self,
        text: &str,
        language: Language,
        max_width: u32,
        font_px: u32,
    ) -> Result<Caption, PortError>;
}

/// The shot before, so a shot can fade in from where it ended.
#[derive(Clone, Copy, Debug)]
pub struct PreviousShot<'a> {
    pub shot: &'a Shot,
    pub image: &'a Image,
    pub duration_ms: u32,
    pub seed: u64,
}

/// Everything the renderer needs to draw one shot's frames.
#[derive(Clone, Copy, Debug)]
pub struct RenderRequest<'a> {
    pub shot: &'a Shot,
    pub image: &'a Image,
    pub depth: &'a DepthMap,
    pub duration_ms: u32,
    pub video: VideoSettings,
    pub seed: u64,
    /// Drawn over the bottom of the frame while the shot runs.
    pub caption: Option<&'a Caption>,
    /// None for the first shot.
    pub previous: Option<PreviousShot<'a>>,
}

pub trait Renderer: Send {
    /// Draws every frame of one shot and hands each to `sink`, in order.
    /// If `sink` returns an error, stop and return that error.
    /// Returns the number of frames drawn.
    fn render_shot(
        &mut self,
        request: &RenderRequest<'_>,
        sink: &mut dyn FnMut(&Frame) -> Result<(), PortError>,
    ) -> Result<u32, PortError>;
}

/// Receives the frames of one clip.
pub trait ClipWriter {
    fn push_frame(&mut self, frame: &Frame) -> Result<(), PortError>;
    /// Adds the sound and returns the finished clip.
    fn finish(self: Box<Self>, audio: &Audio) -> Result<EncodedClip, PortError>;
}

pub trait Encoder: Send {
    fn begin_clip(
        &mut self,
        shot: u32,
        video: VideoSettings,
        duration_ms: u32,
    ) -> Result<Box<dyn ClipWriter + '_>, PortError>;

    /// Joins the clips, in order, into the film file.
    fn join(
        &mut self,
        clips: &[EncodedClip],
        video: VideoSettings,
    ) -> Result<EncodedFilm, PortError>;
}

/// Saves projects and their files so a job can resume after a stop, a
/// crash or a phone restart. Every write must be complete or not happen.
pub trait ProjectStore: Send {
    fn load_project(&self, id: &str) -> Result<Option<Project>, PortError>;
    fn save_project(&mut self, project: &Project) -> Result<(), PortError>;
    fn list_projects(&self) -> Result<Vec<String>, PortError>;
    fn delete_project(&mut self, id: &str) -> Result<(), PortError>;

    /// Saves one file of a project, like `image/003.bin`.
    fn put(&mut self, project: &str, key: &str, bytes: &[u8]) -> Result<(), PortError>;
    fn get(&self, project: &str, key: &str) -> Result<Option<Vec<u8>>, PortError>;

    fn load_queue(&self) -> Result<Vec<String>, PortError>;
    fn save_queue(&mut self, ids: &[String]) -> Result<(), PortError>;
}

/// One adapter for each port the film job uses.
pub struct Ports {
    pub probe: Box<dyn DeviceProbe>,
    pub text: Box<dyn TextExtractor>,
    pub language: Box<dyn LanguageModel>,
    pub voice: Box<dyn Voice>,
    pub image: Box<dyn ImageModel>,
    pub depth: Box<dyn DepthModel>,
    pub renderer: Box<dyn Renderer>,
    pub encoder: Box<dyn Encoder>,
    pub captions: Box<dyn CaptionPainter>,
}
