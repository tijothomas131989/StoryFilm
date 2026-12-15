# Decisions

Short records of choices made while building. Newest at the bottom.

## D1. Workspace and crates (13 Dec 2026)

`crates/domain` (no I/O), `crates/application` (use cases, job runner, port
traits), `crates/adapter-fake` (a fake for every port), `crates/adapter-fs`
(project store on disk), `crates/app` (Slint screen, Android entry point),
`android/` (Kotlin shim and Gradle). Dependencies point inward only.

## D2. Shot script version 1

JSON with `"version": 1`. Unknown fields and unknown words are refused, with
the exact path (`shots[2].camera.move`). Sets and characters must come from
the story bible; every line must be in the film's language; at most 40
shots, 4 characters per shot, 280 characters per line. A wrong director
answer is sent back with its problems, up to 3 tries.

## D3. Job steps and saving

Steps: check phone, read text, find scenes, story bible, direct shots,
narrate, paint pictures, add depth, render clips, join film. Voice comes
before pictures; shot length = spoken line + 0.6 s (at least 2 s; silent
shots 2.5 s). The project is saved after every step and after every shot
inside per-shot steps. A stop throws away only a half-rendered clip. Only
one AI model is loaded at a time. Films over 60 s are refused.

## D4. Clips are stored as bytes for now

Encoded clips go through the project store as bytes. Fine for fakes; the
real MediaCodec encoder will likely write files directly and pass paths.
Revisit when the real encoder is added.

## D5. Android build

cargo-ndk builds `libstoryfilm.so` for arm64-v8a with NDK r30 (16 KB pages
by default); Gradle packages it with a tiny Kotlin `NativeActivity`
subclass. CI checks 16 KB alignment of every `.so` and of the APK, and that
the APK asks for no permission except INTERNET (D15). minSdk 28 (Android 9, since D13), target 36.

## D6. Slint renderer

On Android, Slint's backend draws with Skia (it is built in, not optional).
On the build server, Slint's software renderer draws headless screenshots
for CI, so the screen can be checked without a phone.

## D7. Application id

`app.storyfilm` for now. It cannot change after the first Play upload, so
confirm it with the owner before that.

## D8. Debug signing

One permanent debug key lives in the repository secret
`STORYFILM_DEBUG_KEYSTORE` (base64 of a PKCS12 keystore, alias
`androiddebugkey`, passwords `android`). CI decodes it and prints its
SHA-256, so every APK installs over the last one. Without the secret, CI
falls back to a cached key and warns. The keystore file is never committed.

## D9. App icon

The owner's StoryFilm image. Its black corners are made transparent
(`tools/make_icon_cutout.py`). Adaptive icon: the art fills 68 of 108 dp on
a deep-blue background, so round launchers keep the whole word
(`tools/make_android_icons.py`).

## D10. Crash screen

A tiny Kotlin `LaunchActivity` starts first. It shows any waiting crash
report, then loads `libstoryfilm.so` itself, so a failed load becomes a
readable screen instead of an instant close. `CrashActivity` runs in its own
process (`:crash`) with a Copy button. Sources of a report: the Rust panic
hook (`files/crash-report.txt`), the Kotlin uncaught-exception handler, and
Android's exit info (API 30+) for native crashes that leave no file. All
local: nothing is sent anywhere.

## D11. Emulator test in CI

Each run builds an x86_64 APK and opens it on an Android 15 (API 35)
emulator with reactivecircus/android-emulator-runner. A file
`files/autorun` makes the app press Run. The test fails if the test film is
not made, logcat shows a crash, a crash report exists or the crash screen
shows. Logcat and screenshots are uploaded. CI also checks the `.so` for
symbols no NDK library provides (`ci/check-native-lib.py`).

## D12. NDK r30 (the first crash)

The first APKs closed at once on open. Cause: Skia's prebuilt library
(pulled in by Slint) calls the C++ function `std::__hash_memory`. The C++
runtime in NDK r28 does not have it, so Android refused to load
`libstoryfilm.so`. `ci/check-native-lib.py` found it in both arm64 and
x86_64 builds. NDK r29 lacks it too. Fix: build with NDK r30. CI now fails if any symbol is
missing, so this cannot ship again unnoticed.

