//! The emulator test of the model manager (ci/emulator-test.sh). It uses
//! the real Android folder picker (the script taps "Use this folder"),
//! then proves on a real phone system that:
//! - llama.cpp and stable-diffusion.cpp read files in the picked folder in
//!   place (no second copy), and how they opened them;
//! - a file in the app's storage moves into the folder, checked, and the
//!   old copy is deleted (no download);
//! - a download goes straight into the folder;
//! - files can be made and deleted in the folder.
//!
//! Each result is one log line starting "model test:"; the script checks
//! them. The small test files are not models StoryFilm uses.

use std::io::Write;
use std::sync::Arc;

use storyfilm_adapter_engines::{Llm, read_check};
use storyfilm_domain::models::ModelFile;

use super::docs::{Docs, Mode, PlatformDocs};
use super::store::{Place, Store};
use super::{Ctx, pick_folder};
use crate::speedtest::{self, Update, plan::FilePlan};

/// The tiny story model the script puts in the folder (ggml-org/models).
pub const TINY_LLM: &str = "stories260K.gguf";
pub const TINY_LLM_SHA: &str = "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d";
/// A small safetensors file the script makes.
pub const TINY_PICTURE: &str = "tiny.safetensors";

fn tiny(id: &'static str, bytes: u64) -> ModelFile {
    ModelFile {
        id,
        repo: "ggml-org/models",
        revision: "499bc8821c6b12b4e53c5bffcb21ec206f212d81",
        path: "tinyllamas/stories260K.gguf",
        bytes,
        sha256: TINY_LLM_SHA,
        licence: "MIT",
    }
}

fn say(line: String) {
    log::info!("model test: {line}");
    super::set_detail(-1.0, line);
}

