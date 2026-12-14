#!/usr/bin/env bash
# Builds and checks a debug APK for one ABI.
# Usage: ci/build-apk.sh <arm64-v8a|x86_64> <output.apk>
set -euo pipefail
ABI="$1"
OUT="$2"
API=28 # minSdk (Android 9), see D13
case "$ABI" in
  arm64-v8a) TRIPLE=aarch64-linux-android ;;
  x86_64) TRIPLE=x86_64-linux-android ;;
  *) echo "unknown ABI $ABI"; exit 1 ;;
esac
JNI=android/app/src/main/jniLibs
BT="$ANDROID_HOME/build-tools/36.0.0"

echo "::group::Rust library for $ABI"
rm -rf "$JNI"
cargo ndk -t "$ABI" --platform "$API" -o "$JNI" build -p storyfilm-app --release --locked
ls -la "$JNI/$ABI"
echo "::endgroup::"

echo "::group::Engines (llama.cpp, stable-diffusion.cpp) for $ABI"
ENG="native/build/$ABI-out"
if [ -f "$ENG/libsf_llm.so" ] && [ -f "$ENG/libsf_image.so" ]; then
  echo "Engines from cache."
else
  ci/build-native.sh "$ABI" "$ENG"
fi
cp "$ENG"/libsf_*.so "$JNI/$ABI/"
echo "::endgroup::"

for so in "$JNI/$ABI"/*.so; do
  python3 ci/check-native-lib.py "$so" "$ANDROID_NDK_HOME" "$TRIPLE" "$API"
done

echo "::group::Gradle"
# Maven Central sometimes answers "429 Too Many Requests". Try 3 times.
for attempt in 1 2 3; do
  if (cd android && gradle --no-daemon assembleDebug :app:mergeReleaseAssets -PstoryfilmAbis="$ABI"); then break; fi
  [ "$attempt" = 3 ] && { echo "::error::Gradle failed 3 times"; exit 1; }
  echo "::warning::Gradle failed (attempt $attempt). Waiting, then trying again."
  sleep $((attempt * 60))
done
echo "::endgroup::"

APK=android/app/build/outputs/apk/debug/app-debug.apk
# The test photos live in src/debug: in the test build, never in a
# release (D29).
if ! unzip -l "$APK" | grep -q "assets/testpics/photo-test-0.jpg"; then
  echo "::error::The test build is missing its test photos."
  exit 1
fi
REL=android/app/build/intermediates/assets/release
[ -d "$REL" ] || { echo "::error::Release assets were not merged ($REL)."; exit 1; }
if find "$REL" -path "*testpics*" | grep -q .; then
  echo "::error::The test photos would go into the release build."
  exit 1
fi
echo "Test photos: in the test build, not in a release."
"$BT/zipalign" -c -P 16 -v 4 "$APK" | tail -1
# Only these permissions. INTERNET is for downloading models, voices and
# fonts (ci/check-network-rule.py keeps it to the downloader). The rest
# keep film making going in the background with a progress notification
# (RenderService.kt, docs/DECISIONS.md D21).
PERMS=$("$BT/aapt2" dump permissions "$APK" | sed -n "s/^uses-permission: name='\(.*\)'.*/\1/p" | sort)
echo "Permissions: $(echo $PERMS)"
ALLOWED="android.permission.INTERNET
android.permission.FOREGROUND_SERVICE
android.permission.FOREGROUND_SERVICE_DATA_SYNC
android.permission.FOREGROUND_SERVICE_MEDIA_PROCESSING
android.permission.POST_NOTIFICATIONS
android.permission.WAKE_LOCK"
for p in $PERMS; do
  if ! grep -qx "$p" <<< "$ALLOWED"; then
    echo "::error::The APK asks for $p, which StoryFilm does not need."
    exit 1
  fi
done
"$BT/aapt2" dump badging "$APK" | grep -E "^package|sdkVersion|native-code|launchable-activity"
"$BT/apksigner" verify --print-certs "$APK" | grep -E "Signer #1 certificate (DN|SHA-256)"
# The APK must be signed with the permanent key, or it will not install
# over the version on the phone.
if [ -n "${STORYFILM_KEYSTORE_FILE:-}" ]; then
  WANT=$(keytool -exportcert -keystore "$STORYFILM_KEYSTORE_FILE" -storepass android -alias androiddebugkey | sha256sum | cut -d' ' -f1)
  GOT=$("$BT/apksigner" verify --print-certs "$APK" | sed -n 's/^Signer #1 certificate SHA-256 digest: //p')
  if [ "$WANT" != "$GOT" ]; then
    echo "::error::The APK is signed with $GOT, not the permanent key $WANT."
    exit 1
  fi
  echo "Signed with the permanent key."
fi
mkdir -p "$(dirname "$OUT")"
cp "$APK" "$OUT"
ls -la "$OUT"
# What takes space, and fail if the APK grew more than 10% (ci/apk-size.json).
python3 ci/apk-size.py "$OUT" "$ABI"
