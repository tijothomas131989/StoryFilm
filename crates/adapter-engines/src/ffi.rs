//! Shared helpers for calling the engines.

use std::ffi::{CStr, CString, c_char};
use std::path::PathBuf;

use libloading::Library;

use crate::{EngineError, Result};

/// Room for an error message from the engine.
pub const ERR_LEN: usize = 512;

/// Where to find an engine library. On Android, the bare name: the system
/// loader looks in the app's own library folder. Tests and desktop runs
/// set `STORYFILM_NATIVE_DIR`.
pub fn library_path(name: &str) -> PathBuf {
    match std::env::var_os("STORYFILM_NATIVE_DIR") {
        Some(dir) => PathBuf::from(dir).join(name),
        None => PathBuf::from(name),
    }
}

pub fn open(name: &str) -> Result<Library> {
    let path = library_path(name);
    // SAFETY: our engine libraries have no load-time side effects beyond
    // C++ static initialisers, which are safe to run on any thread.
    unsafe { Library::new(&path) }.map_err(|e| EngineError(format!("could not load {name}: {e}")))
}

/// Reads a symbol and copies the function pointer out. The pointer stays
/// valid as long as the `Library` it came from is alive; callers keep both
/// in one struct.
pub fn symbol<T: Copy>(lib: &Library, name: &[u8]) -> Result<T> {
    // SAFETY: `T` is the exact C signature from the engine's header.
    unsafe { lib.get::<T>(name) }.map(|s| *s).map_err(|e| {
        EngineError(format!(
            "engine is missing {}: {e}",
            String::from_utf8_lossy(name.strip_suffix(b"\0").unwrap_or(name))
        ))
    })
}

pub fn c_string(what: &str, s: &str) -> Result<CString> {
    CString::new(s).map_err(|_| EngineError(format!("{what} must not contain a zero byte")))
}

pub fn err_buffer() -> Vec<c_char> {
    vec![0; ERR_LEN]
}

pub fn err_text(buf: &[c_char]) -> String {
    // SAFETY: the engines always NUL-terminate (vsnprintf), and the buffer
    // starts zeroed, so there is a NUL inside `buf`.
    let text = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy();
    if text.is_empty() {
        "unknown engine error".to_string()
    } else {
        text.into_owned()
    }
}

/// Copies a static C string from an engine.
pub fn static_text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: the version functions return pointers to static strings.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}
