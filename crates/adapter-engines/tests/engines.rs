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