## D13. Android 9 or newer (minSdk 28)

stable-diffusion.cpp uses `posix_spawn`, which Android only has from
Android 9 (API 28). The engine cannot be built for Android 8. Android 9 is
from 2018; almost every phone in use runs it or newer. StoryFilm never
starts other programs; the code is there but unused.

## D14. Engines: llama.cpp and stable-diffusion.cpp, each its own library

Language: llama.cpp (MIT). Pictures: stable-diffusion.cpp (MIT), which
runs FLUX.2 klein, Z-Image and Stable Diffusion 1.5 on the CPU. Each is
built into its own `.so` (`native/`) with its own copy of ggml, behind a
tiny C API, and Rust opens it at run time. So the two ggml versions never
clash, and a broken engine becomes an error message, not a crash at start.
Both are pinned to exact commits (`native/versions.env`). arm64 builds
target ARMv8.2 with dot product and fp16 (every arm64 phone chip since about
2018), no OpenMP, 16 KB pages, CPU only. GPU (Vulkan/OpenCL) comes later,
only if the speed test shows it is faster on real phones.

## D15. Network rule

The app asks for INTERNET only to download models, voices and fonts.
- Only `Downloader.kt` touches the network. It sends plain GET requests to
  `huggingface.co` or `hf.co` hosts over https, checks every redirect, and
  checks the SHA-256 before a file gets its real name.
- Rust has no networking code or crates; the engine libraries import no
  socket functions.
- `ci/check-network-rule.py`, `ci/check-native-lib.py` and the permission
  allowlist in `ci/build-apk.sh` check this on every CI run.

## D16. Speed test design (stage 1)

- One button runs everything: downloads (sizes shown before), each
  director on the Malayalam sample (the real film job: reader, story
  keeper, director, with JSON grammar and retries), then 3 pictures per
  picture model at 768×448 from the first good shot script (or 3 built-in
  shots). One model in memory at a time.
- Order: directors first (the picture prompts come from their shot
  script), then picture models; lightest first within each, so FLUX.2
  klein (the heaviest default) runs last.
- Results are saved after every download, every model and every picture,
  so closing the app loses at most the picture being painted; Run carries on.
- Before each model a "now testing" mark is saved. If it is still there on
  the next start, Android's exit reason (Android 11+) decides: out of
  memory, a kill signal or no reason known → "failed: memory"; a crash →
  "failed: crashed"; closed by the person → one more try, then failed.
  A failed model is skipped from then on, so it never retries in a loop.
- The screen stays on while downloading and testing, also after leaving
  the app and coming back.
- AI threads: the phone's fast cores only (not the slow "little" ones).
- If the phone reports "severe" heat, it waits up to 2 minutes before the
  next model, so one model's heat does not slow the next.
- Downloads run while the app is open (screen kept on). A background
  download service comes with stage 2's long-job work.
- Story keeper writes character and place looks in English, because the
  picture models read English.
- While a model runs, a "Running now" panel shows the step, how long the
  model and the step have run, the speed (tokens per second while reading
  and writing; seconds per step while painting; tensors while loading)
  and how long ago the last progress came. "Last progress" is how to tell
  slow from stuck: it should stay under a minute. Copy results includes
  the panel. The engines report reading the prompt (each 512-token batch)
  and loading picture weights, which used to be silent for minutes.
