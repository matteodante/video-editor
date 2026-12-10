#!/bin/sh
# Fetches the pinned ONNX Runtime (MIT, Microsoft) that editor-vision loads at run time for local transcription.
# The `ort` crate is built without its download features, so this script is the only way the runtime arrives.
# Usage: scripts/fetch-onnxruntime.sh [macos-arm64|windows-x64]   (default: this machine)
# Output: vendor/onnxruntime/<platform>/ with the shared library, LICENSE and ThirdPartyNotices.txt.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
parent=$(cd "$repo/.." && pwd)
if [ ! -e "$repo/.git" ] && [ -f "$parent/Cargo.toml" ] && [ -d "$parent/xtask" ]; then
  v2="$parent"
else
  v2="$repo"
fi

VERSION=1.31.1
platform=${1:-}
if [ -z "$platform" ]; then
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) platform=macos-arm64 ;;
    MINGW*|MSYS*|CYGWIN*) platform=windows-x64 ;;
    *) echo "fetch-onnxruntime: no pinned runtime for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
  esac
fi
case "$platform" in
  macos-arm64)
    NAME="onnxruntime-osx-arm64-$VERSION"
    ARCHIVE="$NAME.tgz"
    SHA256=2e1344a1926ee50eb25b38153cb6992c3567515aef0e677a1a520a1798896d6f
    LIB="lib/libonnxruntime.$VERSION.dylib"
    OUT_LIB=libonnxruntime.dylib
    ;;
  windows-x64)
    NAME="onnxruntime-win-x64-$VERSION"
    ARCHIVE="$NAME.zip"
    SHA256=5869e26bb25314375f2d5ef1877e3ea06b1543d6c710e6e4a1ec2f7177ab4b2c
    LIB="lib/onnxruntime.dll"
    OUT_LIB=onnxruntime.dll
    ;;
  *) echo "fetch-onnxruntime: unknown platform $platform" >&2; exit 1 ;;
esac
URL="https://github.com/microsoft/onnxruntime/releases/download/v$VERSION/$ARCHIVE"
OUT="$v2/vendor/onnxruntime/$platform"
STAMP="$VERSION $SHA256"

if [ -f "$OUT/$OUT_LIB" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "fetch-onnxruntime: $OUT is already ONNX Runtime $VERSION"
  exit 0
fi
WORK="$v2/vendor/onnxruntime/download"
mkdir -p "$WORK"
FILE="$WORK/$ARCHIVE"
if [ ! -f "$FILE" ]; then
  curl --fail --location --silent --show-error --output "$FILE.part" "$URL"
  mv "$FILE.part" "$FILE"
fi
if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL=$(sha256sum "$FILE" | cut -d' ' -f1)
else
  ACTUAL=$(shasum -a 256 "$FILE" | cut -d' ' -f1)
fi
if [ "$ACTUAL" != "$SHA256" ]; then
  echo "fetch-onnxruntime: $FILE has checksum $ACTUAL, not $SHA256; refusing it" >&2
  rm -f "$FILE"
  exit 1
fi
rm -rf "$WORK/extract"
mkdir -p "$WORK/extract"
case "$ARCHIVE" in
  *.tgz) tar -xzf "$FILE" -C "$WORK/extract" ;;
  *.zip) unzip -q "$FILE" -d "$WORK/extract" ;;
esac
rm -rf "$OUT"
mkdir -p "$OUT"
cp "$WORK/extract/$NAME/$LIB" "$OUT/$OUT_LIB"
cp "$WORK/extract/$NAME/LICENSE" "$OUT/LICENSE"
cp "$WORK/extract/$NAME/ThirdPartyNotices.txt" "$OUT/ThirdPartyNotices.txt"
printf '%s\n' "$STAMP" > "$OUT/stamp.txt"
rm -rf "$WORK/extract"
echo "fetch-onnxruntime: ONNX Runtime $VERSION ($platform) in $OUT"
