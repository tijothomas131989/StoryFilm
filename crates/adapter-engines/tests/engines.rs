//! Runs the real engine libraries. Needs `STORYFILM_NATIVE_DIR` (built by
//! `ci/build-native.sh host <dir>`); skipped without it. With
//! `STORYFILM_TEST_LLM` set to a small GGUF file, also writes an answer.

use std::path::Path;

use storyfilm_adapter_engines::llm::{self, JSON_OBJECT_GRAMMAR, LlmProgress};
use storyfilm_adapter_engines::{ImageEngine, ImageOptions, Llm, image};

fn engines_available() -> bool {
    let ok = std::env::var_os("STORYFILM_NATIVE_DIR").is_some();
    if !ok {
        eprintln!("skipped: STORYFILM_NATIVE_DIR is not set");
    }
    ok
}

#[test]
fn versions() {
    if !engines_available() {
        return;
    }
    let l = llm::version().unwrap();
    assert!(l.starts_with("llama.cpp "), "{l}");
    let i = image::version().unwrap();
    assert!(i.starts_with("stable-diffusion.cpp "), "{i}");
    eprintln!("{l}\n{i}");
}

#[test]
fn missing_files_are_errors_not_crashes() {
    if !engines_available() {
        return;
    }
    let e = Llm::load(Path::new("/nonexistent/model.gguf"), 2048, 2)
        .err()
        .expect("loading a missing file must fail");
    assert!(!e.0.is_empty());

    let opts = ImageOptions::new()
        .text("diffusion_model_path", "/nonexistent/model.gguf")
        .int("n_threads", 2);
    // Context creation is lazy, so the error may come at create or at the
    // first picture. Either way: an error, not a crash.
    match ImageEngine::create(&opts) {
        Err(e) => assert!(!e.0.is_empty()),
        Ok(mut engine) => {
            let request = ImageOptions::new()
                .text("prompt", "a kite")
                .int("width", 64)
                .int("height", 64)
                .int("sample.steps", 1);
            let r = engine.generate(&request, 64, 64, &mut |_, _, _| true);
            assert!(r.is_err(), "a missing model must fail: {r:?}");
        }
    }
}

#[test]
fn small_model_answers_in_json() {
    if !engines_available() {
        return;
    }
    let Some(model) = std::env::var_os("STORYFILM_TEST_LLM") else {
        eprintln!("skipped: STORYFILM_TEST_LLM is not set");
        return;
    };
    let mut llm = Llm::load(Path::new(&model), 1024, 2).unwrap();
    let (mut seen, mut read) = (0, Vec::new());
    let answer = llm
        .generate(
            "Once upon a time",
            Some(JSON_OBJECT_GRAMMAR),
            48,
            0.0,
            1,
            &mut |p| {
                match p {
                    LlmProgress::Reading { done, total } => read.push((done, total)),
                    LlmProgress::Writing { tokens } => seen = tokens,
                }
                true
            },
        )
        .unwrap();
    eprintln!("answer: {:?} stats: {:?}", answer.text, answer.stats);
    assert!(answer.text.trim_start().starts_with('{'), "{}", answer.text);
    assert!(answer.stats.prompt_tokens > 0);
    assert!(answer.stats.generated_tokens > 0);
    assert_eq!(seen, answer.stats.generated_tokens as usize);
    // Reading the prompt is reported: from 0 to all of it.
    let all = answer.stats.prompt_tokens as usize;
    assert_eq!(read.first(), Some(&(0, all)), "{read:?}");
    assert_eq!(read.last(), Some(&(all, all)), "{read:?}");

    // Stopping early works, while writing and while reading.
    let stopped = llm
        .generate("Once", None, 48, 0.0, 1, &mut |p| match p {
            LlmProgress::Writing { tokens } => tokens < 3,
            LlmProgress::Reading { .. } => true,
        })
        .unwrap();
    assert!(stopped.stopped);
    let stopped = llm
        .generate("Once upon a time", None, 48, 0.0, 1, &mut |p| {
            !matches!(p, LlmProgress::Reading { .. })
        })
        .unwrap();
    assert!(stopped.stopped);
    assert_eq!(stopped.stats.generated_tokens, 0);
}

