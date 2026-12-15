//! Where each model file is, whether its checksum was checked, and the
//! work on files: checking, moving into the folder, linking a picked file,
//! deleting, and opening for an engine.
//!
//! A model file can be in three places (the first one found is used):
//! 1. the "StoryFilm Models" folder the person picked (stays after an
//!    uninstall),
//! 2. a file picked with "Use from phone" (used where it is),
//! 3. the app's own storage (gone after an uninstall).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use storyfilm_domain::models::{self, ModelFile};

use super::docs::{Doc, Docs, Mode};
use crate::platform::DownloadDest;

/// The store's memory, in the app's files.
pub const STATE_FILE: &str = "models.json";
/// Keep this much free when copying a file into the folder.
const COPY_SPARE: u64 = 200_000_000;
const CHUNK: usize = 4 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    /// Android's tree uri (a directory path on the build machine).
    pub tree: String,
    pub name: String,
}

/// A checksum check of one file, valid while size and time are the same.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub size: u64,
    pub modified: u64,
    pub ok: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub folder: Option<Folder>,
    /// Files picked with "Use from phone", by model file id.
    pub links: BTreeMap<String, Doc>,
    /// Checksum checks, by uri or path.
    pub checks: BTreeMap<String, Check>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Folder(Doc),
    Linked(Doc),
    App(PathBuf),
}

impl Place {
    /// The key of its checksum check.
    pub fn key(&self) -> String {
        match self {
            Place::Folder(d) | Place::Linked(d) => d.uri.clone(),
            Place::App(p) => p.to_string_lossy().into_owned(),
        }
    }

