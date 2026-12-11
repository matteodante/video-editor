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
. "$here/ffmpeg-codec-libs.sh"

if [ "$(uname -s)" != "Darwin" ]; then
  echo "build-ffmpeg-shared: macOS only for now (the Windows build is a separate script)" >&2
  exit 1
fi
arch=$(uname -m)
OUT="$root/vendor/ffmpeg/macos-$arch"
WORK="$root/vendor/ffmpeg/build"
CONFIGURE="--enable-shared --disable-static --enable-pic --disable-autodetect --enable-videotoolbox --enable-audiotoolbox \
--enable-zlib --enable-libvpx --enable-libdav1d --enable-libsvtav1 --enable-libopus --pkg-config-flags=--static \
--disable-programs --disable-doc --disable-debug --disable-network --install-name-dir=@rpath \
--extra-cflags=-mmacosx-version-min=$MIN_MACOS --extra-ldflags=-mmacosx-version-min=$MIN_MACOS"
# configure records its line in avcodec_configuration(); installing through NEUTRAL, a symlink to OUT, keeps the checkout
# path out of the shipped dylibs. The codec libraries build and install as static libraries in DEPS, a neutral folder of
# their own, and FFmpeg finds them only through DEPS's pkg-config folder, never a system or Homebrew copy.
NEUTRAL=/tmp/video-editor-ffmpeg-macos
DEPS=/tmp/video-editor-ffmpeg-macos-deps
STAMP="$VERSION $SHA256 $CODEC_LIBS_STAMP neutral-prefix-v1 strip-x-v1 $CONFIGURE"

