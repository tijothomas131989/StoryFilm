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
- Don't ask the owner about small choices: decide, and record it in
  `docs/DECISIONS.md`.
- If something can't work on the owner's phone, say so early and give
  options.
- Write short, plain messages for a phone screen. Lead with the result.

## App icon

The launcher icon is the owner's StoryFilm image (`assets/icon/storyfilm.png`).
Do not design other icons.

## First task: done (PR #1)

Done when CI is green, the APK installs, and the README explains it.

1. Save this brief as CLAUDE.md.
2. Show a short plan and wait for OK.
3. Workspace with domain and application crates.
4. Shot script as versioned JSON with strict validation.
5. A fake adapter for every port. No real AI models yet.
6. Test the full workflow with fakes, including resume after a stopped job.
7. CI: fmt, clippy, tests, and a debug APK for arm64 with one screen that
   runs the fake workflow and shows each step.

## Version 1 goal

The owner gives a chapter (text or PDF) and gets a narrated 60-second 720p
MP4 in Malayalam, Hindi or English, made offline on the phone.

## Quality goal

A polished app, not a demo:

- Videos play and share inside the app.
- Long jobs survive closing the app.
- Errors are in simple words, with what to do next.
- Malayalam and Hindi captions are always correct (proper shaping,
  conjuncts and line breaks). Test them with real fonts, not by eye.

## Network rule

The app may use the internet **only** to download models, voices and
fonts. Stories, pictures, audio and films never leave the phone. CI checks
this (see `docs/DECISIONS.md`): only the download module may open network
connections, and only to the allowed download hosts.

## Version 1 plan (work in this order)

1. **Speed test.** Run the real candidate models on the owner's phone and
   show time, memory and heat for each. Read the phone's model, chip, RAM
   and free storage. Show download sizes before downloading. Test the
   director (language) model on the Malayalam story and at least two
   picture models. One button runs everything; a Copy button copies the
   results. Show the shot script and the pictures so the owner can judge
   quality.
2. **Film engine.** Turn still pictures into a real MP4: camera motion,
   rain, fog and captions, encoded by the phone's hardware encoder.
3. **Voice and input.** Narration, PDF reading with OCR, and 5 tested
   fonts per language.
4. **Local AI.** Replace the fakes with the real models.
5. **Finish.** Downloads that show their size first, a button to report
   AI content, and a release build.

At the end of each stage: send the owner the APK link and a short phone
test, then wait for their result before starting the next stage.

## Where we are

Stage 1 (speed test) is built; the owner's phone results are still to
come. Stage 2 (film engine) is built: "Make a film" page
(`crates/app/src/film_ui.rs`, `ui/film.slint`), film manager
(`crates/app/src/film/job.rs`), renderer (`crates/adapter-film`), phone
encoder and captions (`FilmEncoder.kt`, `Captions.kt`), background
service (`RenderService.kt`; D19–D23). Engines: `native/` (llama.cpp,
stable-diffusion.cpp; D14). Models and download hosts:
`crates/domain/src/models.rs`. Speed test: `crates/app/src/speedtest/`.
Android bridge: `Bridge.kt`, `crates/app/src/platform.rs`. minSdk is 28
(D13).
Realistic Vision 6 and its LCM-LoRA are approved for testing only: ask
the owner again before using them in version 1 (D17).
Stage 2b (owner's feedback "looks like Minecraft"): natural film look
(D24), "Paint from a description" with Realistic Vision
(`crates/app/src/film/paint.rs`, D25), test-film photos (D26), phone-
first screens (`ui/theme.slint`: vertical scrolling only, top bar,
bottom navigation, 48 px touch targets, centred column on tablets).
Owner's phone: Galaxy A54, 8 GB (D27). Depth movement is estimated,
not built (D28).
Paint has Draft (default) and Full; test photos are in the debug build
only (D29). Gallery photos keep faces in view (D30).
Cloud studio (`docs/CLOUD-STUDIO.md`, D31) is **not approved**: stay
offline. The rule that stories and pictures never leave the phone stands.

## Build order (owner, 14 Dec 2026)

Work on one stage at a time; at its end send the APK link and a short
phone test, then wait.

1. **Model manager.** Per model: Download, Use from phone, Save to
   phone, Load to RAM, Unload, Delete. Models live in a "StoryFilm
   Models" folder the owner picks (survives uninstall; after a
   reinstall the owner picks it again). Files are used where they are,
   never copied twice; both engines must be tested on them. Every file's
   checksum is checked. Existing downloads are moved, not downloaded
   again. The update installs over the current app.
2. **Director rules (no AI model) and the overnight paint queue.**
   - Tag each picture indoor/outdoor and time of day; the owner can
     change it. No rain or fog indoors.
   - Never make pictures very dark or washed out.
   - Two shots per picture (wide, then closer) with visible camera
     movement, and transitions that fit the story.
   - A paint queue of 10 pictures overnight that pauses when hot.
   - Find out why Full took 233 s per step on the owner's phone, and
     compare 4 steps with 6.
   - If Paint is blocked, say why.
3. **Depth movement** (Depth Anything V2 Small), **narration, sound.**
4. **A 1 GB story model.**
5. **One 2-second AnimateDiff test.**
