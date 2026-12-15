#!/usr/bin/env bash
# Builds libsf_llm.so and libsf_image.so.
#   ci/build-native.sh host <out_dir>          for tests on the build machine
#   ci/build-native.sh <android_abi> <out_dir> e.g. arm64-v8a, x86_64
set -euo pipefail
cd "$(dirname "$0")/.."
TARGET=${1:?target}
OUT=${2:?out dir}
source native/versions.env
ci/fetch-native.sh

ARGS=(-G Ninja -DCMAKE_BUILD_TYPE=Release
      -DSF_LLAMA_LABEL="$LLAMA_LABEL" -DSF_SD_LABEL="$SD_LABEL")
if [ "$TARGET" != host ]; then
  NDK=${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}
  ARGS+=(-DCMAKE_TOOLCHAIN_FILE="$NDK/build/cmake/android.toolchain.cmake"
         -DANDROID_ABI="$TARGET" -DANDROID_PLATFORM=android-28
         -DANDROID_STL=c++_static -DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON)
  if [ "$TARGET" = arm64-v8a ]; then
    # ARMv8.2 with dot product and fp16: every arm64 phone chip since about
    # 2018 (Cortex-A55/A75 and newer). See docs/DECISIONS.md.
    ARGS+=(-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16)
  fi
fi

mkdir -p "$OUT"
for engine in llm image; do
  B="native/build/$TARGET/$engine"
  cmake -S "native/$engine" -B "$B" "${ARGS[@]}"
  cmake --build "$B" --target "sf_$engine" -j "$(nproc)"
  cp "$B/libsf_$engine.so" "$OUT/"
  if [ "$TARGET" = host ] && [ "$engine" = image ]; then
    # The trimmed word lists still serve both picture models (D18).
    cmake --build "$B" --target sf_image_vocab_test -j "$(nproc)"
    "$B/sf_image_vocab_test"
  fi
  if [ "$TARGET" != host ]; then
    # Debug symbols make these libraries 5 times bigger. Gradle strips them
    # too, but a small file is quicker to check and to cache.
    "$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip" --strip-unneeded "$OUT/libsf_$engine.so"
  fi
done
ls -l "$OUT"