    pub fn words(&self) -> String {
        match self {
            Place::Folder(_) => "in StoryFilm Models".into(),
            Place::Linked(d) => format!("used where it is ({})", d.name),
            Place::App(_) => "in the app's storage (gone if you uninstall)".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderState {
    NotPicked,
    Ready(Folder),
    /// Picked before, but Android no longer lets the app use it (after a
    /// reinstall, or the folder was deleted). Pick it again.
    Lost(Folder),
}

impl FolderState {
    pub fn ready(&self) -> Option<&Folder> {
        match self {
            FolderState::Ready(f) => Some(f),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileState {
    pub file: &'static ModelFile,
    pub place: Option<Place>,
    /// A complete copy in the app's storage (to move into the folder).
    pub in_app: Option<PathBuf>,
    /// Bytes of a half-done download where the next download goes.
    pub partial: u64,
    /// The checksum check of `place`: `None` when not checked yet.
    pub checked: Option<bool>,
}

impl FileState {
    pub fn is_ready(&self) -> bool {
        self.place.is_some()
    }
    /// Bytes on the phone (whole file, or the half-done part).
    pub fn have(&self) -> u64 {
        if self.place.is_some() {
            self.file.bytes
        } else {
            self.partial.min(self.file.bytes)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scan {
    pub folder: FolderState,
    pub files: Vec<FileState>,
}

impl Scan {
    pub fn file(&self, id: &str) -> Option<&FileState> {
        self.files.iter().find(|f| f.file.id == id)
    }
}

/// A model file opened for an engine. Keep it until the engine is freed:
/// a picked file is read through the open descriptor behind `path`.
#[derive(Debug)]
pub struct EngineFile {
    pub path: PathBuf,
    _open: Option<File>,
}

/// `(bytes done, bytes in all)`; return false to stop.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;

pub struct Store {
    root: PathBuf,
    docs: Arc<dyn Docs>,
    /// The model files it knows (the catalogue; small ones in tests).
    files: &'static [ModelFile],
}

fn modified_ms(path: &Path) -> u64 {
    path.metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn len(path: &Path) -> Option<u64> {
    path.metadata()
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

fn part_name(file: &ModelFile) -> String {
    format!("{}.part", file.local_name())
}

/// Reads `input` to the end, hashing (and copying to `out`). `None` when
/// stopped.
fn pump(
    input: &mut dyn Read,
    mut out: Option<&mut dyn Write>,
    total: u64,
    progress: Progress<'_>,
) -> Result<Option<(String, u64)>, String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("Could not read the file: {e}")),
        };
        hash.update(&buf[..n]);
        if let Some(o) = out.as_deref_mut() {
            o.write_all(&buf[..n])
                .map_err(|e| format!("Could not write the copy: {e}"))?;
        }
        done += n as u64;
        if !progress(done, total) {
            return Ok(None);
        }
    }
    if let Some(o) = out {
        o.flush()
            .map_err(|e| format!("Could not write the copy: {e}"))?;
    }
    let hex = hash
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(Some((hex, done)))
}

impl Store {
    /// `root` is the app's folder for its own files (models are in
    /// `root/models`).
    pub fn new(root: &Path, docs: Arc<dyn Docs>) -> Self {
        Self::with_files(root, docs, models::FILES)
    }

    pub fn with_files(root: &Path, docs: Arc<dyn Docs>, files: &'static [ModelFile]) -> Self {
        Self {
            root: root.to_path_buf(),
            docs,
            files,
        }
    }

    pub fn docs(&self) -> &dyn Docs {
        self.docs.as_ref()
    }

    pub fn app_dir(&self) -> PathBuf {
        self.root.join("models")
    }

    fn app_path(&self, file: &ModelFile) -> PathBuf {
        self.app_dir().join(file.local_name())
    }

    fn state_path(&self) -> PathBuf {
        self.root.join(STATE_FILE)
    }

    pub fn load(&self) -> Saved {
        std::fs::read_to_string(self.state_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, s: &Saved) -> Result<(), String> {
        std::fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let tmp = self.state_path().with_extension("json.tmp");
        let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, text)
            .and_then(|()| std::fs::rename(&tmp, self.state_path()))
            .map_err(|e| format!("Could not save the model list: {e}"))
    }

    fn update(&self, f: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut s = self.load();
        f(&mut s);
        self.save(&s)
    }

    /// Remembers the folder the person picked.
    pub fn set_folder(&self, tree: &str, name: &str) -> Result<(), String> {
        self.update(|s| {
            s.folder = Some(Folder {
                tree: tree.into(),
                name: name.into(),
            });
        })
    }

    pub fn folder_state(&self, saved: &Saved) -> FolderState {
        match &saved.folder {
            None => FolderState::NotPicked,
            Some(f) => match self.docs.folder_access(&f.tree) {
                Some(name) => FolderState::Ready(Folder {
                    tree: f.tree.clone(),
                    name,
                }),
                None => FolderState::Lost(f.clone()),
            },
        }
    }

    /// Looks where every catalogue file is.
    pub fn scan(&self) -> Scan {
        let saved = self.load();
        let folder = self.folder_state(&saved);
        let listed: Vec<Doc> = folder
            .ready()
            .and_then(|f| match self.docs.list(&f.tree) {
                Ok(l) => Some(l),
                Err(e) => {
                    log::warn!("models folder: {e}");
                    None
                }
            })
            .unwrap_or_default();
        let named = |name: &str| listed.iter().find(|d| d.name == name);
        let files = self
            .files
            .iter()
            .map(|file| {
                let app = self.app_path(file);
                let in_app = (len(&app) == Some(file.bytes)).then_some(app.clone());
                let in_folder = named(&file.local_name())
                    .filter(|d| d.size == file.bytes)
                    .cloned();
                let linked = saved.links.get(file.id).and_then(|l| {
                    self.docs
                        .info(&l.uri)
                        .ok()
                        .filter(|d| d.size == file.bytes)
                        .map(|d| Doc {
                            uri: l.uri.clone(),
                            ..d
                        })
                });
                let place = in_folder
                    .map(Place::Folder)
                    .or(linked.map(Place::Linked))
                    .or(in_app.clone().map(Place::App));
                let partial = if folder.ready().is_some() {
                    named(&part_name(file)).map_or(0, |d| d.size)
                } else {
                    len(&PathBuf::from(format!("{}.part", app.display()))).unwrap_or(0)
                };
                let checked = place.as_ref().and_then(|p| {
                    let (size, modified) = self.stamp(p);
                    saved
                        .checks
                        .get(&p.key())
                        .filter(|c| c.size == size && c.modified == modified)
                        .map(|c| c.ok)
                });
                FileState {
                    file,
                    place,
                    in_app,
                    partial,
                    checked,
                }
            })
            .collect();
        Scan { folder, files }
    }

    fn stamp(&self, place: &Place) -> (u64, u64) {
        match place {
            Place::Folder(d) | Place::Linked(d) => (d.size, d.modified),
            Place::App(p) => (len(p).unwrap_or(0), modified_ms(p)),
        }
    }

    /// Where a download of `file` goes: the folder when picked.
    pub fn download_dest(&self, scan: &Scan, file: &ModelFile) -> DownloadDest {
        match scan.folder.ready() {
            Some(f) => DownloadDest::Folder {
                tree: f.tree.clone(),
                name: file.local_name(),
            },
            None => DownloadDest::App(self.app_path(file)),
        }
    }

    fn record(&self, place: &Place, ok: bool) -> Result<(), String> {
        let (size, modified) = self.stamp(place);
        self.update(|s| {
            s.checks.insert(place.key(), Check { size, modified, ok });
        })
    }

    /// A download finished (Android checked its SHA-256 already).
    pub fn downloaded(&self, file: &ModelFile) -> Result<(), String> {
        let scan = self.scan();
        match scan.file(file.id).and_then(|f| f.place.clone()) {
            Some(p) => self.record(&p, true),
            None => Err(format!(
                "{} is not where it was downloaded",
                file.local_name()
            )),
        }
    }

    fn open_read(&self, place: &Place) -> Result<File, String> {
        match place {
            Place::Folder(d) | Place::Linked(d) => self.docs.open(&d.uri, Mode::Read),
            Place::App(p) => File::open(p).map_err(|e| format!("{}: {e}", p.display())),
        }
    }

    /// Checks the file's SHA-256. `Ok(None)` when stopped.
    pub fn check(&self, state: &FileState, progress: Progress<'_>) -> Result<Option<bool>, String> {
        let place = state
            .place
            .as_ref()
            .ok_or_else(|| format!("{} is not on the phone", state.file.local_name()))?;
        let mut f = self.open_read(place)?;
        let Some((hex, n)) = pump(&mut f, None, state.file.bytes, progress)? else {
            return Ok(None);
        };
        let ok = hex == state.file.sha256 && n == state.file.bytes;
        self.record(place, ok)?;
        Ok(Some(ok))
    }

    /// Copies `state`'s file into the folder (checking the copy's
    /// checksum), then deletes the app's copy and forgets a picked file.
    /// The file the person picked with "Use from phone" itself stays.
    /// `Ok(false)` when stopped.
    pub fn copy_to_folder(
        &self,
        state: &FileState,
        free_bytes: u64,
        progress: Progress<'_>,
    ) -> Result<bool, String> {
        let file = state.file;
        let scan = self.scan();
        let folder = scan
            .folder
            .ready()
            .ok_or("Pick the StoryFilm Models folder first.")?
            .clone();
        let source = match (&state.place, &state.in_app) {
            (Some(Place::Folder(_)), Some(app)) => Place::App(app.clone()),
            (Some(Place::Folder(_)), None) => return Ok(true),
            (Some(p), _) => p.clone(),
            (None, _) => return Err(format!("{} is not on the phone", file.local_name())),
        };
        let already = scan.file(file.id).and_then(|f| match &f.place {
            Some(Place::Folder(d)) => Some(d.clone()),
            _ => None,
        });
        if already.is_none() {
            if free_bytes > 0 && free_bytes < file.bytes + COPY_SPARE {
                return Err(format!(
                    "Not enough free space to copy {} ({} needed).",
                    file.local_name(),
                    super::gb(file.bytes + COPY_SPARE)
                ));
            }
            let part = part_name(file);
            if let Some(old) = self.docs.find(&folder.tree, &part)? {
                self.docs.delete(&old.uri)?;
            }
            let uri = self.docs.create(&folder.tree, &part)?;
            let copied = (|| -> Result<Option<String>, String> {
                let mut input = self.open_read(&source)?;
                let mut out = self.docs.open(&uri, Mode::Write)?;
                let Some((hex, n)) = pump(&mut input, Some(&mut out), file.bytes, progress)? else {
                    return Ok(None);
                };
                out.sync_all()
                    .map_err(|e| format!("Could not finish the copy: {e}"))?;
                Ok(Some(if n == file.bytes { hex } else { String::new() }))
            })();
            match copied {
                Ok(Some(hex)) if hex == file.sha256 => {}
                Ok(Some(_)) => {
                    let _ = self.docs.delete(&uri);
                    return Err(format!(
                        "The copy of {} came out wrong (checksum). Nothing was deleted.",
                        file.local_name()
                    ));
                }
                Ok(None) => {
                    let _ = self.docs.delete(&uri);
                    return Ok(false);
                }
                Err(e) => {
                    let _ = self.docs.delete(&uri);
                    return Err(e);
                }
            }
            if let Some(old) = self.docs.find(&folder.tree, &file.local_name())? {
                self.docs.delete(&old.uri)?;
            }
            let uri = self.docs.rename(&uri, &file.local_name())?;
            let doc = self.docs.info(&uri)?;
            self.record(&Place::Folder(doc), true)?;
        } else if let Some(doc) = &already {
            // The folder has it already: make sure it is right before the
            // other copy goes.
            let s = FileState {
                place: Some(Place::Folder(doc.clone())),
                checked: scan.file(file.id).and_then(|f| f.checked),
                ..state.clone()
            };
            if s.checked != Some(true) {
                match self.check(&s, progress)? {
                    Some(true) => {}
                    Some(false) => {
                        return Err(format!(
                            "{} in the folder is damaged (checksum). Delete it and try again.",
                            file.local_name()
                        ));
                    }
                    None => return Ok(false),
                }
            }
        }
        // The folder copy is right: the others go.
        if let Some(app) = &state.in_app {
            std::fs::remove_file(app)
                .map_err(|e| format!("Copied, but could not delete the app's copy: {e}"))?;
            self.forget_check(&app.to_string_lossy());
        }
        if let Some(Place::Linked(d)) = &state.place {
            self.forget_link(file.id, &d.uri);
        }
        Ok(true)
    }

    fn forget_check(&self, key: &str) {
        let _ = self.update(|s| {
            s.checks.remove(key);
        });
    }

    fn forget_link(&self, id: &str, uri: &str) {
        self.docs.release(uri);
        let _ = self.update(|s| {
            s.links.remove(id);
            s.checks.remove(uri);
        });
    }

    /// "Use from phone": finds which model file `doc` is (by size, then
    /// SHA-256) and uses it where it is. `Ok(None)` when stopped.
    pub fn link(
        &self,
        doc: &Doc,
        progress: Progress<'_>,
    ) -> Result<Option<&'static ModelFile>, String> {
        let same_size: Vec<&'static ModelFile> =
            self.files.iter().filter(|f| f.bytes == doc.size).collect();
        if same_size.is_empty() {
            return Err(format!(
                "{} is not one of StoryFilm's model files (no model file has its size).",
                doc.name
            ));
        }
        let mut f = self.docs.open(&doc.uri, Mode::Read)?;
        let Some((hex, _)) = pump(&mut f, None, doc.size, progress)? else {
            return Ok(None);
        };
        let Some(file) = same_size.into_iter().find(|f| f.sha256 == hex) else {
            return Err(format!(
                "{} has the size of a model file but not its checksum: it is another version or damaged.",
                doc.name
            ));
        };
        self.update(|s| {
            s.links.insert(file.id.into(), doc.clone());
            s.checks.insert(
                doc.uri.clone(),
                Check {
                    size: doc.size,
                    modified: doc.modified,
                    ok: true,
                },
            );
        })?;
        Ok(Some(file))
    }

    /// Deletes the file everywhere: folder, app storage, half-done parts.
    /// A file picked with "Use from phone" is only forgotten (it stays).
    pub fn delete(&self, file: &ModelFile) -> Result<(), String> {
        let scan = self.scan();
        let saved = self.load();
        if let Some(f) = scan.folder.ready() {
            for name in [file.local_name(), part_name(file)] {
                if let Some(d) = self.docs.find(&f.tree, &name)? {
                    self.docs.delete(&d.uri)?;
                    self.forget_check(&d.uri);
                }
            }
        }
        let app = self.app_path(file);
        for p in [
            app.clone(),
            PathBuf::from(format!("{}.part", app.display())),
        ] {
            match std::fs::remove_file(&p) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("Could not delete {}: {e}", p.display()));
                }
                _ => self.forget_check(&p.to_string_lossy()),
            }
        }
        if let Some(l) = saved.links.get(file.id) {
            self.forget_link(file.id, &l.uri);
        }
        Ok(())
    }

    /// Opens the file for an engine. Picked files and files in the folder
    /// are read in place through "/proc/self/fd/N".
    pub fn open_for_engine(&self, state: &FileState) -> Result<EngineFile, String> {
        match &state.place {
            None => Err(format!("{} is not on the phone", state.file.local_name())),
            Some(Place::App(p)) => Ok(EngineFile {
                path: p.clone(),
                _open: None,
            }),
            Some(p) => {
                let f = self.open_read(p)?;
                Ok(EngineFile {
                    path: fd_path(&f),
                    _open: Some(f),
                })
            }
        }
    }
}

/// "/proc/self/fd/N" for an open file: how engines read it in place.
#[cfg(unix)]
pub fn fd_path(f: &File) -> PathBuf {
    use std::os::fd::AsRawFd;
    PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()))
}

#[cfg(not(unix))]
pub fn fd_path(_f: &File) -> PathBuf {
    PathBuf::from("unsupported")
}
