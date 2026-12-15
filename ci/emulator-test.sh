#!/usr/bin/env bash
# First tests the model manager (see models_test below). Then installs
# the x86_64 APK again and makes the test film (the
# autorun file presses "Try with 3 test pictures" and "Make film"). While
# it renders, presses Home: the film must still finish in the background.
# Then checks the MP4 opens (on the phone and with ffprobe here), and
# saves it, logcat, screenshots and any crash report in emulator-output/.
set -uo pipefail
APK=dist/storyfilm-debug-x86_64.apk
PKG=app.storyfilm
OUT=emulator-output
LAST=files/storyfilm/film/last.json
MP4=files/storyfilm/projects/film/files/film.mp4
mkdir -p "$OUT"
fail() { echo "::error::$1"; echo "FAIL: $1" >> "$OUT/result.txt"; RESULT=1; }
RESULT=0

adb wait-for-device
echo "Emulator: Android $(adb shell getprop ro.build.version.release), $(adb shell getprop ro.product.cpu.abi)" | tee "$OUT/device.txt"
# ---- The model manager (stage 1): runs first, on its own install. ----
# Two small test files go in "StoryFilm Models"; the app's model test
# picks that folder through Android's real picker (pick-folder.py taps it),
# reads the files in place with both engines, checks a checksum, moves a
# file in, downloads one in, and deletes one. Then the app is uninstalled:
# the folder and its files must still be there.
models_test() {
  local DIR="/sdcard/StoryFilm Models" TMP="$OUT/model-files"
  mkdir -p "$TMP"
  curl -sSfL --retry 3 -o "$TMP/stories260K.gguf" \
    https://huggingface.co/ggml-org/models/resolve/499bc8821c6b12b4e53c5bffcb21ec206f212d81/tinyllamas/stories260K.gguf \
    || { fail "could not download the tiny test model"; return; }
  echo "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d  $TMP/stories260K.gguf" | sha256sum -c - \
    || { fail "the tiny test model has the wrong checksum"; return; }
  python3 - "$TMP/tiny.safetensors" <<'PY'
import json, struct, sys
tensors = [("first_stage_model.decoder.conv_in.weight", 64),
           ("first_stage_model.decoder.conv_in.bias", 8),
           ("model.diffusion_model.out.2.weight", 4096)]
header, data = {}, b""
for name, n in tensors:
    start = len(data)
    data += b"".join(struct.pack("<f", k * 0.25 - 1.0) for k in range(n))
    header[name] = {"dtype": "F32", "shape": [n], "data_offsets": [start, len(data)]}
h = json.dumps(header, separators=(",", ":"))
h += " " * (-len(h) % 8)
open(sys.argv[1], "wb").write(struct.pack("<Q", len(h)) + h.encode() + data)
PY
  # Shared storage can refuse files for a while after boot ("Operation
  # not permitted"); wait until it takes one.
  local i
  for i in $(seq 1 60); do
    adb shell "mkdir -p '$DIR' && touch '$DIR/.ready' && rm '$DIR/.ready'" 2>/dev/null && break
    sleep 2
  done
  adb push "$TMP/stories260K.gguf" "$DIR/stories260K.gguf" \
    && adb push "$TMP/tiny.safetensors" "$DIR/tiny.safetensors" \
    || { fail "could not copy the test models into $DIR"; return; }
  adb shell "ls -l '$DIR'"

  adb install -r "$APK" || { fail "install failed"; return; }
  adb logcat -c
  adb shell "run-as $PKG mkdir -p files"
  adb shell "run-as $PKG sh -c 'echo models > files/autorun'"
  adb shell "run-as $PKG cat files/autorun" | grep -q models || fail "could not make the models autorun file"
  adb shell am start -W -n "$PKG/.LaunchActivity" > /dev/null
  python3 ci/pick-folder.py "$OUT" || fail "the folder picker could not be tapped through"

  local DONE=0
  for i in $(seq 1 100); do
    sleep 3
    if adb logcat -d -s storyfilm:I | grep -qE "model test: done|models: Testing the model manager"; then DONE=1; break; fi
    if ! adb shell pidof "$PKG" >/dev/null 2>&1; then echo "The app process is gone."; break; fi
  done
  adb exec-out screencap -p > "$OUT/screen-models.png" || true
  adb logcat -d > "$OUT/logcat-models.txt"
  echo "Model test lines:"
  grep -E "model test:|model folder:|model manager" "$OUT/logcat-models.txt" | sed 's/^.*storyfilm[^:]*: //' | tee "$OUT/model-test.txt"
  [ "$DONE" = 1 ] || fail "the model test did not finish"
  for what in "llama.cpp reads a file in the folder in place" \
              "stable-diffusion.cpp reads a file in the folder in place" \
              "checksum of a file in the folder" \
              "move from the app's storage into the folder" \
              "download into the folder" \
              "make and delete a file in the folder"; do
    grep -qF "model test: $what: OK" "$OUT/logcat-models.txt" || fail "model test: $what"
  done
  grep -q "model test: done, all checks passed" "$OUT/logcat-models.txt" || fail "the model test found problems"
  if grep -qE "Process: app\.storyfilm|Fatal signal.*storyfilm|panicked" "$OUT/logcat-models.txt"; then
    fail "StoryFilm crashed in the model test"
    grep -E -B3 -A25 "Process: app\.storyfilm|Fatal signal.*storyfilm|panicked" "$OUT/logcat-models.txt" | head -60
  fi

  # Uninstall: the folder is the owner's, so the models stay.
  adb uninstall "$PKG"
  adb shell "ls -l '$DIR'" | tee "$OUT/folder-after-uninstall.txt"
  for f in stories260K.gguf moved_stories.gguf downloaded_stories.gguf; do
    grep -q "$f" "$OUT/folder-after-uninstall.txt" || fail "$f is gone after uninstall"
  done
  grep -q "delete-me" "$OUT/folder-after-uninstall.txt" && fail "the test file was not deleted"
}
models_test

