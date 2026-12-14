//! Saves projects as files: one folder per project, so one shot can be
//! redone without touching the rest.
//!
//! ```text
//! <root>/queue.json
//! <root>/projects/<id>/project.json
//! <root>/projects/<id>/files/<key>      e.g. files/image/003.bin
//! ```
//!
//! Every write goes to a temporary file first and is then renamed, so a
//! crash never leaves a half-written file under the real name.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use storyfilm_application::{PortError, ProjectStore};
use storyfilm_domain::{Project, is_valid_id};

pub struct FileStore {
    root: PathBuf,
}

fn io_err(what: &str, path: &Path, e: std::io::Error) -> PortError {
    PortError::new(format!("could not {what} {}: {e}", path.display()))
}

/// Keys are short relative paths like `image/003.bin`: lowercase letters,
/// digits, `_`, `.` and `/`, with no empty, `.` or `..` parts.
fn check_key(key: &str) -> Result<(), PortError> {
    let ok = !key.is_empty()
        && key.len() <= 128
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '/'))
        && key
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..");
    if ok {
        Ok(())
    } else {
        Err(PortError::new(format!("bad file key \"{key}\"")))
    }
}

fn check_id(id: &str) -> Result<(), PortError> {
    if is_valid_id(id) {
        Ok(())
    } else {
        Err(PortError::new(format!("bad project id \"{id}\"")))
    }
}

impl FileStore {
    /// Uses (and creates if needed) `root` as the storage folder.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PortError> {
        let root = root.into();
        let projects = root.join("projects");
        fs::create_dir_all(&projects).map_err(|e| io_err("create", &projects, e))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where the file `key` of project `id` lives (for handing a finished
    /// film to a player). It may not exist yet.
    pub fn file_path(&self, id: &str, key: &str) -> Result<PathBuf, PortError> {
        check_id(id)?;
        check_key(key)?;
        Ok(self.project_dir(id).join("files").join(key))
    }

    fn project_dir(&self, id: &str) -> PathBuf {
        self.root.join("projects").join(id)
    }

    /// Writes all bytes to `path` safely: temp file, flush to disk, rename.
    fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), PortError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| io_err("create", dir, e))?;
        }
        let tmp = path.with_extension("tmp-write");
        let mut f = fs::File::create(&tmp).map_err(|e| io_err("create", &tmp, e))?;
        f.write_all(bytes).map_err(|e| io_err("write", &tmp, e))?;
        f.sync_all().map_err(|e| io_err("save", &tmp, e))?;
        drop(f);
        fs::rename(&tmp, path).map_err(|e| io_err("rename", &tmp, e))
    }

    fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, PortError> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err("read", path, e)),
        }
    }
}

impl ProjectStore for FileStore {
    fn load_project(&self, id: &str) -> Result<Option<Project>, PortError> {
        check_id(id)?;
        let path = self.project_dir(id).join("project.json");
        Self::read_optional(&path)?
            .map(|bytes| {
                serde_json::from_slice(&bytes)
                    .map_err(|e| PortError::new(format!("{} is damaged: {e}", path.display())))
            })
            .transpose()
    }

    fn save_project(&mut self, project: &Project) -> Result<(), PortError> {
        check_id(&project.id)?;
        let json = serde_json::to_vec_pretty(project).map_err(|e| PortError::new(e.to_string()))?;
        Self::write_atomic(&self.project_dir(&project.id).join("project.json"), &json)
    }

    fn list_projects(&self) -> Result<Vec<String>, PortError> {
        let dir = self.root.join("projects");
        let mut ids = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| io_err("list", &dir, e))? {
            let entry = entry.map_err(|e| io_err("list", &dir, e))?;
            if let Some(name) = entry.file_name().to_str()
                && is_valid_id(name)
                && entry.path().join("project.json").is_file()
            {
                ids.push(name.to_string());
            }
        }
        ids.sort();
        Ok(ids)
    }

    fn delete_project(&mut self, id: &str) -> Result<(), PortError> {
        check_id(id)?;
        let dir = self.project_dir(id);
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_err("delete", &dir, e)),
        }
    }

    fn put(&mut self, project: &str, key: &str, bytes: &[u8]) -> Result<(), PortError> {
        check_id(project)?;
        check_key(key)?;
        Self::write_atomic(&self.project_dir(project).join("files").join(key), bytes)
    }

    fn get(&self, project: &str, key: &str) -> Result<Option<Vec<u8>>, PortError> {
        check_id(project)?;
        check_key(key)?;
        Self::read_optional(&self.project_dir(project).join("files").join(key))
    }

    fn load_queue(&self) -> Result<Vec<String>, PortError> {
        let path = self.root.join("queue.json");
        match Self::read_optional(&path)? {
            None => Ok(Vec::new()),
            Some(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| PortError::new(format!("{} is damaged: {e}", path.display()))),
        }
    }

    fn save_queue(&mut self, ids: &[String]) -> Result<(), PortError> {
        let json = serde_json::to_vec(ids).map_err(|e| PortError::new(e.to_string()))?;
        Self::write_atomic(&self.root.join("queue.json"), &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use storyfilm_domain::{Language, Source, Step};

    /// A fresh, empty folder for one test.
    fn temp_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("storyfilm-fs-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn saves_and_reopens() {
        let root = temp_root("reopen");
        let mut store = FileStore::open(&root).unwrap();
        let mut p = Project::new(
            "p1",
            "T",
            Language::Malayalam,
            Source::PastedText { text: "x".into() },
        );
        p.progress.mark_shot_done(Step::PaintImages, 2);
        store.save_project(&p).unwrap();
        store.put("p1", "image/002.bin", b"abc").unwrap();
        store.save_queue(&["p1".to_string()]).unwrap();

        // Like an app restart: open the same folder again.
        let store = FileStore::open(&root).unwrap();
        assert_eq!(store.load_project("p1").unwrap(), Some(p));
        assert_eq!(
            store.get("p1", "image/002.bin").unwrap(),
            Some(b"abc".to_vec())
        );
        assert_eq!(store.get("p1", "image/003.bin").unwrap(), None);
        assert_eq!(
            store.file_path("p1", "image/002.bin").unwrap(),
            root.join("projects/p1/files/image/002.bin")
        );
        assert!(store.file_path("p1", "../x").is_err());
        assert_eq!(store.list_projects().unwrap(), vec!["p1"]);
        assert_eq!(store.load_queue().unwrap(), vec!["p1"]);
        assert!(!root.join("projects/p1/files/image/002.tmp-write").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_keys_that_escape_the_folder() {
        let root = temp_root("escape");
        let mut store = FileStore::open(&root).unwrap();
        for key in [
            "../x",
            "/etc/passwd",
            "a//b",
            "a/./b",
            "",
            "Image.bin",
            "a\\b",
        ] {
            assert!(store.put("p1", key, b"x").is_err(), "{key}");
        }
        assert!(store.put("../p", "a.bin", b"x").is_err());
        assert!(store.load_project("P1").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn delete_removes_everything() {
        let root = temp_root("delete");
        let mut store = FileStore::open(&root).unwrap();
        let p = Project::new(
            "p1",
            "T",
            Language::Hindi,
            Source::PastedText { text: "x".into() },
        );
        store.save_project(&p).unwrap();
        store.put("p1", "a.bin", b"x").unwrap();
        store.delete_project("p1").unwrap();
        store.delete_project("p1").unwrap();
        assert_eq!(store.load_project("p1").unwrap(), None);
        assert!(store.list_projects().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
