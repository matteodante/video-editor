#!/bin/sh
# Fetches the pinned "Beat This!" small model (MIT, JKU Linz; ONNX export by danigb) that finds the beats and bars of a
# song. `editor-vision/src/beat_this.rs` pins the same files. The apps ship them, so nothing is downloaded at run time.
# Usage: scripts/fetch-beat-model.sh
# Output: vendor/models/beat-this-small/ with the two ONNX files and LICENSE.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
parent=$(cd "$repo/.." && pwd)
if [ ! -e "$repo/.git" ] && [ -f "$parent/Cargo.toml" ] && [ -d "$parent/xtask" ]; then
  root="$parent"
else
  root="$repo"
fi

BASE=https://raw.githubusercontent.com/danigb/beat-this-rs/1ae768e78f1ad83b0ed3886241dc29ffde853c40
OUT="$root/vendor/models/beat-this-small"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# fetch <path in the repository> <file name> <sha256>
fetch() {
  if [ -f "$OUT/$2" ] && [ "$(sha256 "$OUT/$2")" = "$3" ]; then return; fi
  curl --fail --location --silent --show-error --output "$OUT/$2.part" "$BASE/$1"
  actual=$(sha256 "$OUT/$2.part")
  if [ "$actual" != "$3" ]; then
    echo "fetch-beat-model: $2 has checksum $actual, not $3; refusing it" >&2
    rm -f "$OUT/$2.part"
    exit 1
  fi
  mv "$OUT/$2.part" "$OUT/$2"
}

mkdir -p "$OUT"
fetch models/beat_this_small.onnx beat_this_small.onnx a5f8d39d989f31859454ba27afe61c5317ca95e4d9373e6853e5361b8937172f
fetch models/mel_spectrogram.onnx mel_spectrogram.onnx fdd59e65c515331308e4c8841edf99972deca646bdf6197744c2a5b7755e3de9
fetch LICENSE LICENSE 41194de713e07f3dd017aabd9c9980005840997d888ab2d6f82b979bb891c8d5
echo "fetch-beat-model: Beat This! small in $OUT"
