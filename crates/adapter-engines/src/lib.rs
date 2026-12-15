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
pub mod motion;
pub mod painter;

pub use director::{DirectorProgress, LlmLanguageModel};
pub use image::read_check;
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

/// How an engine opened `/proc/self/fd/N` paths (model files the person
/// picked): opened again directly, or read through the open file because
/// Android refused to open them again (see native/common/sf_fd_path.c).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FdCounts {
    pub reopened: u32,
    pub fallbacks: u32,
}

impl FdCounts {
    /// Reads the counters from a loaded engine library (`prefix` is
    /// "sf_llm" or "sf_image"). Zero when the library has no counters.
    fn read(lib: &libloading::Library, prefix: &str) -> Self {
        type CountFn = unsafe extern "C" fn() -> i32;
        let get = |name: &str| -> u32 {
            let name = format!("{prefix}_{name}\0");
            match ffi::symbol::<CountFn>(lib, name.as_bytes()) {
                // SAFETY: no arguments; reads an atomic counter.
                Ok(f) => unsafe { f() }.max(0) as u32,
                Err(_) => 0,
            }
        };
        Self {
            reopened: get("fd_reopened"),
            fallbacks: get("fd_fallbacks"),
        }
    }

    /// "opened again directly", "read through the open file" or "".
    pub fn words(&self) -> &'static str {
        match (self.reopened > 0, self.fallbacks > 0) {
            (_, true) => "read through the open file (Android refused to open it again)",
            (true, false) => "opened again directly",
            _ => "",
        }
    }
}

/// File names of the engine libraries.
pub const LLM_LIBRARY: &str = "libsf_llm.so";
pub const IMAGE_LIBRARY: &str = "libsf_image.so";