- The live record is saved every 5 seconds (speedtest/live.json). After a
  crash or memory kill, the failure says where the model was ("Last seen:
  director: writing the answer, 412 tokens, 3 min 5 s in").

## D17. Realistic Vision: testing only

Realistic Vision 6 (CreativeML OpenRAIL-M) and LCM-LoRA (OpenRAIL++-M)
allow commercial use but carry use rules that pass on to users. The owner
approved them for the speed test only (2026-12-14). Ask the owner again
before they go into version 1.

## D18. A smaller APK

- stable-diffusion.cpp builds eight tokenizer word lists into its library.
  We keep two: CLIP (Stable Diffusion 1.5, Realistic Vision) and Qwen
  (FLUX.2 klein). UMT5, T5, Gemma and Mistral are left out
  (`native/image/vocab_slim.cpp`). A model that needs one fails to load
  with a clear message. CI checks the two kept lists on every build
  (`native/image/vocab_test.cpp`). Adding a picture model that needs a
  left-out list means putting it back and accepting the size.
- On Android, Slint draws with Skia only. The software and femtovg
  renderers are built for the build server (screenshots) only.
- The app library (Rust) is optimised for size: opt-level "s", fat LTO,
  one codegen unit, no symbols. The AI engines keep -O3; their linker
  only drops unused code, folds identical functions and merges strings,
  which does not change the code that runs.
- Native libraries stay uncompressed in the APK. Android maps them
  straight from the APK, so the phone stores them once. Compressed, the
  download is smaller but the phone keeps both the APK and an unpacked
  copy.
- Kotlin code is shrunk by R8 in debug builds too; every app.storyfilm
  class is kept whole (JNI calls them by name) and names stay readable.
- Result, phone APK (arm64), 2026-12-14:

  | Part | Before | After |
  |---|---:|---:|
  | libsf_image.so (pictures) | 41.6 MB | 14.6 MB |
  | libstoryfilm.so (app, UI) | 22.2 MB | 15.0 MB |
  | libsf_llm.so (director) | 4.8 MB | 4.8 MB |
  | Kotlin code | 2.4 MB | 0.1 MB |
  | APK | 65.7 MB | 35.2 MB |
- `ci/apk-size.py` lists what takes space and fails the build when the
  APK grows more than 10% past `ci/apk-size.json`. Raise that number only
  on purpose, and say why in the commit.

## D19. Film renderer (stage 2)

- Pure Rust on the CPU (`crates/adapter-film`), no new libraries. Each
  frame is split across up to 4 threads (budget phones have at most 4
  fast cores) and every buffer is reused: no allocation per frame. On
  the build machine a 720p frame takes 7 to 9 ms; a phone is expected to
  be 3 to 5 times slower, which is still about real time. The GPU is not
  needed (CPU first, D-rule).
- The shot script controls everything: camera move (slow push, pull,
  pans, tilts, drift, still) with a gentle ease; time of day sets the
  colour grade, a soft sun or moon glow and the vignette; weather adds
  rain streaks, storm (heavier rain and lightning), drifting fog, cloudy
  haze or wind-blown specks.
- Any picture size works: the camera always shows a frame-shaped part of
  the picture ("cover"), so portrait photos are cropped, never stretched.
- Each shot starts with a 0.6 s cross-fade from the last frame of the shot
  before (rain keeps falling through it); the first shot fades in from
  black. The new shot starts exactly where the old one ended (tested).
- Captions sit near the bottom over a soft dark shade, fade in after
  0.2 s and are gone by the last frame.
- Same request, same frames, whatever the number of threads (tested).

## D20. Shot length from the script; video encoding

- The shot script has an optional `"seconds"` per shot (1.5 to 12). In
  stage 3 narration can only make a shot longer, never shorter, so the
  voice always fits. Picture films use the script's length exactly.
- Video: H.264, 1280×720, 30 fps, about 6 Mbit/s (a minute is about
  45 MB), a key frame every second. The phone's own encoder (Android's
  MediaCodec, hardware where the phone has it) is fed through a GL
  surface, which works on every phone whatever colour layout the chip
  wants. Rust lends each frame to Kotlin as a direct buffer (no copy).
- One small MP4 per shot, saved in the project, so a stopped film only
  redoes the shot it was on. Joining copies the encoded video into one MP4
  without encoding again (MediaExtractor and MediaMuxer). If a shot's
  encoder settings differ, they are put in front of its first picture.
- Films are silent until narration in stage 3.
- After a film is made, the phone opens it like a player does (reads its
  facts and decodes a picture) and the result is in Copy results. The
  emulator test also checks the file with ffprobe and ffmpeg.