/// Runs every check; the result line counts the problems.
pub fn run(ctx: &Ctx) -> Result<String, String> {
    let mut problems = Vec::new();
    let mut check = |what: &str, r: Result<String, String>| match r {
        Ok(words) => say(format!("{what}: OK: {words}")),
        Err(e) => {
            say(format!("{what}: FAILED: {e}"));
            problems.push(what.to_string());
        }
    };

    // 1. The folder, through the real picker.
    // The test starts with the app; the picker needs its screen to be
    // open, so wait for it (a person's tap always has it).
    let mut picked = pick_folder(ctx);
    for _ in 0..30 {
        match &picked {
            Err(e) if e.contains("open StoryFilm first") => {
                std::thread::sleep(std::time::Duration::from_millis(500));
                picked = pick_folder(ctx);
            }
            _ => break,
        }
    }
    say(format!("folder picker: {picked:?}"));
    let saved = ctx.store.load();
    let Some(folder) = ctx.store.folder_state(&saved).ready().cloned() else {
        return Err("no folder picked".into());
    };
    let docs = PlatformDocs(ctx.platform.clone());
    let listed = docs.list(&folder.tree)?;
    say(format!(
        "folder \"{}\" has: {}",
        folder.name,
        listed
            .iter()
            .map(|d| format!("{} ({} bytes)", d.name, d.size))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let find = |name: &str| {
        listed
            .iter()
            .find(|d| d.name == name)
            .cloned()
            .ok_or_else(|| format!("{name} is not in the folder"))
    };

    // 2. llama.cpp reads the picked file in place.
    check(
        "llama.cpp reads a file in the folder in place",
        (|| {
            let doc = find(TINY_LLM)?;
            let file = docs.open(&doc.uri, Mode::Read)?;
            let path = super::store::fd_path(&file);
            let mut llm = Llm::load(&path, 256, 2).map_err(|e| e.0)?;
            let answer = llm
                .generate("Once upon a time", None, 12, 0.0, 1, &mut |_| true)
                .map_err(|e| e.0)?;
            Ok(format!(
                "{} via {}; {}; wrote \"{}\"",
                doc.name,
                path.display(),
                llm.fd_counts().words(),
                answer.text.trim().replace('\n', " ")
            ))
        })(),
    );

    // 3. stable-diffusion.cpp reads the picked file in place.
    check(
        "stable-diffusion.cpp reads a file in the folder in place",
        (|| {
            let doc = find(TINY_PICTURE)?;
            let file = docs.open(&doc.uri, Mode::Read)?;
            let path = super::store::fd_path(&file);
            let scratch = ctx.root.join("readcheck.gguf");
            let counts = read_check(&path, &scratch).map_err(|e| e.0)?;
            Ok(format!(
                "{} via {}; {}",
                doc.name,
                path.display(),
                counts.words()
            ))
        })(),
    );

    // 4. A checksum of a file in the folder.
    check(
        "checksum of a file in the folder",
        (|| {
            let doc = find(TINY_LLM)?;
            let files: &'static [ModelFile] = Box::leak(Box::new([tiny("stories260K", doc.size)]));
            let store = Store::with_files(
                &ctx.root,
                Arc::new(PlatformDocs(ctx.platform.clone())),
                files,
            );
            let scan = store.scan();
            let state = scan.file("stories260K").ok_or("not found")?;
            match store.check(state, &mut |_, _| true)? {
                Some(true) => Ok(format!("{TINY_LLM} matches {TINY_LLM_SHA}")),
                other => Err(format!("checksum result {other:?}")),
            }
        })(),
    );

    // 5. A file in the app's storage moves into the folder.
    check(
        "move from the app's storage into the folder",
        (|| {
            let doc = find(TINY_LLM)?;
            let files: &'static [ModelFile] =
                Box::leak(Box::new([tiny("moved_stories", doc.size)]));
            let store = Store::with_files(
                &ctx.root,
                Arc::new(PlatformDocs(ctx.platform.clone())),
                files,
            );
            let app_file = store.app_dir().join("moved_stories.gguf");
            std::fs::create_dir_all(store.app_dir()).map_err(|e| e.to_string())?;
            let mut from = docs.open(&doc.uri, Mode::Read)?;
            let mut to = std::fs::File::create(&app_file).map_err(|e| e.to_string())?;
            std::io::copy(&mut from, &mut to).map_err(|e| e.to_string())?;
            drop(to);
            let state = store
                .scan()
                .file("moved_stories")
                .cloned()
                .ok_or("not found")?;
            if !matches!(state.place, Some(Place::App(_))) {
                return Err(format!("not in the app's storage first: {:?}", state.place));
            }
            if !store.copy_to_folder(&state, 0, &mut |_, _| true)? {
                return Err("stopped".into());
            }
            let after = store
                .scan()
                .file("moved_stories")
                .cloned()
                .ok_or("not found")?;
            match (&after.place, after.checked, app_file.exists()) {
                (Some(Place::Folder(d)), Some(true), false) => Ok(format!(
                    "{} is in the folder, checksum OK, the app's copy is deleted",
                    d.name
                )),
                other => Err(format!("after the move: {other:?}")),
            }
        })(),
    );

    // 6. A download goes straight into the folder.
    check(
        "download into the folder",
        (|| {
            let doc = find(TINY_LLM)?;
            let file: &'static ModelFile =
                Box::leak(Box::new(tiny("downloaded_stories", doc.size)));
            let plan = FilePlan {
                file,
                dest: crate::platform::DownloadDest::Folder {
                    tree: folder.tree.clone(),
                    name: file.local_name(),
                },
                have: 0,
            };
            let sink: speedtest::Sink = Arc::new(|u| {
                if let Update::Status(w) = u {
                    log::info!("model test: {w}");
                }
            });
            speedtest::download(ctx.platform.as_ref(), &plan, &ctx.stop, &sink)?
                .ok_or("stopped")?;
            let got = docs
                .find(&folder.tree, &file.local_name())?
                .ok_or("the downloaded file is not in the folder")?;
            if docs
                .find(&folder.tree, &format!("{}.part", file.local_name()))?
                .is_some()
            {
                return Err("a .part file was left".into());
            }
            Ok(format!(
                "{} ({} bytes), checksum checked by the downloader",
                got.name, got.size
            ))
        })(),
    );

    // 7. Make a file in the folder, write it, delete it.
    check(
        "make and delete a file in the folder",
        (|| {
            let uri = docs.create(&folder.tree, "delete-me.bin")?;
            let mut f = docs.open(&uri, Mode::Write)?;
            f.write_all(b"StoryFilm").map_err(|e| e.to_string())?;
            drop(f);
            let made = docs.info(&uri)?;
            docs.delete(&uri)?;
            if docs.find(&folder.tree, "delete-me.bin")?.is_some() {
                return Err("still there after delete".into());
            }
            Ok(format!(
                "made {} ({} bytes) and deleted it",
                made.name, made.size
            ))
        })(),
    );

    let words = if problems.is_empty() {
        "all checks passed".to_string()
    } else {
        format!("{} problems: {}", problems.len(), problems.join("; "))
    };
    say(format!("done, {words}"));
    if problems.is_empty() {
        Ok(words)
    } else {
        Err(words)
    }
}
