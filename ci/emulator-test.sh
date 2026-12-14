#!/usr/bin/env bash
# Installs the x86_64 APK on the emulator, opens it, presses Run (through
# the autorun file), and waits for the test film. Fails on any crash.
# Saves logcat, screenshots and any crash report in emulator-output/.
set -uo pipefail
APK=dist/storyfilm-debug-x86_64.apk
PKG=app.storyfilm
OUT=emulator-output
FILM=files/storyfilm/projects/sample_ml/files/film.json
mkdir -p "$OUT"
fail() { echo "::error::$1"; echo "FAIL: $1" >> "$OUT/result.txt"; RESULT=1; }
RESULT=0

adb wait-for-device
echo "Emulator: Android $(adb shell getprop ro.build.version.release), $(adb shell getprop ro.product.cpu.abi)" | tee "$OUT/device.txt"
adb install -r "$APK" || { fail "install failed"; exit 1; }
adb logcat -c

# Press Run automatically: the app looks for this file at start.
# (adb shell re-splits its arguments, so use one plain command per call.)
adb shell run-as "$PKG" mkdir -p files
adb shell run-as "$PKG" touch files/autorun
adb shell run-as "$PKG" ls -l files/autorun || fail "could not make the autorun file"
adb shell am start -W -n "$PKG/.LaunchActivity" | tee "$OUT/am-start.txt"

FINISHED=0
for i in $(seq 1 100); do
  sleep 3
  if adb shell run-as "$PKG" ls "$FILM" >/dev/null 2>&1; then
    FINISHED=1
    echo "Test film finished after about $((i * 3)) s."
    break
  fi
  if ! adb shell pidof "$PKG" >/dev/null 2>&1; then
    echo "The app process is gone after about $((i * 3)) s."
    break
  fi
  if [ $((i % 10)) -eq 0 ]; then echo "Still running ($((i * 3)) s)..."; fi
done
sleep 2

adb exec-out screencap -p > "$OUT/screen-after-run.png" || true
adb shell dumpsys activity activities | grep -E "ResumedActivity|topResumedActivity" > "$OUT/activities.txt" || true
cat "$OUT/activities.txt"
adb shell run-as "$PKG" cat files/crash-report.txt > "$OUT/crash-report.txt" 2>/dev/null || true
adb shell run-as "$PKG" cat files/storyfilm/projects/sample_ml/project.json > "$OUT/project.json" 2>/dev/null || true
adb logcat -d > "$OUT/logcat.txt"
# Lines from the app's own processes, plus crash lines that name it.
PIDS=$(adb shell pidof "$PKG" "$PKG:crash" 2>/dev/null | tr -s ' ' '|' | tr -d '\r')
APP_RE="storyfilm|AndroidRuntime|DEBUG   "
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
# Both AI engines load (libsf_llm.so, libsf_image.so) and the Kotlin
# bridge answers (it reads the phone).
grep -E "engines: llama\.cpp .* / stable-diffusion\.cpp" "$OUT/logcat.txt" | head -1
grep -qE "engines: llama\.cpp .* / stable-diffusion\.cpp" "$OUT/logcat.txt" || fail "the AI engines did not load"
grep -E "storyfilm.*phone: " "$OUT/logcat.txt" | head -1
grep -qE "storyfilm.*phone: " "$OUT/logcat.txt" || fail "the Kotlin bridge did not answer"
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
tail -40 "$OUT/logcat-app.txt" || true
[ "$RESULT" = 0 ] && echo "PASS" | tee "$OUT/result.txt"
exit $RESULT