## D21. Rendering in the background; permissions

Making a film continues when the person leaves the app or the screen
turns off. Added permissions, all granted at install except the
notification one:

| Permission | Why |
| --- | --- |
| FOREGROUND_SERVICE | Tell Android the app is busy for the person. |
| FOREGROUND_SERVICE_MEDIA_PROCESSING | The kind of busy, Android 15 and newer. |
| FOREGROUND_SERVICE_DATA_SYNC | The same, Android 14 (no media kind there). |
| POST_NOTIFICATIONS | Show the progress and "film ready". Asked once, on Android 13+, when you first press Make film. Saying no hides the notice; the film is still made. |
| WAKE_LOCK | Keep the processor (never the screen) awake while rendering, at most 3 hours. |

If Android still ends the app (very low memory), the shots already made
are kept and Make film carries on. `ci/build-apk.sh` allows exactly
these permissions plus INTERNET.

## D22. Pictures, Play, Share and Save

- Pictures come from Android's photo picker: no storage permission, and
  the app sees only the pictures the person picks. Each is turned upright
  and scaled to cover 1280×720 (never bigger), then saved inside the app.
  Speed test pictures can be used too (copied, so Start over in the speed
  test does not remove them).
- Play opens the film in the app (Android's VideoView with its controls).
- Share opens Android's share sheet. StoryFilm itself sends nothing: the
  app the person picks gets read access to that one film, through our own
  read-only provider. This is the person's choice, so it keeps the
  network rule (D15).
- Save copies the film to Movies/StoryFilm (Android 10+), with no
  permission; on Android 9 the person picks the place.

## D23. Captions

- Drawn by Android's own text engine with the phone's fonts, because it
  joins Malayalam and Hindi letters correctly (conjuncts, vowel signs,
  chillu letters). White bold letters, a dark outline and a soft shadow;
  up to 3 lines, centred, at most 86% of the frame wide; 33 px at 720p.
- Every film checks that the phone's fonts have Malayalam and Hindi
  letters and that conjuncts really join (ക്ഷ narrower than ക്‌ഷ, क्ष than
  क्‌ष); the result is in Copy results. The emulator test fails if not.
- Our own tested fonts (5 per language) come in stage 3.
- The film page has no fake "Test film" any more; three test pictures
  (a village, a river, a house at dusk) make a film with no gallery and
  no AI (D26).


## D24. A natural film look (2026-12-14)

The first test film looked like a video game: flat drawn pictures and
strong effects. Real photos carry their own light, so effects now only
lean them gently:

- Camera: speeds up over the first 30% of the shot, glides, and slows to
  a stop over the last 30% (half-cosine speed ramps, tested to never
  jump). Moves are about a tenth of the picture and never run into its
  edge (a clamped move used to stop dead mid-shot).
- Colour: small shifts per time of day; night is still clearly night.
  Highlights roll off softly instead of clipping flat.
- Fog: wide, soft banks drifting slowly sideways, thickest in the far
  middle of the frame, thinner on the near ground and the sky.
- Rain in depth: far rain is many short faint streaks; near rain is a few
  long, wide, soft streaks rushing past; heavy rain adds a middle layer.
- Wind: small soft specks (they were square blocks).
- Light film grain (about 2.6 levels of 255 in the mid-tones, less in
  highlights), new every frame, from one small tile: cheap.
- Small pictures (a 768×432 painted one) are enlarged once per shot with
  a bicubic (Catmull-Rom) filter, so zoomed views stay sharp.

## D25. Paint from a description (2026-12-14)

- On Make a film: type a scene in English, Realistic Vision 6 + LCM
  paints it at 768×448 and the middle 768×432 (exactly 16:9) is kept.
  The card shows the time (and loading time), memory peak and heat, then
  Add to film or Paint again (a new picture each time). Copy results
  includes the facts. Realistic Vision stays testing only (D17).
- The model files are the speed test's (one download of 1.90 GB, shown
  before it starts, from Hugging Face only, D15).
- English only, at most 400 letters: the model reads only English and
  only about 75 words. Other scripts get a plain message.
