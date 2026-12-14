//! StoryFilm's native engines, loaded at run time.
//!
//! The engines are C++ (llama.cpp and stable-diffusion.cpp) behind two small
//! C APIs (`native/llm/sf_llm.h`, `native/image/sf_image.h`). Each is its own
//! shared library with its own copy of ggml, so they never clash. All
//! `unsafe` code of the app lives in this crate.

// FFI to the engine libraries. Every unsafe block says why it is sound.
#![allow(unsafe_code)]

pub mod director;
mod ffi;
pub mod image;
pub mod llm;
pub mod painter;

pub use director::{DirectorProgress, LlmLanguageModel};
pub use image::{ImageEngine, ImageOptions, ImageStage, Picture};
pub use llm::{Llm, LlmProgress, LlmStats};
pub use painter::{PictureFiles, SdImageModel, description_prompt, picture_prompt};

/// Something an engine could not do, in plain words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineError(pub String);

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EngineError {}

pub type Result<T> = std::result::Result<T, EngineError>;

/// File names of the engine libraries.
pub const LLM_LIBRARY: &str = "libsf_llm.so";
pub const IMAGE_LIBRARY: &str = "libsf_image.so";
