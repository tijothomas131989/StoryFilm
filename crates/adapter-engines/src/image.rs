//! The picture engine (stable-diffusion.cpp), through `libsf_image.so`.

use std::ffi::{c_char, c_void};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};

use libloading::Library;

use crate::ffi::{self, err_buffer, err_text};
use std::path::Path;

use crate::{EngineError, FdCounts, IMAGE_LIBRARY, Result};

type VersionFn = unsafe extern "C" fn() -> *const c_char;
type CreateFn = unsafe extern "C" fn(*const c_char, *mut c_char, usize) -> *mut c_void;
pub(crate) type ProgressCb = unsafe extern "C" fn(i32, i32, i32, *mut c_void) -> bool;
type GenerateFn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *mut u8,
    usize,
    *mut i32,
    *mut i32,
    Option<ProgressCb>,
    *mut c_void,
    *mut c_char,
    usize,
) -> i32;
type FreeFn = unsafe extern "C" fn(*mut c_void);
type ReadCheckFn = unsafe extern "C" fn(*const c_char, *const c_char, *mut c_char, usize) -> i32;

/// Options in the engine's "type:key=value" line format. Keys are
/// stable-diffusion.cpp C API keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImageOptions {
    text: String,
}

impl ImageOptions {
    pub fn new() -> Self {
        Self::default()
    }

    fn line(mut self, kind: char, key: &str, value: &str) -> Self {
        debug_assert!(!key.contains(['\n', '=', ':']));
        let value = value.replace('\n', " ");
        let _ = writeln!(self.text, "{kind}:{key}={value}");
        self
    }

    pub fn text(self, key: &str, value: &str) -> Self {
        self.line('s', key, value)
    }
    pub fn int(self, key: &str, value: i64) -> Self {
        self.line('i', key, &value.to_string())
    }
    pub fn number(self, key: &str, value: f64) -> Self {
        self.line('f', key, &value.to_string())
    }
    pub fn flag(self, key: &str, value: bool) -> Self {
        self.line('b', key, if value { "1" } else { "0" })
    }
    pub fn lora(self, path: &str, strength: f32) -> Self {
        self.line('l', "loras", &format!("{path}|{strength}"))
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

/// An RGB picture, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// The engine's name and version. Loads the library briefly.
pub fn version() -> Result<String> {
    let lib = ffi::open(IMAGE_LIBRARY)?;
    let f: VersionFn = ffi::symbol(&lib, b"sf_image_version\0")?;
    // SAFETY: no arguments; returns a static string.
    Ok(ffi::static_text(unsafe { f() }))
}

/// Checks that the engine can read the model file at `path` the way it
/// does when painting: every tensor through its own reader (into a
/// converted copy at `scratch`, deleted afterwards) and the file mapped
/// into memory. Returns how `/proc/self/fd` paths were opened.
pub fn read_check(path: &Path, scratch: &Path) -> Result<FdCounts> {
    let lib = ffi::open(IMAGE_LIBRARY)?;
    let check: ReadCheckFn = ffi::symbol(&lib, b"sf_image_read_check\0")?;
    let p = ffi::c_string("model path", &path.to_string_lossy())?;
    let s = ffi::c_string("scratch path", &scratch.to_string_lossy())?;
    let mut err = err_buffer();
    // SAFETY: valid C strings and an error buffer of the stated length.
    let code = unsafe { check(p.as_ptr(), s.as_ptr(), err.as_mut_ptr(), err.len()) };
    if code != 0 {
        return Err(EngineError(err_text(&err)));
    }
    Ok(FdCounts::read(&lib, "sf_image"))
}

/// A picture engine set up for one model. Model files load on the first
/// picture. Dropping it frees the memory.
pub struct ImageEngine {
    handle: *mut c_void,
    generate: GenerateFn,
    free: FreeFn,
    _lib: Library,
}

// SAFETY: used through `&mut self` only, one thread at a time.
unsafe impl Send for ImageEngine {}

/// What the engine is doing (`SF_IMAGE_*` in sf_image.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageStage {
    /// Painting; done/total are steps.
    Sampling,
    /// Loading the weights; done/total are tensors.
    Loading,
    /// Reading the prompt, decoding the picture and other work.
    Other,
}

pub(crate) struct Progress<'a> {
    pub(crate) on_progress: &'a mut dyn FnMut(ImageStage, u32, u32) -> bool,
}