- Painting runs on its own thread with the progress notification, like
  a film, so the app can be left.
- One heavy job at a time (`busy.rs`): the speed test, a film or a
  picture. Only one AI model is ever in memory.
- Memory: flash attention and a tiled picture decoder are on. On the
  build machine (4 cores) this cut the memory peak from 4.2 GB to 2.4 GB
  (the app's own memory from about 2.4 GB to 0.7 GB; the rest is the
  model file, which Android can drop and re-read).
- Measured on the build machine: see D27.

## D26. Test pictures are photos (2026-12-14)

The three test-film pictures are photos painted with Realistic Vision
on the build machine (village road, backwaters, an old man on a veranda:
a tall portrait with a face, see D30), shipped
as small JPEGs in the test APK (`android/app/src/debug/assets/testpics/`,
about 0.2 MB; never in a release build, see D29) and decoded by
Android. The build machine's tests keep the drawn pictures. The emulator test checks the photos are used. Like
Realistic Vision itself, these are for testing only (D17).

## D27. Realistic Vision on the owner's phone

The owner's phone: Samsung Galaxy A54 (Exynos 1380: 4 fast cores at
2.4 GHz and 4 slow ones), 8 GB memory, Android 17.

Measured on the build machine (4 server cores at 2.1 GHz, no GPU),
768×448, 6 steps:

| Setting | Time per picture | Memory peak |
|---|---|---|
| Plain | 4 to 5 min | 4.2 GB |
| With memory savers (flash attention, tiled decoding; the app uses these) | about 5 min | 2.4 GB |

Other builds ran on the same machine at the same time, so the times are
on the slow side. The pictures look like photos (village road, river at
sunset, a house in the rain, a backwater boat).

The A54's 4 fast cores are about as fast as these 4 server cores, maybe
up to 1.5 times slower, so expect about 5 to 8 minutes per picture on the
phone. It fits in memory (8 GB). It works, but it is slow: fine for a
few pictures, slow for a whole film. The Paint card and the speed test
show the real numbers.

If it is too slow, in order of preference:

1. Smaller pictures (576×320), enlarged by the film's sharp upscaler:
   about twice as fast (measured: 2 min instead of 4 to 5), a little
   softer.
2. Fewer steps (4 instead of 6): about a third faster, a little less
   detail.
3. Tiny picture decoder (TAESD, MIT licence, 10 MB download): the last
   stage gets much faster, slightly softer.
4. The phone's GPU (Vulkan): could be several times faster, but needs
   real work and does not work on every phone.
5. Gallery photos for the pictures, AI only for what is missing.

## D28. Depth movement: cost estimate, not built

"Depth movement" means near things move more than far ones when the
camera moves (2.5D parallax). Not built yet; estimate:

- Model: Depth Anything V2 Small (Apache-2.0, the only allowed size),
  24.8 M parameters. Download 27 MB (8-bit) or 50 MB (16-bit).
- Something to run it: ONNX Runtime (MIT) adds about 6 to 15 MB to the
  APK; or a port to ggml, which we already ship (no APK growth, about a
  week of work).
- Memory: about 150 to 300 MB while it reads one picture, freed after.
  The film adds about 1 MB per picture for its depth map.
- Time: about 1 to 3 s per picture on a mid-range phone, once. Rendering
  gets about 1.4 to 1.8 times slower (one extra look-up per pixel and
  hiding the edges of near things).
- The renderer already receives a depth map per shot (flat today), so no
  redesign is needed.
- Limits: moves must stay small, or the edges of near things stretch.
  Filling in what was hidden behind them properly needs an in-painting
  model (another 2 GB and minutes per picture): not worth it now.

## D29. Paint: Draft and Full; test photos only in the test build (2026-12-14)

- The Paint card has a Draft / Full switch. **Draft is the default**:
  576×320 painted, the middle 568×320 kept (16:9). On the build machine
  it took 2 min instead of 4 to 5 for Full (768×448, kept 768×432). The
  film's sharp upscaler enlarges it to 720p, a little softer. Full is
  for a picture worth waiting for. The choice is not saved: every start
  is Draft.
