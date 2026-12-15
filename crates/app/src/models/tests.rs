//! The model manager on the build machine: a plain directory stands in
//! for the "StoryFilm Models" folder, and two small files for the models.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use sha2::{Digest, Sha256};
use storyfilm_domain::models::ModelFile;

use super::docs::{DirDocs, Docs};
use super::store::{FolderState, Place, Store};
use super::*;
use crate::platform::DownloadDest;

fn bytes_a() -> Vec<u8> {
    (0..3000u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn bytes_b() -> Vec<u8> {
    (0..1000u32).map(|i| (i * 13 % 241) as u8).collect()
}

fn sha(b: &[u8]) -> &'static str {
    let hex: String = Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect();
    Box::leak(hex.into_boxed_str())
}

fn catalogue() -> &'static [ModelFile] {
    static FILES: OnceLock<Vec<ModelFile>> = OnceLock::new();
    FILES.get_or_init(|| {
        let file = |id, path, b: Vec<u8>| ModelFile {
            id,
            repo: "test/test",
            revision: "0",
            path,
            bytes: b.len() as u64,
            sha256: sha(&b),
            licence: "test",
        };
        vec![
            file("tiny_a", "a/model.gguf", bytes_a()),
            file("tiny_b", "b.safetensors", bytes_b()),
        ]
    })
}

