//! The language engine (llama.cpp), through `libsf_llm.so`.

use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr;

use libloading::Library;

use crate::ffi::{self, err_buffer, err_text};
use crate::{EngineError, FdCounts, LLM_LIBRARY, Result};

/// Timings of one answer. Same layout as `sf_llm_stats`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LlmStats {
    pub prompt_tokens: i32,
    pub generated_tokens: i32,
    pub prompt_ms: f64,
    pub generate_ms: f64,
}

impl LlmStats {
    /// Prompt reading speed, tokens per second.
    pub fn prompt_tps(&self) -> f64 {
        per_second(self.prompt_tokens, self.prompt_ms)
    }
    /// Writing speed, tokens per second.
    pub fn generate_tps(&self) -> f64 {
        per_second(self.generated_tokens, self.generate_ms)
    }
}

fn per_second(tokens: i32, ms: f64) -> f64 {
    if ms > 0.0 {
        f64::from(tokens) * 1000.0 / ms
    } else {
        0.0
    }
}

type VersionFn = unsafe extern "C" fn() -> *const c_char;
type LoadFn = unsafe extern "C" fn(*const c_char, i32, i32, *mut c_char, usize) -> *mut c_void;
type PieceCb = unsafe extern "C" fn(*const c_char, *mut c_void) -> bool;
type ReadCb = unsafe extern "C" fn(i32, i32, *mut c_void) -> bool;
type GenerateFn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_char,
    i32,
    f32,
    u32,
    Option<ReadCb>,
    Option<PieceCb>,
    *mut c_void,
    *mut LlmStats,
    *mut c_char,
    usize,
) -> i32;
type FreeFn = unsafe extern "C" fn(*mut c_void);

/// The engine's name, version and CPU features. Loads the library briefly.
pub fn version() -> Result<String> {
    let lib = ffi::open(LLM_LIBRARY)?;
    let f: VersionFn = ffi::symbol(&lib, b"sf_llm_version\0")?;
    // SAFETY: no arguments; returns a static string.
    Ok(ffi::static_text(unsafe { f() }))
}

/// A loaded language model. Dropping it frees the memory.
pub struct Llm {
    handle: *mut c_void,
    generate: GenerateFn,
    free: FreeFn,
    // Keeps the function pointers above valid. Dropped last.
    _lib: Library,
}

// SAFETY: the engine handle is only used through `&mut self`, so one thread
// at a time; llama.cpp contexts may move between threads.
unsafe impl Send for Llm {}

/// How an answer ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    pub stats: LlmStats,
    /// True when `on_progress` asked to stop early.
    pub stopped: bool,
}

/// Progress of one answer, for `Llm::generate`'s callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LlmProgress {
    /// Reading the prompt: tokens read so far, of `total`.
    Reading { done: usize, total: usize },
    /// Writing the answer: tokens written so far.
    Writing { tokens: usize },
}

struct Collect<'a> {
    bytes: Vec<u8>,
    tokens: usize,
    on_progress: &'a mut dyn FnMut(LlmProgress) -> bool,
}

unsafe extern "C" fn on_read(done: i32, total: i32, user: *mut c_void) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: as in `on_piece`.
        let c = unsafe { &mut *user.cast::<Collect<'_>>() };
        (c.on_progress)(LlmProgress::Reading {
            done: done.max(0) as usize,
            total: total.max(0) as usize,
        })
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn on_piece(piece: *const c_char, user: *mut c_void) -> bool {
    // A panic must not cross into C++. Stop instead.
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `user` is the `Collect` passed to sf_llm_generate below,
        // alive for the whole call; `piece` is a NUL-terminated string.
        let c = unsafe { &mut *user.cast::<Collect<'_>>() };
        let bytes = unsafe { CStr::from_ptr(piece) }.to_bytes();
        // Pieces can split one Malayalam letter across two tokens, so keep
        // bytes and decode once at the end.
        c.bytes.extend_from_slice(bytes);
        c.tokens += 1;
        (c.on_progress)(LlmProgress::Writing { tokens: c.tokens })
    }))
    .unwrap_or(false)
}