- Both sizes are multiples of 64, as Stable Diffusion 1.5 needs.
- The screen line and Copy results say Draft or Full. Pictures painted
  before this (no quality saved) read as Full, which they were.
- The three test photos moved to `android/app/src/debug/assets/`, so
  only the test build (debug) has them. A release build has none, and
  "Try with 3 test pictures" uses drawn pictures there. `ci/build-apk.sh`
  checks both: the test APK has the photos, the merged release assets
  do not.
- GPU and depth movement wait for the owner's phone results (D27, D28).

## D30. Faces stay in view (2026-12-14)

Phone photos are tall; the film is wide. The film used the middle 16:9
strip of every picture, which keeps only about 40% of a tall photo's
height, so heads near the top were cut off.

- When a picture comes in from the gallery (or a test photo is read),
  Android's own face detector (`android.media.FaceDetector`: part of
  every phone, no download, no new library, nothing leaves the phone)
  looks for faces looking roughly at the camera. They are saved next to
  the picture as `<name>.faces.json`, 0 to 1 of its width and height.
- The film makes one box around all faces, with room for hair above and
  a little neck below (`Focus::around_faces`), and the camera aims at it.
- The faces stay in view from the first frame to the last, for every
  move and framing: the camera zooms out as far as needed (never past
  the whole picture); near an edge the move gets shorter rather than
  cutting a face; a move never stops part way. A group too tall to fit
  keeps the heads, not the chins.
- **A tall picture with no faces found is shown whole** (narrower than
  1.2 times its height): the photo fills the height in the middle, and
  the sides show a blurred, darker copy of it (as phone video apps show
  tall photos). The camera keeps the photo's full width and its top 85%
  in view, so a slow push or tilt still moves but never cuts heads
  (`adapter-film/src/framing.rs`). Wide pictures without faces are
  framed as before.
- The detector misses faces seen from the side or very small ones, and
  on the CI emulator it found no faces at all (even in a clear
  portrait); real phones are still to be checked. Either way no heads
  are cut: a tall photo without found faces is shown whole.
- A face finder in our own code (rustface, BSD-2-Clause, 1.2 MB model)
  was considered so it could be tested on the build machine; running
  its downloaded code there was not allowed in this session, so it was
  not added.
- The test film's third photo is a tall portrait. The emulator test
  checks the face finder ran and the portrait was not cut to a strip
  (framed around faces, or shown whole).

## D31. Stage 3 paused; cloud studio planned, not built (2026-12-14)

- The owner asked for ultra-photorealistic films and paused stage 3
  (narration, our own fonts). Nothing of stage 3 is started.
- Plan: `docs/CLOUD-STUDIO.md`. The phone keeps the story, the approvals,
  narration, captions and editing; a paid cloud service makes the shot
  list, pictures with the same characters, and clips from approved
  pictures. It shows the price before each step, and the owner sets
  limits per film and per month. The owner's own API key is stored only
  on the phone (Android Keystore) and never in GitHub.
- It breaks the rule "stories and pictures never leave the phone", so it
  waits for the owner to change that rule. Gallery photos would never be
  sent.
- Providers compared: Google (Gemini API: Veo makes clips from pictures
  of adults only, and its terms need users aged 18+), Runway, and fal.ai
  (Kling). OpenAI is out: its Sora API shut down on 24 Sep 2026.
  Suggested: a paid test of about $3 on fal.ai and Runway with the same
  3 shots, one with a child, before choosing.
- Prices and child rules come from web search; the providers' own pages
  could not be opened from the build machine. Check them before building.

## D32. Model manager: the owner's folder, files used in place (2026-12-14)

- Models live in a folder the owner picks through Android's folder picker
  (Storage Access Framework), suggested as "StoryFilm Models" in the
  phone's main storage. The app keeps a lasting permission to it. Files
  there are the owner's, so they survive uninstall; after a reinstall the
  owner picks the folder again. No storage permission is needed.
- "Use from phone" links single files anywhere on the phone (same picker,
  files instead of a folder). Nothing is copied.