# ---- The test film, on a fresh install. ----
adb install -r "$APK" || { fail "install failed"; exit 1; }
adb shell pm grant "$PKG" android.permission.POST_NOTIFICATIONS || true
adb logcat -c

# Make the test film automatically: the app looks for this file at start.
# (adb shell re-splits its arguments, so use one plain command per call.)
adb shell run-as "$PKG" mkdir -p files
adb shell run-as "$PKG" touch files/autorun
adb shell run-as "$PKG" ls -l files/autorun || fail "could not make the autorun file"
adb shell am start -W -n "$PKG/.LaunchActivity" | tee "$OUT/am-start.txt"

# Leave the app as soon as rendering has started.
for i in $(seq 1 40); do
  sleep 1
  if adb logcat -d | grep -q "film: Started(RenderClips)"; then break; fi
done
# The service posts its notification just after rendering starts: give
# it up to 6 s to appear.
for i in $(seq 1 12); do
  adb shell dumpsys notification --noredact > "$OUT/notifications-while-rendering.txt" 2>&1 || true
  grep -q "Making your film" "$OUT/notifications-while-rendering.txt" && break
  sleep 0.5
done
adb exec-out screencap -p > "$OUT/screen-rendering.png" || true
adb shell input keyevent KEYCODE_HOME
echo "Pressed Home while the film renders."
sleep 2
adb shell dumpsys activity activities | grep -E "ResumedActivity" > "$OUT/activities-in-background.txt" || true

FINISHED=0
for i in $(seq 1 100); do
  sleep 3
  if adb shell run-as "$PKG" ls "$LAST" >/dev/null 2>&1; then
    FINISHED=1
    echo "Film finished after about $((i * 3)) s in the background."
    break
  fi
  if ! adb shell pidof "$PKG" >/dev/null 2>&1; then
    echo "The app process is gone after about $((i * 3)) s."
    break
  fi
  if [ $((i % 10)) -eq 0 ]; then echo "Still rendering ($((i * 3)) s)..."; fi
done
sleep 2
adb shell dumpsys notification --noredact > "$OUT/notifications-after.txt" 2>&1 || true