impl Llm {
    /// Loads a GGUF model. `n_ctx` is the most tokens of prompt plus answer.
    pub fn load(model: &Path, n_ctx: u32, threads: u32) -> Result<Self> {
        let lib = ffi::open(LLM_LIBRARY)?;
        let load: LoadFn = ffi::symbol(&lib, b"sf_llm_load\0")?;
        let generate: GenerateFn = ffi::symbol(&lib, b"sf_llm_generate\0")?;
        let free: FreeFn = ffi::symbol(&lib, b"sf_llm_free\0")?;
        let path = ffi::c_string("model path", &model.to_string_lossy())?;
        let n_ctx = i32::try_from(n_ctx).map_err(|_| EngineError("context too large".into()))?;
        let threads = i32::try_from(threads.max(1)).unwrap_or(4);
        let mut err = err_buffer();
        // SAFETY: valid C strings and an error buffer of the stated length.
        let handle = unsafe { load(path.as_ptr(), n_ctx, threads, err.as_mut_ptr(), err.len()) };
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
        FdCounts::read(&self._lib, "sf_llm")
    }

    /// Answers a formatted prompt. `grammar` (GBNF, root rule `root`) forces
    /// the shape of the answer, for example JSON. `on_progress` hears how
    /// far reading the prompt and writing the answer got; return false to
    /// stop.
    pub fn generate(
        &mut self,
        prompt: &str,
        grammar: Option<&str>,
        max_tokens: u32,
        temperature: f32,
        seed: u32,
        on_progress: &mut dyn FnMut(LlmProgress) -> bool,
    ) -> Result<Answer> {
        let prompt = ffi::c_string("prompt", prompt)?;
        let grammar = grammar.map(|g| ffi::c_string("grammar", g)).transpose()?;
        let max_tokens = i32::try_from(max_tokens.max(1)).unwrap_or(i32::MAX);
        let mut collect = Collect {
            bytes: Vec::with_capacity(8 * 1024),
            tokens: 0,
            on_progress,
        };
        let mut stats = LlmStats::default();
        let mut err = err_buffer();
        // SAFETY: handle is live (owned by self); all pointers are valid for
        // the call; `collect` outlives the call and is only touched by
        // `on_piece` on this thread.
        let code = unsafe {
            (self.generate)(
                self.handle,
                prompt.as_ptr(),
                grammar.as_ref().map_or(ptr::null(), |g| g.as_ptr()),
                max_tokens,
                temperature,
                seed,
                Some(on_read),
                Some(on_piece),
                ptr::from_mut(&mut collect).cast(),
                &raw mut stats,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        match code {
            0 | 1 => Ok(Answer {
                text: String::from_utf8_lossy(&collect.bytes).into_owned(),
                stats,
                stopped: code == 1,
            }),
            _ => Err(EngineError(err_text(&err))),
        }
    }
}

impl Drop for Llm {
    fn drop(&mut self) {
        // SAFETY: handle came from sf_llm_load and is freed once.
        unsafe { (self.free)(self.handle) };
    }
}

/// A GBNF grammar that allows exactly one JSON object (from llama.cpp's
/// grammars/json.gbnf, MIT).
pub const JSON_OBJECT_GRAMMAR: &str = r#"root   ::= object
value  ::= object | array | string | number | ("true" | "false" | "null") ws

object ::=
  "{" ws (
            string ":" ws value
    ("," ws string ":" ws value)*
  )? "}" ws

array  ::=
  "[" ws (
            value
    ("," ws value)*
  )? "]" ws

string ::=
  "\"" (
    [^"\\\x7F\x00-\x1F] |
    "\\" (["\\bfnrt] | "u" [0-9a-fA-F]{4})
  )* "\"" ws

number ::= ("-"? ([0-9] | [1-9] [0-9]{0,15})) ("." [0-9]+)? ([eE] [-+]? [0-9] [1-9]{0,15})? ws

ws ::= | " " | "\n" [ \t]{0,20}
"#;
