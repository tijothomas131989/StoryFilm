# StoryFilm — instructions for Claude Code

This file is the owner's brief. Follow it exactly.

## What we are building

"storyfilm", an Android app in Rust. It turns a chapter (text or PDF)
into a narrated, realistic-looking picture film, offline.

## How it works

A local language model writes a shot script. A local image model paints
one picture per shot. Rust adds depth, camera motion, weather, captions
and narration. The phone's hardware encoder writes the MP4.

## Constraints

- Target: MediaTek, Exynos and Unisoc phones. CPU first, GPU only if
  faster, never require an NPU.
- One AI model in memory at a time. Save after every step so jobs resume.
- APK holds code and UI only. Models, voices and fonts are downloads.
- Version 1: 60-second video, 720p; Malayalam, Hindi, English.
- UI in Slint (keep its attribution), thin Kotlin layer for Android.
- Target API 36, support 16 KB memory pages.
- No GPL or non-commercial dependencies or models without asking the owner.

## Clean architecture (dependencies point inward)

- `crates/domain`: Project, StoryBible, Scene, Shot, validation. No I/O.
- `crates/application`: use cases, job queue, port traits: LanguageModel,
  ImageModel, DepthModel, TextExtractor, Voice, Renderer, Encoder,
  ProjectStore, DeviceProbe.
- `crates/adapter-*`: one per outside technology.
- `crates/app`: Slint UI and wiring. `android/`: Kotlin shim.

## Owner's setup

The owner works only from a phone. No computer. All builds and tests run
in the cloud through GitHub Actions. The owner downloads the APK and test
outputs from there.

## Rules

- Small commits. Explain each step in simple English.
- Never say something works unless a test or CI run shows it.
- Check current library versions and licences before adding them.
  Record each in `docs/LICENCES.md`.
- If something is risky or unclear, ask the owner first.
- Write short, plain messages for a phone screen. Lead with the result.

## App icon

The launcher icon is the owner's StoryFilm image (`assets/icon/storyfilm.png`).
Do not design other icons.

## First task (done when CI is green, APK installs, README explains it)

1. Save this brief as CLAUDE.md.
2. Show a short plan and wait for OK.
3. Workspace with domain and application crates.
4. Shot script as versioned JSON with strict validation.
5. A fake adapter for every port. No real AI models yet.
6. Test the full workflow with fakes, including resume after a stopped job.
7. CI: fmt, clippy, tests, and a debug APK for arm64 with one screen that
   runs the fake workflow and shows each step.
