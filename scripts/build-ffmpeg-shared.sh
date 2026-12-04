#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
parent=$(cd "$repo/.." && pwd)
if [ ! -e "$repo/.git" ] && [ -f "$parent/Cargo.toml" ] && [ -d "$parent/xtask" ]; then
  root="$parent"
else
  root="$repo"
fi

VERSION=9.0.2
URL="https://ffmpeg.org/releases/ffmpeg-$VERSION.tar.xz"
SHA256=8c3850283eb25fa026482078a04051e0be17347b09ef81a0849bec15a96e002e
MIN_MACOS=13.0

if [ "$(uname -s)" != "Darwin" ]; then
  echo "build-ffmpeg-shared: macOS only for now (the Windows build is a separate script)" >&2
  exit 1
fi
arch=$(uname -m)
OUT="$root/vendor/ffmpeg/macos-$arch"
WORK="$root/vendor/ffmpeg/build"
CONFIGURE="--enable-shared --disable-static --enable-pic --disable-autodetect --enable-videotoolbox --enable-audiotoolbox \
--enable-zlib --disable-programs --disable-doc --disable-network --install-name-dir=@rpath \
--extra-cflags=-mmacosx-version-min=$MIN_MACOS --extra-ldflags=-mmacosx-version-min=$MIN_MACOS"
# configure records its line in avcodec_configuration(); installing through NEUTRAL, a symlink to OUT, keeps the checkout
# path out of the shipped dylibs.
NEUTRAL=/tmp/video-editor-ffmpeg-macos
STAMP="$VERSION $SHA256 neutral-prefix-v1 $CONFIGURE"

if [ -f "$OUT/lib/libavcodec.dylib" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "build-ffmpeg-shared: $OUT is already FFmpeg $VERSION built this way"
  exit 0
fi

mkdir -p "$WORK"
TARBALL="$WORK/ffmpeg-$VERSION.tar.xz"
if [ ! -f "$TARBALL" ]; then
  curl --fail --location --silent --show-error --output "$TARBALL.part" "$URL"
  mv "$TARBALL.part" "$TARBALL"
fi
ACTUAL=$(shasum -a 256 "$TARBALL" | cut -d' ' -f1)
if [ "$ACTUAL" != "$SHA256" ]; then
  echo "build-ffmpeg-shared: $TARBALL has checksum $ACTUAL, not $SHA256; refusing to build it" >&2
  rm -f "$TARBALL"
  exit 1
fi

SRC="$WORK/ffmpeg-$VERSION"
rm -rf "$SRC" "$OUT"
mkdir -p "$OUT"
ln -sfn "$OUT" "$NEUTRAL"
tar -xJf "$TARBALL" -C "$WORK"
jobs=${FFMPEG_JOBS:-$(sysctl -n hw.ncpu)}
# shellcheck disable=SC2086
(cd "$SRC" && ./configure --prefix="$NEUTRAL" $CONFIGURE && make -j"$jobs" && make install)

license=$(sed -n 's/^#define FFMPEG_LICENSE "\(.*\)"/\1/p' "$SRC/config.h")
if [ "$license" != "LGPL version 2.1 or later" ]; then
  echo "build-ffmpeg-shared: configure chose the licence '$license'" >&2
  exit 1
fi
for lib in "$OUT"/lib/*.dylib; do
  [ -L "$lib" ] && continue
  if otool -L "$lib" | tail -n +2 | grep -v -e '@rpath/' -e '/usr/lib/' -e '/System/Library/' >/dev/null; then
    echo "build-ffmpeg-shared: $lib links outside the system:" >&2
    otool -L "$lib" >&2
    exit 1
  fi
done

cp "$SRC/COPYING.LGPLv2.1" "$OUT/COPYING.LGPLv2.1"
cat > "$OUT/NOTICE.txt" <<EOF
FFmpeg $VERSION, built for the video-editor engine from the official source:
  $URL
  SHA-256 $SHA256
configure $CONFIGURE
Licence chosen by configure: $license. No external library is linked (COPYING.LGPLv2.1).
FFmpeg is a trademark of Fabrice Bellard. https://ffmpeg.org
EOF
printf '%s' "$STAMP" > "$OUT/stamp.txt"
rm -rf "$SRC"
echo "build-ffmpeg-shared: $OUT holds FFmpeg $VERSION ($(du -sh "$OUT" | cut -f1)), licence: $license"