struct Dirs {
    base: PathBuf,
    root: PathBuf,
    folder: PathBuf,
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn dirs(name: &str) -> (Dirs, Store) {
    let base = std::env::temp_dir().join(format!("sf-models-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("app");
    let folder = base.join("StoryFilm Models");
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let store = Store::with_files(&root, Arc::new(DirDocs), catalogue());
    (Dirs { base, root, folder }, store)
}

fn tree(d: &Dirs) -> String {
    d.folder.to_string_lossy().into_owned()
}

fn no_progress() -> impl FnMut(u64, u64) -> bool {
    |_, _| true
}

fn info(p: &std::path::Path) -> docs::Doc {
    DirDocs.info(&p.to_string_lossy()).unwrap()
}

#[test]
fn moves_downloads_into_the_folder_without_downloading() {
    let (d, store) = dirs("move");
    let app_file = d.root.join("models/tiny_a.gguf");
    std::fs::write(&app_file, bytes_a()).unwrap();
    std::fs::write(
        d.root.join("models/tiny_b.safetensors.part"),
        &bytes_b()[..100],
    )
    .unwrap();

    // Before a folder is picked: in the app's storage, downloads go there.
    let scan = store.scan();
    assert_eq!(scan.folder, FolderState::NotPicked);
    let a = scan.file("tiny_a").unwrap().clone();
    assert_eq!(a.place, Some(Place::App(app_file.clone())));
    assert_eq!(a.checked, None, "not checked yet");
    assert_eq!(scan.file("tiny_b").unwrap().partial, 100);
    assert!(matches!(
        store.download_dest(&scan, &catalogue()[0]),
        DownloadDest::App(_)
    ));
    let fv = folder_view(&scan);
    assert!(!fv.picked);
    assert_eq!(fv.to_move, 1);
    assert!(
        fv.to_move_words.contains("would be lost on uninstall"),
        "{}",
        fv.to_move_words
    );

    // The person picks the folder: downloads go there now.
    store.set_folder(&tree(&d), "StoryFilm Models").unwrap();
    let scan = store.scan();
    assert!(scan.folder.ready().is_some());
    assert_eq!(
        store.download_dest(&scan, &catalogue()[1]),
        DownloadDest::Folder {
            tree: tree(&d),
            name: "tiny_b.safetensors".into()
        }
    );

    // Move: copied with a checksum check, then the app's copy goes.
    let a = scan.file("tiny_a").unwrap().clone();
    assert!(store.copy_to_folder(&a, 0, &mut no_progress()).unwrap());
    assert!(!app_file.exists(), "the app's copy is deleted");
    assert_eq!(
        std::fs::read(d.folder.join("tiny_a.gguf")).unwrap(),
        bytes_a()
    );
    assert!(!d.folder.join("tiny_a.gguf.part").exists());
    let scan = store.scan();
    let a = scan.file("tiny_a").unwrap();
    assert!(matches!(a.place, Some(Place::Folder(_))));
    assert_eq!(a.checked, Some(true), "the copy was checked");
    assert!(a.in_app.is_none());
    assert_eq!(folder_view(&scan).to_move, 0);
}

#[test]
fn a_damaged_file_is_caught_and_nothing_is_lost() {
    let (d, store) = dirs("damaged");
    let app_file = d.root.join("models/tiny_a.gguf");
    let mut wrong = bytes_a();
    wrong[10] ^= 1;
    std::fs::write(&app_file, &wrong).unwrap();
    store.set_folder(&tree(&d), "StoryFilm Models").unwrap();
    let a = store.scan().file("tiny_a").unwrap().clone();
    let e = store.copy_to_folder(&a, 0, &mut no_progress()).unwrap_err();
    assert!(e.contains("came out wrong"), "{e}");
    assert!(app_file.exists(), "the original stays");
    assert!(
        std::fs::read_dir(&d.folder).unwrap().next().is_none(),
        "no half copy left"
    );

    // Checking it says so, and the engines refuse it.
    let a = store.scan().file("tiny_a").unwrap().clone();
    assert_eq!(store.check(&a, &mut no_progress()).unwrap(), Some(false));
    assert_eq!(store.scan().file("tiny_a").unwrap().checked, Some(false));
    let e = ensure_checked_with(&store, &["tiny_a"], &mut |_, _, _| true).unwrap_err();
    assert!(e.contains("checksum differs"), "{e}");
}

#[test]
fn every_file_is_checked_once() {
    let (d, store) = dirs("once");
    let file = d.root.join("models/tiny_a.gguf");
    std::fs::write(&file, bytes_a()).unwrap();
    let mut calls = 0;
    assert!(
        ensure_checked_with(&store, &["tiny_a"], &mut |_, _, _| {
            calls += 1;
            true
        })
        .unwrap()
    );
    assert!(calls > 0);
    let mut again = 0;
    assert!(
        ensure_checked_with(&store, &["tiny_a"], &mut |_, _, _| {
            again += 1;
            true
        })
        .unwrap()
    );
    assert_eq!(again, 0, "a checked file is not read again");

    // Changed on disk (new time): to be checked again.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert_eq!(store.scan().file("tiny_a").unwrap().checked, None);

    // Stopping a check is not an error.
    assert!(!ensure_checked_with(&store, &["tiny_a"], &mut |_, _, _| false).unwrap());
}

#[test]
fn picked_files_are_used_where_they_are() {
    let (d, store) = dirs("link");
    let elsewhere = d.base.join("Download");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let good = elsewhere.join("my copy.safetensors");
    std::fs::write(&good, bytes_b()).unwrap();
    let f = store
        .link(&info(&good), &mut no_progress())
        .unwrap()
        .unwrap();
    assert_eq!(f.id, "tiny_b");
    let scan = store.scan();
    let b = scan.file("tiny_b").unwrap();
    assert!(matches!(&b.place, Some(Place::Linked(l)) if l.name == "my copy.safetensors"));
    assert_eq!(b.checked, Some(true));

    // Same size, other content: refused. Other size: refused.
    let mut other = bytes_b();
    other[0] ^= 1;
    let same_size = elsewhere.join("other.bin");
    std::fs::write(&same_size, &other).unwrap();
    let e = store
        .link(&info(&same_size), &mut no_progress())
        .unwrap_err();
    assert!(e.contains("not its checksum"), "{e}");
    let odd = elsewhere.join("odd.bin");
    std::fs::write(&odd, b"12345").unwrap();
    let e = store.link(&info(&odd), &mut no_progress()).unwrap_err();
    assert!(e.contains("not one of StoryFilm's model files"), "{e}");

    // The engine reads the picked file in place, through an open file.
    let opened = store.open_for_engine(b).unwrap();
    assert!(
        opened.path.starts_with("/proc/self/fd/"),
        "{}",
        opened.path.display()
    );
    assert_eq!(std::fs::read(&opened.path).unwrap(), bytes_b());

    // "Save to phone" copies it into the folder and forgets the link; the
    // picked file itself stays.
    store.set_folder(&tree(&d), "StoryFilm Models").unwrap();
    let b = store.scan().file("tiny_b").unwrap().clone();
    assert!(store.copy_to_folder(&b, 0, &mut no_progress()).unwrap());
    assert!(good.exists());
    assert!(store.load().links.is_empty());
    assert!(matches!(
        store.scan().file("tiny_b").unwrap().place,
        Some(Place::Folder(_))
    ));
}

#[test]
fn delete_removes_copies_and_forgets_picked_files() {
    let (d, store) = dirs("delete");
    store.set_folder(&tree(&d), "StoryFilm Models").unwrap();
    std::fs::write(d.folder.join("tiny_a.gguf"), bytes_a()).unwrap();
    std::fs::write(d.folder.join("tiny_a.gguf.part"), b"x").unwrap();
    std::fs::write(d.root.join("models/tiny_a.gguf"), bytes_a()).unwrap();
    let picked = d.base.join("picked.safetensors");
    std::fs::write(&picked, bytes_b()).unwrap();
    store.link(&info(&picked), &mut no_progress()).unwrap();

    store.delete(&catalogue()[0]).unwrap();
    store.delete(&catalogue()[1]).unwrap();
    assert!(std::fs::read_dir(&d.folder).unwrap().next().is_none());
    assert!(!d.root.join("models/tiny_a.gguf").exists());
    assert!(picked.exists(), "a picked file is only forgotten");
    assert!(store.scan().files.iter().all(|f| f.place.is_none()));
}

#[test]
fn a_folder_android_no_longer_allows_is_picked_again() {
    let (d, store) = dirs("lost");
    store.set_folder(&tree(&d), "StoryFilm Models").unwrap();
    std::fs::remove_dir_all(&d.folder).unwrap();
    let scan = store.scan();
    assert!(matches!(scan.folder, FolderState::Lost(_)));
    let fv = folder_view(&scan);
    assert!(!fv.picked);
    assert!(fv.words.contains("again"), "{}", fv.words);
    assert!(matches!(
        store.download_dest(&scan, &catalogue()[0]),
        DownloadDest::App(_)
    ));
}

#[test]
fn the_folder_copy_wins_and_the_second_copy_can_go() {
    let (d, store) = dirs("both");
    store.set_folder(&tree(&d), "StoryFilm Models").unwrap();
    std::fs::write(d.folder.join("tiny_a.gguf"), bytes_a()).unwrap();
    std::fs::write(d.root.join("models/tiny_a.gguf"), bytes_a()).unwrap();
    let a = store.scan().file("tiny_a").unwrap().clone();
    assert!(matches!(a.place, Some(Place::Folder(_))));
    assert!(a.in_app.is_some());
    // "Move my downloads" checks the folder copy, then deletes the other.
    assert!(store.copy_to_folder(&a, 0, &mut no_progress()).unwrap());
    assert!(!d.root.join("models/tiny_a.gguf").exists());
    assert_eq!(store.scan().file("tiny_a").unwrap().checked, Some(true));
}

#[test]
fn the_real_catalogue_reads_on_this_phone() {
    // Every catalogue model gets a line on the Models page.
    let base = std::env::temp_dir().join(format!("sf-models-real-{}", std::process::id()));
    let store = Store::new(&base, Arc::new(DirDocs));
    let scan = store.scan();
    for c in models::CANDIDATES {
        let v = model_view(c, &scan, None);
        assert_eq!(v.state, "Not on the phone.");
        assert!(!v.on_phone && !v.loaded && !v.can_save);
    }
    let _ = std::fs::remove_dir_all(&base);
}