# Back to the app, to see the finished film card.
adb shell am start -W -n "$PKG/.LaunchActivity" > /dev/null
sleep 4
adb exec-out screencap -p > "$OUT/screen-after-film.png" || true
adb shell dumpsys activity activities | grep -E "ResumedActivity|topResumedActivity" > "$OUT/activities.txt" || true
cat "$OUT/activities.txt"
# The emulator's adb link can drop for a moment during a big copy: wait
# for it, and copy the film again until its size matches what the phone
# wrote down.
adb wait-for-device
adb shell run-as "$PKG" cat files/crash-report.txt > "$OUT/crash-report.txt" 2>/dev/null || true
adb shell run-as "$PKG" cat "$LAST" > "$OUT/film-facts.json" 2>/dev/null || true
WANT=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("check",{}).get("bytes",0))' "$OUT/film-facts.json" 2>/dev/null || echo 0)
for try in 1 2 3; do
  adb wait-for-device
  adb exec-out run-as "$PKG" cat "$MP4" > "$OUT/test-film.mp4" 2>/dev/null || true
  GOT=$(stat -c %s "$OUT/test-film.mp4" 2>/dev/null || echo 0)
  [ "$WANT" -gt 0 ] && [ "$GOT" = "$WANT" ] && break
  echo "Film copy $try: $GOT of $WANT bytes; trying again."
  sleep 3
done
adb wait-for-device
adb logcat -d > "$OUT/logcat.txt"
# Lines from the app's own processes, plus crash lines that name it.
PIDS=$(adb shell pidof "$PKG" "$PKG:crash" 2>/dev/null | tr -s ' ' '|' | tr -d '\r')
APP_RE="storyfilm|AndroidRuntime|DEBUG   |MediaCodec|CCodec"
[ -n "$PIDS" ] && APP_RE="$APP_RE| ($PIDS) "
grep -E "$APP_RE" "$OUT/logcat.txt" > "$OUT/logcat-app.txt" || true

[ "$FINISHED" = 1 ] || fail "the test film was not made"
# Only crashes of StoryFilm count; other system apps log harmless errors.
CRASH_RE="Process: app\.storyfilm|Fatal signal.*storyfilm|>>> app\.storyfilm|UnsatisfiedLinkError.*storyfilm|cannot locate symbol.*storyfilm|dlopen failed.*storyfilm|panicked"
if grep -qE "$CRASH_RE" "$OUT/logcat.txt"; then
  fail "a StoryFilm crash is in logcat"
  grep -E -B3 -A25 "$CRASH_RE" "$OUT/logcat.txt" | head -80
fi
grep -q "storyfilm .* starting" "$OUT/logcat.txt" || fail "the Rust side never logged that it started"
grep -E "engines: llama\.cpp .* / stable-diffusion\.cpp" "$OUT/logcat.txt" | head -1
grep -qE "engines: llama\.cpp .* / stable-diffusion\.cpp" "$OUT/logcat.txt" || fail "the AI engines did not load"
grep -E "storyfilm.*phone: " "$OUT/logcat.txt" | head -1
grep -qE "storyfilm.*phone: " "$OUT/logcat.txt" || fail "the Kotlin bridge did not answer"
grep -q "MainActivity" "$OUT/activities-in-background.txt" && fail "Home did not leave the app"
grep -q "Making your film" "$OUT/notifications-while-rendering.txt" \
  || fail "no progress notification while rendering"
grep -q "Your film is ready" "$OUT/notifications-after.txt" || fail "no 'film ready' notification"
grep -E "film ready: " "$OUT/logcat.txt" | head -1
grep -E "test pictures?|picture [0-9]+: (keeping|no faces)" "$OUT/logcat.txt" | head -12
grep -q "test pictures: 3 photos" "$OUT/logcat.txt" \
  || fail "the test film did not use the photos shipped with the app"
# The tall portrait keeps its face: framed around it, or shown whole (D30).
grep -qE "picture 3: (keeping faces in view|tall .*shown whole)" "$OUT/logcat.txt" \
  || fail "the tall test photo was cut to a strip"
grep -q "test picture 3: faces file: .*android.media.FaceDetector" "$OUT/logcat.txt" \
  || fail "the face finder did not run on the test photos"