if [ -f "$OUT/lib/libavcodec.dylib" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "build-ffmpeg-shared: $OUT is already FFmpeg $VERSION built this way"
  exit 0
fi
for tool in cmake meson ninja pkg-config; do
  if ! command -v "$tool" >/dev/null; then
    echo "build-ffmpeg-shared: $tool is missing (brew install cmake meson ninja pkg-config)" >&2
    exit 1
  fi
done

mkdir -p "$WORK"
fetch() {
  if [ ! -f "$WORK/$3" ]; then
    curl --fail --location --silent --show-error --output "$WORK/$3.part" "$1"
    mv "$WORK/$3.part" "$WORK/$3"
  fi
  actual=$(shasum -a 256 "$WORK/$3" | cut -d' ' -f1)
  if [ "$actual" != "$2" ]; then
    echo "build-ffmpeg-shared: $WORK/$3 has checksum $actual, not $2; refusing to build it" >&2
    rm -f "$WORK/$3"
    exit 1
  fi
}
fetch "$URL" "$SHA256" "ffmpeg-$VERSION.tar.xz"
fetch "$VPX_URL" "$VPX_SHA256" "libvpx-$VPX_VERSION.tar.gz"
fetch "$DAV1D_URL" "$DAV1D_SHA256" "dav1d-$DAV1D_VERSION.tar.xz"
fetch "$SVTAV1_URL" "$SVTAV1_SHA256" "SVT-AV1-v$SVTAV1_VERSION.tar.bz2"
fetch "$OPUS_URL" "$OPUS_SHA256" "opus-$OPUS_VERSION.tar.gz"

jobs=${FFMPEG_JOBS:-$(sysctl -n hw.ncpu)}
rm -rf "$DEPS"
mkdir -p "$DEPS/src"
codec_libs_unpack "$WORK" "$DEPS/src"
MACOSX_DEPLOYMENT_TARGET=$MIN_MACOS
PKG_CONFIG_LIBDIR="$DEPS/lib/pkgconfig"
PKG_CONFIG_PATH=
export MACOSX_DEPLOYMENT_TARGET PKG_CONFIG_LIBDIR PKG_CONFIG_PATH
(cd "$DEPS/src/libvpx-$VPX_VERSION" && ./configure --prefix="$DEPS" --target="$arch-darwin22-gcc" --enable-static \
  --disable-shared --enable-pic --disable-vp8 --enable-vp9-highbitdepth --disable-libyuv --disable-webm-io \
  --disable-examples --disable-tools --disable-docs --disable-unit-tests && make -j"$jobs" && make install)
meson setup "$DEPS/src/dav1d-build" "$DEPS/src/dav1d-$DAV1D_VERSION" --prefix="$DEPS" --libdir=lib \
  --buildtype=release --default-library=static -Denable_tools=false -Denable_tests=false
meson install -C "$DEPS/src/dav1d-build"
# EXCLUDE_HASH: the archive is no git checkout, and without it SVT-AV1 would stamp the enclosing repository's commit.
cmake -S "$DEPS/src/SVT-AV1-v$SVTAV1_VERSION" -B "$DEPS/src/svt-av1-build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$DEPS" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF -DBUILD_APPS=OFF \
  -DBUILD_TESTING=OFF -DSVT_AV1_LTO=OFF -DEXCLUDE_HASH=ON
cmake --build "$DEPS/src/svt-av1-build"
cmake --install "$DEPS/src/svt-av1-build"
(cd "$DEPS/src/opus-$OPUS_VERSION" && ./configure --prefix="$DEPS" --enable-static --disable-shared --disable-doc \
  --disable-extra-programs && make -j"$jobs" && make install)
if ls "$DEPS"/lib/*.dylib >/dev/null 2>&1; then
  echo "build-ffmpeg-shared: a codec library installed a dylib in $DEPS/lib; libavcodec links them statically" >&2
  exit 1
fi

SRC="$WORK/ffmpeg-$VERSION"
rm -rf "$SRC" "$OUT"
mkdir -p "$OUT"
ln -sfn "$OUT" "$NEUTRAL"
tar -xJf "$WORK/ffmpeg-$VERSION.tar.xz" -C "$WORK"
# shellcheck disable=SC2086
(cd "$SRC" && ./configure --prefix="$NEUTRAL" $CONFIGURE && make -j"$jobs" && make install)

license=$(sed -n 's/^#define FFMPEG_LICENSE "\(.*\)"/\1/p' "$SRC/config.h")
if [ "$license" != "LGPL version 2.1 or later" ]; then
  echo "build-ffmpeg-shared: configure chose the licence '$license'" >&2
  exit 1
fi
codec_libs_check_config "$SRC"
for lib in "$OUT"/lib/*.dylib; do
  [ -L "$lib" ] && continue
  # Strip local and debug symbols while preserving global symbols required for dynamic linking, then re-sign ad-hoc.
  strip -x "$lib"
  codesign --force --sign - "$lib"
  if otool -L "$lib" | tail -n +2 | grep -v -e '@rpath/' -e '/usr/lib/' -e '/System/Library/' >/dev/null; then
    echo "build-ffmpeg-shared: $lib links outside the system:" >&2
    otool -L "$lib" >&2
    exit 1
  fi
  if LC_ALL=C grep -a -q -F -e "$root" -e "$HOME" "$lib"; then
    echo "build-ffmpeg-shared: $lib holds a path of this machine ($root or $HOME)" >&2
    exit 1
  fi
done

cp "$SRC/COPYING.LGPLv2.1" "$OUT/COPYING.LGPLv2.1"
{
  cat <<EOF
FFmpeg $VERSION, built for the video-editor engine from the official source:
  $URL
  SHA-256 $SHA256
configure $CONFIGURE
Licence chosen by configure: $license (COPYING.LGPLv2.1). Besides the libraries below it links only macOS system
libraries and frameworks.
FFmpeg is a trademark of Fabrice Bellard. https://ffmpeg.org

EOF
  codec_libs_notice "$DEPS/src"
} > "$OUT/NOTICE.txt"
printf '%s' "$STAMP" > "$OUT/stamp.txt"
rm -rf "$SRC" "$DEPS"
echo "build-ffmpeg-shared: $OUT holds FFmpeg $VERSION ($(du -sh "$OUT" | cut -f1)), licence: $license"
