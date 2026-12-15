#!/usr/bin/env bash
# Fetches the pinned llama.cpp and stable-diffusion.cpp sources into
# native/third_party (not committed). Safe to run again.
set -euo pipefail
cd "$(dirname "$0")/.."
source native/versions.env
DEST=native/third_party
mkdir -p "$DEST"

fetch() { # dir repo commit
  local dir="$DEST/$1" repo=$2 commit=$3
  if [ -d "$dir/.git" ] && [ "$(git -C "$dir" rev-parse HEAD)" = "$commit" ]; then
    echo "$1: already at $commit"; return
  fi
  rm -rf "$dir"; mkdir -p "$dir"
  git -C "$dir" init -q
  git -C "$dir" remote add origin "$repo"
  git -C "$dir" fetch -q --depth 1 origin "$commit"
  git -C "$dir" -c advice.detachedHead=false checkout -q FETCH_HEAD
  echo "$1: $(git -C "$dir" rev-parse HEAD)"
}

fetch llama.cpp "$LLAMA_REPO" "$LLAMA_COMMIT"
fetch sd.cpp "$SD_REPO" "$SD_COMMIT"
# sd.cpp needs only its patched ggml submodule (not webp, webm, cutlass, web UI).
git -C "$DEST/sd.cpp" submodule update -q --init --depth 1 ggml
echo "sd.cpp ggml: $(git -C "$DEST/sd.cpp/ggml" rev-parse HEAD)"

# Our small fixes to the engines (native/patches/<engine>/*.patch), each
# explained in its file. Skipped when already applied.
for dir in native/patches/*/; do
  engine=$(basename "$dir")
  for p in "$dir"*.patch; do
    [ -e "$p" ] || continue
    if git -C "$DEST/$engine" apply --reverse --check "$PWD/$p" 2>/dev/null; then
      echo "$engine: $(basename "$p") already applied"
    else
      git -C "$DEST/$engine" apply "$PWD/$p"
      echo "$engine: applied $(basename "$p")"
    fi
  done
done
