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

cargo-ndk builds `libstoryfilm.so` for arm64-v8a with NDK r28 (16 KB pages
by default); Gradle packages it with a tiny Kotlin `NativeActivity`
subclass. CI checks 16 KB alignment of every `.so` and of the APK, and that
the APK has no INTERNET permission. minSdk 26 (Android 8), target 36.

## D6. Slint renderer

On Android, Slint's backend draws with Skia (it is built in, not optional).
On the build server, Slint's software renderer draws headless screenshots
for CI, so the screen can be checked without a phone.

## D7. Application id

`app.storyfilm` for now. It cannot change after the first Play upload, so
confirm it with the owner before that.

## D8. Debug signing

CI makes one debug key and caches it, so new APKs install over old ones.
If the cache expires (7 days unused), the next APK needs an uninstall first.

## D9. App icon

The owner's StoryFilm image. Its black corners are made transparent
(`tools/make_icon_cutout.py`). Adaptive icon: the art fills 68 of 108 dp on
a deep-blue background, so round launchers keep the whole word
(`tools/make_android_icons.py`).
