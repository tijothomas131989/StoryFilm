# StoryFilm

StoryFilm turns a chapter (text or PDF) into a short narrated picture film,
on an Android phone, offline. It is written in Rust.

**Today it is a test build (stage 2: film engine).** It has two pages,
switched with the bar at the bottom:

- **Make a film** turns 3 to 6 of your pictures into a real 720p MP4:
  gentle zoom and pan, cross-fades, near and far rain, soft fog, light
  and film grain, captions in Malayalam, Hindi or English. Play, Share
  and Save it. **Paint from a description** makes a picture from an
  English sentence with Realistic Vision (for testing only). It keeps
  going when you leave the app, with a progress notification.
- **Speed test** runs real AI models on your phone: it downloads them,
  lets two director models write a shot script for the Malayalam sample
  story, and lets two picture models paint three shots. It measures speed,
  memory and heat, shows the shot scripts and pictures, and has a **Copy
  results** button.

Stories never leave the phone. The internet is used only to download
models (from Hugging Face). See `docs/DECISIONS.md` D15.

## Install the test app on your phone

You need a free GitHub account and an Android phone with a 64-bit (arm64)
chip and Android 9 or newer. Almost every phone from the last few years
has both.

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

**Speed test tab**

1. Check the phone card: model, chip, RAM, free storage.
2. Tick the models to test. Each shows its download size; the line under
   the list says how much will download and if it fits.
3. Use Wi-Fi and plug in the charger. Tap **Run**. Keep the app open (the
   screen stays on). Downloads are about 10 GB the first time; the tests
   then take a while.
4. If you stop it or close the app, tap **Run** again later: it carries on.
   Downloaded parts are kept.
5. When it is done, open **Show shot script** under each director and look
   at the pictures. Tap **Copy results** and paste them to Claude.

**Motion test (bottom of the Speed test tab)**

Makes one 2-second moving clip (384×384, 16 frames) with AnimateDiff v2
and Realistic Vision. Very slow on a phone: it can take hours.

1. Choose **Fast (6 steps)** or **Reference (20)** (much
   slower), and **Camera: zoom in** (a MotionLoRA) or **No camera move**.
2. Read the list of files, sizes and licences, and how much will
   download. Use Wi-Fi and plug in the charger.
3. Tap **Make the clip**. The card shows each step's time, time left,
   memory and heat. **Stop** ends it.
4. Tap **Play** or **Share**, then **Copy results** and paste them to
   Claude. If Android closed the app part way, the card says so next
   time: that means the phone cannot make the clip.

**Make a film tab**

1. Tap **Add from gallery** and pick 3 to 6 pictures (or **Try with 3
   test pictures**, or **Add speed test pictures** after a speed test).
   Or type a scene in English under **Paint from a description**, tap
   **Paint**, then **Add to film**. **Draft** (the default) is about
   twice as fast; **Full** is sharper. The first time it downloads
   1.90 GB; each picture takes minutes. The card shows the time and
   memory.
2. For each picture choose the camera move, length, weather and light,
   and type a caption if you like. Pick the caption language at the top.
3. Tap **Make film**. Android may ask to show notifications: allow it to
   see the progress outside the app. Leave the app if you like; it keeps
   going. Tap the notification to come back.
4. Tap **Play**, **Share** or **Save** (Save puts it in Movies/StoryFilm).
   **Copy results** copies the render time, file size, memory and heat.
5. **Stop** keeps the shots already made: **Make film** carries on.

**Models tab**

1. Tap **Pick folder**. Android opens its folder picker at a new folder
   called **StoryFilm Models**: tap **Use this folder**, then **Allow**.
   Models in this folder stay when you uninstall the app. After a
   reinstall, pick the same folder again.
2. Tap **Move my downloads**: models already in the app move into the
   folder, checked, with no new download.
3. Each model has six buttons: **Download** (straight into the folder),
   **Use from phone** (pick model files you already have; they are used
   where they are, with no copy), **Save to phone** (move the app's copy
   into the folder), **Load to RAM**, **Unload**, and **Delete** (tap twice).
4. Every file's SHA-256 checksum is checked before use; the card says
   "checked" or what is wrong. Only one model is in memory at a time.

## See the test results without installing

Each run also opens the app on an Android 15 emulator in the cloud. It
makes the test film, presses Home half way (the film must still finish),
checks the progress notification, checks the MP4 opens (on the emulator
and with ffprobe), and fails if the app crashes. Download the
**emulator-output** artifact for:

- `test-film.mp4`: the film itself, to watch
- `test-film-frames.png`: one picture a second
- `film-facts.json`, `ffprobe.json`: what the checks read
- screenshots, the full Android log (`logcat.txt`) and any crash report

The same Actions run has a second artifact, **test-outputs**: the fake
workflow's storyboards and shot scripts, the renderer's sample frames
(`frames/`, every time of day and weather) and pictures of the app screen
(`screens/`), drawn on the build server.

## How it is built

Everything builds in the cloud with GitHub Actions
(`.github/workflows/ci.yml`). Every push runs:

1. format check, clippy and all tests (`cargo test --workspace`)
2. the Rust library for arm64 with the Android NDK r30 (16 KB pages)
3. the two AI engine libraries (llama.cpp and stable-diffusion.cpp) for
   arm64, checked for missing symbols and network functions
4. the APK with Gradle, then checks it has 16 KB alignment, only the
   permissions in D21 (INTERNET plus the background film ones), and that
   only the downloader uses the network (`ci/check-network-rule.py`)
5. a size table of the APK; the build fails if it grows more than 10%
   past `ci/apk-size.json` (`ci/apk-size.py`, see D18)

| Folder | What is in it |
| --- | --- |
| `crates/domain` | Project, story bible, scenes, shot script and their rules. No I/O. |
| `crates/application` | The film job, the job queue, prompts, and the port traits. |
| `crates/adapter-fake` | A fake adapter for every port, and the workflow tests. |
| `crates/adapter-fs` | Saves projects on the phone, one folder per project. |
| `crates/adapter-film` | The film renderer: camera moves, fades, weather, light, captions. |
| `crates/adapter-engines` | The real language and picture models, through the engine libraries. |
| `crates/app` | The Slint screens, the film manager, the speed test and the Android entry point. |
| `native/` | Small C APIs around llama.cpp and stable-diffusion.cpp (fetched at build time, pinned). |
| `android/` | Kotlin shell: the bridge to Android (phone facts, heat, copy, downloads, video encoder, captions, picker, player, share, save, background service) and Gradle build. |
| `docs/` | Decisions and the licence register. |

## Credits

The screen is made with [Slint](https://slint.dev), used under the Slint
Royalty-free Licence 2.0; the app shows the "Made with Slint" badge. Other
libraries and their licences are listed in `docs/LICENCES.md`.