- Engines read the files where they are: Android hands the app an open
  file, and the engines get its `/proc/self/fd/N` path. In case Android
  refuses to open that path again, small native wrappers (Android only)
  read through the already-open file instead. The log says which way was
  used ("opened again" or "read through the open file").
  On the Android 15 emulator, Android refused to open the path again
  for both engines; both read the file through the open file instead,
  and llama.cpp wrote text from it. The phone may differ: the log says.
- Order of use when a model is in more than one place: the folder, then a
  linked file, then the app's own storage (older downloads).
- Every file's SHA-256 is checked against the catalogue before first use
  (sha2 crate, MIT OR Apache-2.0). The result is remembered for that file
  size and change time, so it is not checked again on every start.
- Moving and saving copy to a ".part" file, check it, rename it, and only
  then delete the old copy. Downloads go straight into the folder.
- "Load to RAM" keeps one model in memory; Paint borrows it. One model in
  memory at a time, as before.
- The update installs over the old app: same signing key, versionCode 2
  (0.2.0). Downloads in the app's storage are kept; "Move my downloads"
  moves them into the folder without downloading again.
- The emulator test picks the folder through the real picker
  (`ci/pick-folder.py` taps it), reads a tiny story model with llama.cpp
  and a tiny picture-model file with stable-diffusion.cpp from the
  folder, checks a checksum, moves, downloads and deletes a file, then
  uninstalls the app and checks the files are still there.

## D33. Motion test: one 2-second AnimateDiff clip (2026-12-15)

The owner moved the motion test ahead of the director work.

- Engine: stable-diffusion.cpp runs AnimateDiff only through its DGL
  scripts, so `libsf_image.so` gained `sf_image_dgl_run` (runs a script,
  with progress and Stop) and `sf_image_dgl_check` (checks a script
  without loading models). The app writes the script
  (`adapter-engines/src/motion.rs`).
- Clip: 384×384, 16 frames, 8 frames a second (2 s), Realistic Vision 6
  (q8), AnimateDiff v2 motion module. Two choices on the card:
  Fast (LCM LoRA, 6 steps, one pass a step; the default) or Reference
  (20 steps, guidance 7.5, two passes a step); zoom-in camera or none.
- Camera: MotionLoRA zoom in (guoyww's v2 file, needs the v2 module).
  stable-diffusion.cpp did not know MotionLoRA weight names; a small
  patch (`native/patches/sd.cpp/0001-motionlora-names.patch`) maps them.
  conrevo's safetensors copies use other names and do not load, so the
  original .ckpt files are used (read as data, no code runs).
- Decoder: TAESD (MIT, 10 MB). The model's own decoder took about 9 times
  longer for nearly the same picture (measured: 133 s against 15 s for
  one 768×448 picture). Direct convolution made it slower (214 s against
  155 s), so it is off.
- Measured on the build machine (4 cores), Fast with zoom in: loading
  47 s, 87 s a step, decode 105 s, 675 s in all, memory peak 4.1 GB.
  The phone ran Paint Full about 10 times slower than this machine, so on
  the phone expect about 15 min a step and about 2 hours in all; Reference
  about 10 hours. Memory 4.1 GB may be too much for Android on an 8 GB
  phone: if Android closes the app, the card says so next time
  ("did not finish… this phone cannot make the clip").
- What the clip looked like here: real motion (palms and water move, the
  camera pushes in), soft detail, and a faint stock-video watermark
  fading in near the end. That is AnimateDiff v2's habit (it learned from
  watermarked stock clips). Fast cannot use a negative prompt to fight it;
  Reference can.
- Directors added as model cards, not used yet: Qwen3.5 0.8B (533 MB,
  Apache-2.0) and Gemma 3 1B (722 MB, Gemma Terms of Use). Gemma's file
  comes from Hugging Face (unsloth), because downloads are Hugging Face
  only. The other five MotionLoRAs (zoom out, pan, tilt) are one card,
  for later.
- The app is version 0.3.0 (versionCode 3), same signing key: it installs over 0.2.0 and keeps downloads and the model folder.
