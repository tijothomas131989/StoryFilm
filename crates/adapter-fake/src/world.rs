use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

/// Shared notebook for all fakes: which calls happened and which models
/// are loaded. Clones share the same notebook.
#[derive(Clone, Debug, Default)]
pub struct FakeWorld(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    calls: Vec<String>,
    loaded: BTreeSet<String>,
    max_loaded: usize,
}

impl FakeWorld {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // A panic in another test thread must not hide this test's result.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn call(&self, what: impl Into<String>) {
        self.state().calls.push(what.into());
    }

    pub(crate) fn loaded(&self, model: &str) {
        let mut s = self.state();
        s.loaded.insert(model.to_string());
        s.max_loaded = s.max_loaded.max(s.loaded.len());
        s.calls.push(format!("{model}.load"));
    }

    pub(crate) fn unloaded(&self, model: &str) {
        let mut s = self.state();
        s.loaded.remove(model);
        s.calls.push(format!("{model}.unload"));
    }

    /// Every call so far, like `image.paint 3`.
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }

    /// How many calls start with `prefix`.
    pub fn count(&self, prefix: &str) -> usize {
        self.state()
            .calls
            .iter()
            .filter(|c| c.starts_with(prefix))
            .count()
    }

    /// The most models that were ever loaded at the same time.
    pub fn max_loaded(&self) -> usize {
        self.state().max_loaded
    }

    /// Models loaded right now.
    pub fn loaded_now(&self) -> Vec<String> {
        self.state().loaded.iter().cloned().collect()
    }
}
