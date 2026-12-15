//! StoryFilm's use cases. This crate decides *what* happens and in which
//! order. *How* (which AI model, which encoder, where files go) belongs to
//! adapters that implement the traits in [`ports`].

pub mod job;
pub mod media;
pub mod picture_film;
pub mod ports;
pub mod prompts;
pub mod queue;
pub mod stop;

pub use job::{JobError, JobEvent, JobOutcome, run_job};
pub use ports::{
    CaptionPainter, ClipWriter, DepthModel, DeviceProbe, Encoder, ImageModel, LanguageModel, Model,
    PaintRequest, PortError, Ports, PreviousShot, ProjectStore, RenderRequest, Renderer, Role,
    TextExtractor, Voice,
};
pub use queue::JobQueue;
pub use stop::StopSignal;