/// A small safetensors file: a few F32 tensors with picture-model names.
fn tiny_safetensors() -> Vec<u8> {
    let tensors = [
        ("first_stage_model.decoder.conv_in.weight", 64usize),
        ("first_stage_model.decoder.conv_in.bias", 8),
        ("model.diffusion_model.out.2.weight", 4096),
    ];
    let mut header = String::from("{");
    let mut data = Vec::new();
    for (i, (name, n)) in tensors.iter().enumerate() {
        let start = data.len();
        for k in 0..*n {
            data.extend_from_slice(&((k as f32) * 0.25 - 1.0).to_le_bytes());
        }
        if i > 0 {
            header.push(',');
        }
        header.push_str(&format!(
            r#""{name}":{{"dtype":"F32","shape":[{n}],"data_offsets":[{start},{}]}}"#,
            data.len()
        ));
    }
    header.push('}');
    while header.len() % 8 != 0 {
        header.push(' ');
    }
    let mut out = (header.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&data);
    out
}

/// Model files the person picks reach the engines as "/proc/self/fd/N".
/// (On the build machine Linux opens that path again; on the phone the
/// engines may read through the open file instead: see sf_fd_path.c.)
#[test]
fn engines_read_files_through_fd_paths() {
    if !engines_available() {
        return;
    }
    use std::os::fd::AsRawFd;
    let dir = std::env::temp_dir().join(format!("sf-fdpath-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tiny.safetensors");
    std::fs::write(&file, tiny_safetensors()).unwrap();
    let open = std::fs::File::open(&file).unwrap();
    let fd_path = std::path::PathBuf::from(format!("/proc/self/fd/{}", open.as_raw_fd()));
    let counts = image::read_check(&fd_path, &dir.join("scratch.gguf")).unwrap();
    assert_eq!(
        counts.fallbacks, 0,
        "the build machine opens fd paths again"
    );
    assert!(
        !dir.join("scratch.gguf").exists(),
        "the scratch copy is deleted"
    );

    // A damaged file is an error, not a crash.
    std::fs::write(dir.join("bad.safetensors"), b"not a model").unwrap();
    let bad = std::fs::File::open(dir.join("bad.safetensors")).unwrap();
    let bad_path = std::path::PathBuf::from(format!("/proc/self/fd/{}", bad.as_raw_fd()));
    let e = image::read_check(&bad_path, &dir.join("scratch2.gguf")).unwrap_err();
    assert!(e.0.contains("could not read"), "{e}");

    if let Some(m) = std::env::var_os("STORYFILM_TEST_LLM") {
        let model = std::fs::File::open(m).unwrap();
        let path = std::path::PathBuf::from(format!("/proc/self/fd/{}", model.as_raw_fd()));
        let llm = Llm::load(&path, 256, 2).unwrap();
        assert_eq!(llm.fd_counts().fallbacks, 0);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The motion test's DGL scripts are valid for the real engine, in every
/// choice (with and without the camera move and the LCM LoRA). The
/// engine checks syntax and types without loading any model.
#[test]
fn motion_scripts_are_valid_dgl() {
    use storyfilm_adapter_engines::motion::{ClipPlan, check_script};
    if !engines_available() {
        return;
    }
    for (camera, lcm) in [(false, false), (true, false), (false, true), (true, true)] {
        let plan = ClipPlan {
            weights: "/proc/self/fd/40".into(),
            motion: "/proc/self/fd/41".into(),
            camera: camera.then(|| ("/proc/self/fd/42".into(), 1.0)),
            lcm: lcm.then(|| "/proc/self/fd/43".into()),
            prompt: "a boat on a \"river\"".into(),
            negative: "blurry".into(),
            width: 384,
            height: 384,
            frames: 16,
            steps: if lcm { 6 } else { 20 },
            cfg: if lcm { 1.0 } else { 7.5 },
            seed: 42,
            tiled_decode: false,
            tiny_decoder: lcm.then(|| "/proc/self/fd/44".into()),
        };
        let script = plan.script();
        check_script(&script).unwrap_or_else(|e| panic!("{e}\n{script}"));
    }
    // And a broken script is an error, not a crash.
    assert!(check_script("fn main() { return nope( }").is_err());
}
