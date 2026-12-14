# StoryFilm

StoryFilm turns a chapter (text or PDF) into a short narrated picture film,
on an Android phone, offline. It is written in Rust.

**Today it is a test build.** There is no AI yet. Fake models stand in for
the real ones, so the whole job (read, direct, narrate, paint, render, join)
can be tested end to end. The app has one screen: press **Run** to make a
test film from a sample story in Malayalam, Hindi or English, and watch
every step.

## Install the test app on your phone

You need a free GitHub account and an Android phone with a 64-bit (arm64)
chip. Almost every phone from the last few years has one.

1. On your phone, open **github.com/tijothomas131989/StoryFilm** in your
   browser (Chrome works) and sign in.
2. Tap **Actions** at the top. If you don't see it, tap the **⋯** menu.
3. Tap the newest run with a **green tick** ✅.
4. Scroll down to **Artifacts** and tap **storyfilm-debug-apk**. A zip file
   downloads.
5. Open the zip in your **Files** app and tap **Extract**. You get
   `storyfilm-debug.apk`.
6. Tap `storyfilm-debug.apk`. Android asks to allow installs from this app
   (Files or Chrome): tap **Settings**, turn on **Allow from this source**,
   go back, then tap **Install**.
7. Google Play Protect may warn that it doesn't know the app. Tap **More
   details**, then **Install anyway**. This is normal for test builds that
   are not on the Play Store.
8. Open **StoryFilm** from your home screen.

**Updating:** repeat the steps. The new version installs over the old one.
If Android says the app "conflicts with an existing package", uninstall
StoryFilm once, then install again. That happens only when the signing key
changes (for example, the first build after the permanent key secret
`STORYFILM_DEBUG_KEYSTORE` was added).

**If the app stops:** StoryFilm shows a screen called "StoryFilm stopped"
with the reason. Tap **Copy**, then paste it into a chat or a GitHub issue.
It works even when the app's main engine cannot load at all.

## What to try in the app

1. Pick a language and tap **Run**. Each step turns yellow while working,
   then green. When it is done, you see a storyboard with one picture per
   shot.
2. Tap **Run**, then **Stop** while it is painting or rendering. Tap **Run**
   again: finished steps turn blue ("saved earlier") and the job carries on
   where it stopped. It also carries on after you close the app.
3. **Start over** deletes the saved run for that language.

## See the test results without installing

Each run also opens the app on an Android 15 emulator in the cloud. It
presses **Run**, waits for the test film, and fails if the app crashes.
Download the **emulator-output** artifact for the screenshots, the full
Android log (`logcat.txt`) and any crash report.


The same Actions run has a second artifact, **test-outputs**. For each
language it holds:

- `storyboard.png`: one picture per shot of the test film
- `shotscript.json`: the shot script the fake director wrote
- `job-log.txt`: every step, in order

`screens/` has pictures of the app screen, drawn on the build server.

## How it is built

Everything builds in the cloud with GitHub Actions
(`.github/workflows/ci.yml`). Every push runs:

1. format check, clippy and all tests (`cargo test --workspace`)
2. the Rust library for arm64 with the Android NDK r30 (16 KB pages)
3. the APK with Gradle, then checks it has 16 KB alignment and no
   internet permission

| Folder | What is in it |
| --- | --- |
| `crates/domain` | Project, story bible, scenes, shot script and their rules. No I/O. |
| `crates/application` | The film job, the job queue, prompts, and the port traits. |
| `crates/adapter-fake` | A fake adapter for every port, and the workflow tests. |
| `crates/adapter-fs` | Saves projects on the phone, one folder per project. |
| `crates/app` | The Slint screen and the Android entry point. |
| `android/` | Thin Kotlin shell and Gradle build. |
| `docs/` | Decisions and the licence register. |

## Credits

The screen is made with [Slint](https://slint.dev), used under the Slint
Royalty-free Licence 2.0; the app shows the "Made with Slint" badge. Other
libraries and their licences are listed in `docs/LICENCES.md`.
