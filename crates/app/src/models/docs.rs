//! Files in the "StoryFilm Models" folder and files the person picked,
//! through Android's Storage Access Framework (`ModelFolder.kt`). The
//! build machine uses a plain folder instead ([`DirDocs`]), so the model
//! manager's logic is tested there.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::platform::Platform;

/// One file: a content uri (or a path, on the build machine), its name,
/// size in bytes and last change (ms since 1970).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doc {
    pub uri: String,
    pub name: String,
    pub size: u64,
    pub modified: u64,
}

/// How a file is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Read,
    /// Write from the start, cutting what was there.
    Write,
}

pub trait Docs: Send + Sync {
    /// The folder's name, if it is there and the app may use it.
    fn folder_access(&self, tree: &str) -> Option<String>;
    /// Files directly in the folder.
    fn list(&self, tree: &str) -> Result<Vec<Doc>, String>;
    fn info(&self, uri: &str) -> Result<Doc, String>;
    fn open(&self, uri: &str, mode: Mode) -> Result<File, String>;
    /// Makes an empty file called `name` in the folder; returns its uri.
    fn create(&self, tree: &str, name: &str) -> Result<String, String>;
    /// Returns the new uri.
    fn rename(&self, uri: &str, name: &str) -> Result<String, String>;
    fn delete(&self, uri: &str) -> Result<(), String>;
    /// Stops using a file picked with "Use from phone" (the file stays).
    fn release(&self, uri: &str);

    /// The file in the folder called `name`.
    fn find(&self, tree: &str, name: &str) -> Result<Option<Doc>, String> {
        Ok(self.list(tree)?.into_iter().find(|d| d.name == name))
    }
}

/// Android: the bridge to `ModelFolder.kt`.
pub struct PlatformDocs(pub Arc<dyn Platform>);

impl PlatformDocs {
    fn ask(&self, command: &str, args: Value) -> Result<Value, String> {
        self.0.bridge(command, args)
    }
}

/// Takes ownership of a file descriptor Android handed over
/// (`ParcelFileDescriptor.detachFd`).
#[cfg(unix)]
#[allow(unsafe_code)]
fn file_from_fd(fd: i64) -> Result<File, String> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let fd = i32::try_from(fd).map_err(|_| "bad file descriptor".to_string())?;
    if fd < 0 {
        return Err("bad file descriptor".into());
    }
    // SAFETY: Kotlin detached this descriptor for us: it is open, and
    // nothing else will close it.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

#[cfg(not(unix))]
fn file_from_fd(_fd: i64) -> Result<File, String> {
    Err("file descriptors work on the phone only".into())
}

impl Docs for PlatformDocs {
    fn folder_access(&self, tree: &str) -> Option<String> {
        let v = self.ask("folder_check", json!({ "tree": tree })).ok()?;
        if v.get("access").and_then(Value::as_bool) == Some(true) {
            Some(
                v.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("folder")
                    .to_string(),
            )
        } else {
            None
        }
    }
    fn list(&self, tree: &str) -> Result<Vec<Doc>, String> {
        serde_json::from_value(self.ask("folder_list", json!({ "tree": tree }))?)
            .map_err(|e| format!("bad folder list: {e}"))
    }
    fn info(&self, uri: &str) -> Result<Doc, String> {
        serde_json::from_value(self.ask("doc_info", json!({ "uri": uri }))?)
            .map_err(|e| format!("bad file info: {e}"))
    }
    fn open(&self, uri: &str, mode: Mode) -> Result<File, String> {
        let mode = match mode {
            Mode::Read => "r",
            Mode::Write => "wt",
        };
        let fd = self
            .ask("doc_open", json!({ "uri": uri, "mode": mode }))?
            .as_i64()
            .ok_or("Android gave no file descriptor")?;
        file_from_fd(fd)
    }
    fn create(&self, tree: &str, name: &str) -> Result<String, String> {
        self.ask("doc_create", json!({ "tree": tree, "name": name }))?
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "Android gave no file".into())
    }
    fn rename(&self, uri: &str, name: &str) -> Result<String, String> {
        self.ask("doc_rename", json!({ "uri": uri, "name": name }))?
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "Android gave no file".into())
    }
    fn delete(&self, uri: &str) -> Result<(), String> {
        self.ask("doc_delete", json!({ "uri": uri })).map(|_| ())
    }
    fn release(&self, uri: &str) {
        let _ = self.ask("doc_release", json!({ "uri": uri }));
    }
}

/// The build machine: the "folder" is a directory and a uri is a path.
pub struct DirDocs;

fn modified_ms(m: &std::fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn doc_of(path: &Path) -> Result<Doc, String> {
    let m = path
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Doc {
        uri: path.to_string_lossy().into_owned(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size: m.len(),
        modified: modified_ms(&m),
    })
}

impl Docs for DirDocs {
    fn folder_access(&self, tree: &str) -> Option<String> {
        let p = Path::new(tree);
        p.is_dir()
            .then(|| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .flatten()
    }
    fn list(&self, tree: &str) -> Result<Vec<Doc>, String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(tree).map_err(|e| format!("{tree}: {e}"))? {
            let p = e.map_err(|e| e.to_string())?.path();
            if p.is_file() {
                out.push(doc_of(&p)?);
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
    fn info(&self, uri: &str) -> Result<Doc, String> {
        doc_of(Path::new(uri))
    }
    fn open(&self, uri: &str, mode: Mode) -> Result<File, String> {
        match mode {
            Mode::Read => File::open(uri),
            Mode::Write => File::create(uri),
        }
        .map_err(|e| format!("{uri}: {e}"))
    }
    fn create(&self, tree: &str, name: &str) -> Result<String, String> {
        let p = PathBuf::from(tree).join(name);
        if p.exists() {
            return Err(format!("{name} is already there"));
        }
        File::create(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(p.to_string_lossy().into_owned())
    }
    fn rename(&self, uri: &str, name: &str) -> Result<String, String> {
        let to = Path::new(uri).with_file_name(name);
        std::fs::rename(uri, &to).map_err(|e| format!("{uri}: {e}"))?;
        Ok(to.to_string_lossy().into_owned())
    }
    fn delete(&self, uri: &str) -> Result<(), String> {
        std::fs::remove_file(uri).map_err(|e| format!("{uri}: {e}"))
    }
    fn release(&self, _uri: &str) {}
}