# The film, as the phone's own player read it.
echo "Film facts:"; cat "$OUT/film-facts.json"; echo
python3 - "$OUT/film-facts.json" <<'PY' || RESULT=1
import json, sys
f = json.load(open(sys.argv[1]))
c = f.get("check") or {}
cap = f.get("captions") or {}
problems = []
if f.get("shots") != 3: problems.append(f"shots {f.get('shots')}, expected 3")
if not c.get("has_video"): problems.append("the phone found no video track")
if not c.get("decoded_frame"): problems.append("the phone could not decode a picture")
if (c.get("width"), c.get("height")) != (1280, 720): problems.append(f"size {c.get('width')}x{c.get('height')}")
if abs(c.get("duration_ms", 0) - 6000) > 400: problems.append(f"duration {c.get('duration_ms')} ms, expected about 6000")
if not 15 <= c.get("mean_brightness", 0) <= 240: problems.append(f"picture brightness {c.get('mean_brightness')}: black or broken?")
for lang in ("ml", "hi"):
    l = cap.get(lang) or {}
    if not l.get("has_letters"): problems.append(f"no {lang} font on the phone")
    if not l.get("joins"): problems.append(f"{lang} letters do not join: {l}")
for p in problems: print(f"::error::{p}"); open("emulator-output/result.txt", "a").write(f"FAIL: {p}\n")
print("film checks:", "ok" if not problems else f"{len(problems)} problems")
sys.exit(1 if problems else 0)
PY

# The same file read here, by ffprobe (a second, independent opinion).
if [ -s "$OUT/test-film.mp4" ]; then
  ls -l "$OUT/test-film.mp4"
  command -v ffprobe >/dev/null || { sudo apt-get update -qq && sudo apt-get install -y -qq ffmpeg >/dev/null; }
  if command -v ffprobe >/dev/null; then
    ffprobe -v error -show_entries stream=codec_name,profile,width,height,avg_frame_rate,nb_frames:format=duration,size \
      -of json "$OUT/test-film.mp4" | tee "$OUT/ffprobe.json"
    ffmpeg -v error -i "$OUT/test-film.mp4" -f null - 2> "$OUT/ffmpeg-decode-errors.txt" \
      || fail "ffmpeg could not decode the film"
    [ -s "$OUT/ffmpeg-decode-errors.txt" ] && { fail "ffmpeg found errors in the film"; head "$OUT/ffmpeg-decode-errors.txt"; }
    # One picture a second, as a contact sheet, to look at.
    ffmpeg -v error -i "$OUT/test-film.mp4" -vf "fps=1,scale=426:-1,tile=3x2" -frames:v 1 "$OUT/test-film-frames.png" || true
    python3 - "$OUT/ffprobe.json" <<'PY' || RESULT=1
import json, sys
p = json.load(open(sys.argv[1]))
s = p["streams"][0]
ok = s["codec_name"] == "h264" and (s["width"], s["height"]) == (1280, 720) and int(s.get("nb_frames", 0)) == 180
print("ffprobe:", s["codec_name"], s.get("profile"), f'{s["width"]}x{s["height"]}', s.get("avg_frame_rate"), s.get("nb_frames"), "frames,", p["format"]["duration"], "s")
if not ok:
    print("::error::ffprobe: not a 1280x720 H.264 film of 180 frames")
    open("emulator-output/result.txt", "a").write("FAIL: ffprobe\n")
    sys.exit(1)
PY
  fi
else
  fail "could not copy the film off the emulator"
fi

if [ -s "$OUT/crash-report.txt" ]; then
  fail "the app saved a crash report"
  cat "$OUT/crash-report.txt"
fi
if grep -q "CrashActivity" "$OUT/activities.txt"; then fail "the crash screen is showing"; fi
if ! adb shell pidof "$PKG" >/dev/null 2>&1; then fail "the app is not running at the end"; fi

# Open the app a second time: it must start again without a crash screen.
if [ "$RESULT" = 0 ]; then
  adb shell am force-stop "$PKG"
  adb shell am start -W -n "$PKG/.LaunchActivity" > /dev/null
  sleep 8
  adb exec-out screencap -p > "$OUT/screen-second-open.png" || true
  adb shell dumpsys activity activities | grep -E "ResumedActivity" | grep -q "MainActivity" \
    || fail "second open did not reach the app screen"
fi

echo "Last app log lines:"
tail -60 "$OUT/logcat-app.txt" || true
[ "$RESULT" = 0 ] && echo "PASS" | tee "$OUT/result.txt"
exit $RESULT
