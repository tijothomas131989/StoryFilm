use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use storyfilm_application::{PortError, ProjectStore};
use storyfilm_domain::Project;

/// Keeps projects in memory. Clones share the same data, which lets a test
/// "restart the app" with new adapters but the same saved projects.
#[derive(Clone, Debug, Default)]
pub struct MemoryStore(Arc<Mutex<Data>>);

#[derive(Debug, Default)]
struct Data {
    projects: BTreeMap<String, String>,
    files: BTreeMap<(String, String), Vec<u8>>,
    queue: Vec<String>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn data(&self) -> MutexGuard<'_, Data> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every saved file key of a project, for tests.
    pub fn keys(&self, project: &str) -> Vec<String> {
        self.data()
            .files
            .keys()
            .filter(|(p, _)| p == project)
            .map(|(_, k)| k.clone())
            .collect()
    }
}

impl ProjectStore for MemoryStore {
    fn load_project(&self, id: &str) -> Result<Option<Project>, PortError> {
        self.data()
            .projects
            .get(id)
            .map(|json| serde_json::from_str(json).map_err(|e| PortError::new(e.to_string())))
            .transpose()
    }

    fn save_project(&mut self, project: &Project) -> Result<(), PortError> {
        // Saved as JSON, like the real store, so the format is tested too.
        let json = serde_json::to_string(project).map_err(|e| PortError::new(e.to_string()))?;
        self.data().projects.insert(project.id.clone(), json);
        Ok(())
    }

    fn list_projects(&self) -> Result<Vec<String>, PortError> {
        Ok(self.data().projects.keys().cloned().collect())
    }

    fn delete_project(&mut self, id: &str) -> Result<(), PortError> {
        let mut d = self.data();
        d.projects.remove(id);
        d.files.retain(|(p, _), _| p != id);
        Ok(())
    }

    fn put(&mut self, project: &str, key: &str, bytes: &[u8]) -> Result<(), PortError> {
        self.data()
            .files
            .insert((project.to_string(), key.to_string()), bytes.to_vec());
        Ok(())
    }

    fn get(&self, project: &str, key: &str) -> Result<Option<Vec<u8>>, PortError> {
        Ok(self
            .data()
            .files
            .get(&(project.to_string(), key.to_string()))
            .cloned())
    }

    fn load_queue(&self) -> Result<Vec<String>, PortError> {
        Ok(self.data().queue.clone())
    }

    fn save_queue(&mut self, ids: &[String]) -> Result<(), PortError> {
        self.data().queue = ids.to_vec();
        Ok(())
    }
}
