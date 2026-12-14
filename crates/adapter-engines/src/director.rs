//! The real language model (llama.cpp) behind the film job's
//! [`LanguageModel`] port: reader, story keeper and director.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use storyfilm_application::StopSignal;
use storyfilm_application::ports::{LanguageModel, Model, PortError, Role};
use storyfilm_domain::models::ChatFormat;

use crate::llm::{self, JSON_OBJECT_GRAMMAR, Llm, LlmProgress, LlmStats};

/// Room for prompt plus answer. The Malayalam sample needs about 3,000.
pub const CONTEXT_TOKENS: u32 = 8192;
/// Longest answer. The reader copies the whole chapter, so this is large.
pub const MAX_ANSWER_TOKENS: u32 = 4096;

/// One answer, for the speed test report.
#[derive(Clone, Debug)]
pub struct LlmCall {
    pub role: Role,
    pub stats: LlmStats,
    pub answer: String,
}

/// What happened while the model was in use.
#[derive(Clone, Debug, Default)]
pub struct LlmLog {
    pub load_ms: Vec<u64>,
    pub calls: Vec<LlmCall>,
}

/// How far the language model got, for a progress display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectorProgress {
    /// Loading the model file.
    Loading,
    /// Reading the prompt for `role`: tokens read so far, of `total`.
    Reading {
        role: Role,
        done: usize,
        total: usize,
    },
    /// Writing the answer for `role`: tokens written so far.
    Writing { role: Role, tokens: usize },
}

pub type TokenProgress = Box<dyn FnMut(DirectorProgress) + Send>;

pub struct LlmLanguageModel {
    path: PathBuf,
    label: String,
    format: ChatFormat,
    threads: u32,
    stop: StopSignal,
    llm: Option<Llm>,
    log: Arc<Mutex<LlmLog>>,
    progress: Option<TokenProgress>,
    calls: u32,
}

impl LlmLanguageModel {
    pub fn new(
        path: PathBuf,
        label: impl Into<String>,
        format: ChatFormat,
        threads: u32,
        stop: StopSignal,
    ) -> Self {
        Self {
            path,
            label: label.into(),
            format,
            threads,
            stop,
            llm: None,
            log: Arc::default(),
            progress: None,
            calls: 0,
        }
    }

    pub fn with_progress(mut self, progress: TokenProgress) -> Self {
        self.progress = Some(progress);
        self
    }

    /// How picked model files were opened, once loaded.
    pub fn fd_counts(&self) -> Option<crate::FdCounts> {
        self.llm.as_ref().map(Llm::fd_counts)
    }

    /// Shared log: load times and every answer with its speed.
    pub fn log(&self) -> Arc<Mutex<LlmLog>> {
        self.log.clone()
    }
}

impl Model for LlmLanguageModel {
    fn name(&self) -> String {
        format!(
            "{} ({})",
            self.label,
            llm::version().unwrap_or_else(|e| e.0)
        )
    }

    fn load(&mut self) -> Result<(), PortError> {
        if self.llm.is_some() {
            return Ok(());
        }
        if let Some(p) = self.progress.as_mut() {
            p(DirectorProgress::Loading);
        }
        let started = Instant::now();
        let llm = Llm::load(&self.path, CONTEXT_TOKENS, self.threads)
            .map_err(|e| PortError::new(format!("could not load {}: {e}", self.label)))?;
        let ms = started.elapsed().as_millis() as u64;
        if let Ok(mut log) = self.log.lock() {
            log.load_ms.push(ms);
        }
        self.llm = Some(llm);
        Ok(())
    }

    fn unload(&mut self) {
        self.llm = None;
    }
}

impl LanguageModel for LlmLanguageModel {
    fn generate(&mut self, role: Role, prompt: &str) -> Result<String, PortError> {
        let llm = self
            .llm
            .as_mut()
            .ok_or_else(|| PortError::new("the language model is not loaded"))?;
        self.calls += 1;
        let stop = self.stop.clone();
        let progress = &mut self.progress;
        let mut on_progress = |p: LlmProgress| {
            if let Some(report) = progress.as_mut() {
                report(match p {
                    LlmProgress::Reading { done, total } => {
                        DirectorProgress::Reading { role, done, total }
                    }
                    LlmProgress::Writing { tokens } => DirectorProgress::Writing { role, tokens },
                });
            }
            !stop.is_requested()
        };
        // A little randomness, so a retry does not repeat the same mistake.
        let answer = llm
            .generate(
                &self.format.wrap(prompt),
                Some(JSON_OBJECT_GRAMMAR),
                MAX_ANSWER_TOKENS,
                0.2,
                self.calls,
                &mut on_progress,
            )
            .map_err(|e| PortError::new(format!("the language model failed: {e}")))?;
        if let Ok(mut log) = self.log.lock() {
            log.calls.push(LlmCall {
                role,
                stats: answer.stats,
                answer: answer.text.clone(),
            });
        }
        if answer.stopped {
            return Err(PortError::new("stopped"));
        }
        Ok(answer.text)
    }
}