pub(crate) unsafe extern "C" fn report_progress(
    stage: i32,
    done: i32,
    total: i32,
    user: *mut c_void,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `user` is the `Progress` passed to sf_image_generate,
        // alive for the whole call. sf_image makes the calls one at a time.
        let p = unsafe { &mut *user.cast::<Progress<'_>>() };
        let stage = match stage {
            0 => ImageStage::Sampling,
            1 => ImageStage::Loading,
            _ => ImageStage::Other,
        };
        (p.on_progress)(stage, done.max(0) as u32, total.max(0) as u32)
    }))
    .unwrap_or(false)
}

impl ImageEngine {
    pub fn create(options: &ImageOptions) -> Result<Self> {
        let lib = ffi::open(IMAGE_LIBRARY)?;
        let create: CreateFn = ffi::symbol(&lib, b"sf_image_create\0")?;
        let generate: GenerateFn = ffi::symbol(&lib, b"sf_image_generate\0")?;
        let free: FreeFn = ffi::symbol(&lib, b"sf_image_free\0")?;
        let opts = ffi::c_string("options", options.as_str())?;
        let mut err = err_buffer();
        // SAFETY: valid C string and error buffer.
        let handle = unsafe { create(opts.as_ptr(), err.as_mut_ptr(), err.len()) };
        if handle.is_null() {
            return Err(EngineError(err_text(&err)));
        }
        Ok(Self {
            handle,
            generate,
            free,
            _lib: lib,
        })
    }

    /// How picked model files were opened (see [`FdCounts`]).
    pub fn fd_counts(&self) -> FdCounts {
        FdCounts::read(&self._lib, "sf_image")
    }

    /// Paints one picture. `on_progress(stage, done, total)` runs as the
    /// work moves on (after each sampling step, while loading weights);
    /// return false to cancel (then the result is `Ok(None)`).
    pub fn generate(
        &mut self,
        options: &ImageOptions,
        max_width: u32,
        max_height: u32,
        on_progress: &mut dyn FnMut(ImageStage, u32, u32) -> bool,
    ) -> Result<Option<Picture>> {
        let opts = ffi::c_string("options", options.as_str())?;
        let cap = (max_width as usize) * (max_height as usize) * 3;
        let mut rgb = vec![0u8; cap];
        let (mut w, mut h) = (0i32, 0i32);
        let mut progress = Progress { on_progress };
        let mut err = err_buffer();
        // SAFETY: handle is live; the buffer holds `cap` bytes; `progress`
        // outlives the call.
        let code = unsafe {
            (self.generate)(
                self.handle,
                opts.as_ptr(),
                rgb.as_mut_ptr(),
                cap,
                &raw mut w,
                &raw mut h,
                Some(report_progress),
                std::ptr::from_mut(&mut progress).cast(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        match code {
            0 => {
                let (width, height) = (w.max(0) as u32, h.max(0) as u32);
                rgb.truncate((width as usize) * (height as usize) * 3);
                Ok(Some(Picture { width, height, rgb }))
            }
            1 => Ok(None),
            _ => Err(EngineError(err_text(&err))),
        }
    }
}

impl Drop for ImageEngine {
    fn drop(&mut self) {
        // SAFETY: handle came from sf_image_create and is freed once.
        unsafe { (self.free)(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::ImageOptions;

    #[test]
    fn option_lines() {
        let o = ImageOptions::new()
            .text("prompt", "a kite\nover a river")
            .int("width", 768)
            .number("sample.guidance.txt_cfg", 1.5)
            .flag("enable_mmap", true)
            .lora("/m/lcm.safetensors", 1.0);
        assert_eq!(
            o.as_str(),
            "s:prompt=a kite over a river\ni:width=768\nf:sample.guidance.txt_cfg=1.5\nb:enable_mmap=1\nl:loras=/m/lcm.safetensors|1\n"
        );
    }
}
