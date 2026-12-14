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
adb shell run-as "$PKG" sh -c 'mkdir -p files && touch files/autorun'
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
grep -E "storyfilm|AndroidRuntime|DEBUG|libc|linker|Slint|slint" "$OUT/logcat.txt" > "$OUT/logcat-app.txt" || true

[ "$FINISHED" = 1 ] || fail "the test film was not made"
if grep -qE "FATAL EXCEPTION|Fatal signal|UnsatisfiedLinkError|cannot locate symbol|dlopen failed" "$OUT/logcat.txt"; then
  fail "a crash is in logcat"
  grep -E -A20 "FATAL EXCEPTION|Fatal signal|UnsatisfiedLinkError|cannot locate symbol|dlopen failed" "$OUT/logcat.txt" | head -60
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
tail -40 "$OUT/logcat-app.txt" || true
[ "$RESULT" = 0 ] && echo "PASS" | tee "$OUT/result.txt"
exit $RESULT
