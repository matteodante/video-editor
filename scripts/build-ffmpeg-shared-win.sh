#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
parent=$(cd "$repo/.." && pwd)
if [ ! -e "$repo/.git" ] && [ -f "$parent/Cargo.toml" ] && [ -d "$parent/xtask" ]; then
  v2="$parent"
else
  v2="$repo"
fi

FFMPEG_VERSION=9.0.2
FFMPEG_URL="https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
FFMPEG_SHA256=8c3850283eb25fa026482078a04051e0be17347b09ef81a0849bec15a96e002e
NVCODEC_VERSION=n13.1.15.0
NVCODEC_URL="https://github.com/FFmpeg/nv-codec-headers/archive/refs/tags/$NVCODEC_VERSION.tar.gz"
NVCODEC_SHA256=2255bc74d038b95aa4be30f5f66322c2176acbdb90ada1851db6993536fbeaf7
AMF_VERSION=v1.5.3
AMF_URL="https://github.com/GPUOpen-LibrariesAndSDKs/AMF/releases/download/$AMF_VERSION/AMF-headers-$AMF_VERSION.tar.gz"
AMF_SHA256=0f521ad98041f8001147cded4a660127f18b1c27a801a5cd691bda1fa48381be
ZLIB_VERSION=1.3.1
ZLIB_URL="https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz"
ZLIB_SHA256=9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23
. "$here/ffmpeg-codec-libs.sh"
# dav1d builds with meson and ninja, SVT-AV1 with CMake: official portable releases, so nothing needs root.
CMAKE_VERSION=4.5.1
CMAKE_URL="https://github.com/Kitware/CMake/releases/download/v$CMAKE_VERSION/cmake-$CMAKE_VERSION-linux-x86_64.tar.gz"
CMAKE_SHA256=83b71181fb62b4fe8f26067a9321448572e7a43bd04ff6c7f54a24c33698f16d
MESON_VERSION=1.12.1
MESON_URL="https://github.com/mesonbuild/meson/releases/download/$MESON_VERSION/meson-$MESON_VERSION.tar.gz"
MESON_SHA256=ab0a6ca09f8ef70c564c8241fb5a23957886a0b53fb58412b5e07eaf07dba743
NINJA_VERSION=1.13.2
NINJA_URL="https://github.com/ninja-build/ninja/releases/download/v$NINJA_VERSION/ninja-linux.zip"
NINJA_SHA256=5749cbc4e668273514150a80e387a957f933c6ed3f5f11e03fb30955e2bbead6
# The win32 thread model's compiler: the posix one's runtime pulls libwinpthread-1.dll into avutil even with FFmpeg's
# own Windows threads (found on Windows, 26 Nov 2026). g++ only because SVT-AV1's CMake project declares C++; its
# library is C. Every Ubuntu 24.04 (noble) .deb is pinned by version and SHA-256 instead of unpinned apt-get download.
UBUNTU_POOL=http://archive.ubuntu.com/ubuntu/pool/universe
BINUTILS_MINGW_VERSION=2.41.90.20240122-1ubuntu1+11.4
BINUTILS_MINGW_URL="$UBUNTU_POOL/b/binutils-mingw-w64/binutils-mingw-w64-x86-64_${BINUTILS_MINGW_VERSION}_amd64.deb"
BINUTILS_MINGW_SHA256=28bfabbf64a68813a56360bca056072af9ff71ef4090a4b8a8a085afcda3e4dd
GCC_MINGW_VERSION=13.2.0-6ubuntu1+26.1
GCC_MINGW_BASE_URL="$UBUNTU_POOL/g/gcc-mingw-w64/gcc-mingw-w64-base_${GCC_MINGW_VERSION}_amd64.deb"
GCC_MINGW_BASE_SHA256=a30c07e807e9874ea93909448c5d6d37f9569ebe60ad32de8e490aad198538a3
GCC_MINGW_WIN32_URL="$UBUNTU_POOL/g/gcc-mingw-w64/gcc-mingw-w64-x86-64-win32_${GCC_MINGW_VERSION}_amd64.deb"
GCC_MINGW_WIN32_SHA256=80e1430303e1a619fc9cfc66225893d81486e52801e1916b712d8111d100ae38
GCC_MINGW_RUNTIME_URL="$UBUNTU_POOL/g/gcc-mingw-w64/gcc-mingw-w64-x86-64-win32-runtime_${GCC_MINGW_VERSION}_amd64.deb"
GCC_MINGW_RUNTIME_SHA256=7ac09bc7f283f1148c8e1697373db069c1d4364a9f5fa58bb66c8a93760b8b65
GXX_MINGW_WIN32_URL="$UBUNTU_POOL/g/gcc-mingw-w64/g++-mingw-w64-x86-64-win32_${GCC_MINGW_VERSION}_amd64.deb"
GXX_MINGW_WIN32_SHA256=82ff9a2137f31c16c8cc8dd63b39c1a14416e1246033c7246b8070b7383d189a
NASM_VERSION=2.16.01-1build1
NASM_URL="$UBUNTU_POOL/n/nasm/nasm_${NASM_VERSION}_amd64.deb"
NASM_SHA256=22eede0f2dd62343b0298182f62f7485704fe02f166395b02c92a8883377e0b3
MINGW_DEV_VERSION=12.0.0-3
MINGW_POOL="$UBUNTU_POOL/m/mingw-w64"
MINGW_DEV_URL="$MINGW_POOL/mingw-w64-x86-64-dev_${MINGW_DEV_VERSION}_all.deb"
MINGW_DEV_SHA256=880be175362adef96bbe1fa9606308b55fe8bec89b7992040d9bad1041869152
MINGW_COMMON_URL="$MINGW_POOL/mingw-w64-common_${MINGW_DEV_VERSION}_all.deb"
MINGW_COMMON_SHA256=ceae1609618fce5e404d47ea3d1ab6af447705e05594ab1536ff835ecd876dc1
TOOLCHAIN_STAMP="$BINUTILS_MINGW_VERSION $GCC_MINGW_VERSION $NASM_VERSION $MINGW_DEV_VERSION"

HOST=x86_64-w64-mingw32
CONFIGURE="--target-os=mingw32 --arch=x86_64 --enable-cross-compile --cross-prefix=$HOST- \
--enable-shared --disable-static --disable-autodetect --enable-w32threads \
--enable-d3d11va --enable-d3d12va --enable-dxva2 --enable-mediafoundation \
--enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-cuvid --enable-amf --enable-zlib \
--enable-libvpx --enable-libdav1d --enable-libsvtav1 --enable-libopus --pkg-config-flags=--static \
--disable-avdevice --disable-avfilter --disable-programs --disable-doc --disable-debug --disable-network \
--extra-ldflags=-static-libgcc"
# Every path configure sees goes through NEUTRAL, a symlink to the real work folder, because FFmpeg records its configure
# line in avcodec_configuration() and the release scan refuses a build machine's home folder in a shipped binary.
NEUTRAL=/tmp/video-editor-ffmpeg-win
STAMP="$FFMPEG_VERSION $FFMPEG_SHA256 $NVCODEC_VERSION $AMF_VERSION $ZLIB_VERSION $TOOLCHAIN_STAMP $CODEC_LIBS_STAMP \
neutral-prefix-v1 $CONFIGURE"

if [ "$(uname -s)" != "Linux" ]; then
  echo "build-ffmpeg-shared-win: this script cross-compiles on Linux (on Windows: inside WSL)" >&2
  exit 1
fi
OUT="$v2/vendor/ffmpeg/windows-x86_64"
WORK="${WORK:-$HOME/.cache/video-editor-ffmpeg-win}"
if [ -f "$OUT/lib/avcodec.lib" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "build-ffmpeg-shared-win: $OUT is already FFmpeg $FFMPEG_VERSION built this way"
  exit 0
fi
LIBEXE=$(ls -d "/mnt/c/Program Files/Microsoft Visual Studio/2022/"*/VC/Tools/MSVC/*/bin/Hostx64/x64/lib.exe 2>/dev/null | sort | tail -1)
if [ -z "$LIBEXE" ]; then
  echo "build-ffmpeg-shared-win: no MSVC lib.exe under C:\\Program Files\\Microsoft Visual Studio\\2022" >&2
  exit 1
fi
mkdir -p "$WORK/downloads"
ln -sfn "$WORK" "$NEUTRAL"
JOBS=$(nproc 2>/dev/null || echo 4)

fetch() {
  target="$WORK/downloads/$3"
  if [ ! -f "$target" ]; then
    curl --fail --location --silent --show-error --output "$target.part" "$1"
    mv "$target.part" "$target"
  fi
  actual=$(sha256sum "$target" | cut -d' ' -f1)
  if [ "$actual" != "$2" ]; then
    echo "build-ffmpeg-shared-win: $3 has checksum $actual, not $2; refusing to build it" >&2
    rm -f "$target"
    exit 1
  fi
  echo "$target"
}

TOOLROOT="$WORK/toolchain/root"
if [ "$(cat "$WORK/toolchain/stamp.txt" 2>/dev/null)" != "$TOOLCHAIN_STAMP" ]; then
  rm -rf "$WORK/toolchain"
  mkdir -p "$TOOLROOT" "$WORK/toolchain/bin"
  dpkg -x "$(fetch "$BINUTILS_MINGW_URL" "$BINUTILS_MINGW_SHA256" "binutils-mingw-w64-x86-64_${BINUTILS_MINGW_VERSION}_amd64.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$GCC_MINGW_BASE_URL" "$GCC_MINGW_BASE_SHA256" "gcc-mingw-w64-base_${GCC_MINGW_VERSION}_amd64.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$GCC_MINGW_WIN32_URL" "$GCC_MINGW_WIN32_SHA256" "gcc-mingw-w64-x86-64-win32_${GCC_MINGW_VERSION}_amd64.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$GCC_MINGW_RUNTIME_URL" "$GCC_MINGW_RUNTIME_SHA256" "gcc-mingw-w64-x86-64-win32-runtime_${GCC_MINGW_VERSION}_amd64.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$GXX_MINGW_WIN32_URL" "$GXX_MINGW_WIN32_SHA256" "g++-mingw-w64-x86-64-win32_${GCC_MINGW_VERSION}_amd64.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$NASM_URL" "$NASM_SHA256" "nasm_${NASM_VERSION}_amd64.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$MINGW_COMMON_URL" "$MINGW_COMMON_SHA256" "mingw-w64-common_${MINGW_DEV_VERSION}_all.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$MINGW_DEV_URL" "$MINGW_DEV_SHA256" "mingw-w64-x86-64-dev_${MINGW_DEV_VERSION}_all.deb")" "$TOOLROOT"
  for tool in gcc g++ cpp gcc-ar gcc-nm gcc-ranlib; do
    ln -sf "$TOOLROOT/usr/bin/$HOST-$tool-win32" "$WORK/toolchain/bin/$HOST-$tool"
  done
  printf '%s' "$TOOLCHAIN_STAMP" > "$WORK/toolchain/stamp.txt"
fi
TOOLS="$WORK/tools"
if [ "$(cat "$TOOLS/stamp.txt" 2>/dev/null)" != "$CMAKE_VERSION $MESON_VERSION $NINJA_VERSION" ]; then
  rm -rf "$TOOLS"
  mkdir -p "$TOOLS/bin"
  tar -xzf "$(fetch "$CMAKE_URL" "$CMAKE_SHA256" "cmake-$CMAKE_VERSION-linux-x86_64.tar.gz")" -C "$TOOLS"
  tar -xzf "$(fetch "$MESON_URL" "$MESON_SHA256" "meson-$MESON_VERSION.tar.gz")" -C "$TOOLS"
  python3 -m zipfile -e "$(fetch "$NINJA_URL" "$NINJA_SHA256" "ninja-$NINJA_VERSION-linux.zip")" "$TOOLS/bin"
  chmod +x "$TOOLS/bin/ninja"
  ln -sf "$TOOLS/cmake-$CMAKE_VERSION-linux-x86_64/bin/cmake" "$TOOLS/bin/cmake"
  printf '#!/bin/sh\nexec python3 "%s" "$@"\n' "$TOOLS/meson-$MESON_VERSION/meson.py" > "$TOOLS/bin/meson"
  chmod +x "$TOOLS/bin/meson"
  printf '%s' "$CMAKE_VERSION $MESON_VERSION $NINJA_VERSION" > "$TOOLS/stamp.txt"
fi
PATH="$TOOLS/bin:$WORK/toolchain/bin:$TOOLROOT/usr/bin:$PATH"
export PATH
"$HOST-gcc" --version | head -1
"$HOST-g++" --version | head -1
nasm --version | head -1
echo "cmake $(cmake --version | head -1), meson $(meson --version), ninja $(ninja --version)"

PREFIX="$NEUTRAL/prefix"
rm -rf "$PREFIX" "$WORK/src" "$WORK/install"
mkdir -p "$PREFIX/include" "$PREFIX/lib/pkgconfig" "$WORK/src"

tar -xzf "$(fetch "$ZLIB_URL" "$ZLIB_SHA256" "zlib-$ZLIB_VERSION.tar.gz")" -C "$WORK/src"
(cd "$WORK/src/zlib-$ZLIB_VERSION" && make -f win32/Makefile.gcc PREFIX="$HOST-" -j"$JOBS" libz.a >/dev/null &&
  cp zlib.h zconf.h "$PREFIX/include/" && cp libz.a "$PREFIX/lib/")
cat > "$PREFIX/lib/pkgconfig/zlib.pc" <<PC
prefix=$PREFIX
Name: zlib
Description: zlib
Version: $ZLIB_VERSION
Libs: -L\${prefix}/lib -lz
Cflags: -I\${prefix}/include
PC

tar -xzf "$(fetch "$NVCODEC_URL" "$NVCODEC_SHA256" "nv-codec-headers-$NVCODEC_VERSION.tar.gz")" -C "$WORK/src"
(cd "$WORK/src/nv-codec-headers-$NVCODEC_VERSION" && make PREFIX="$PREFIX" install >/dev/null)

tar -xzf "$(fetch "$AMF_URL" "$AMF_SHA256" "AMF-headers-$AMF_VERSION.tar.gz")" -C "$WORK/src"
cp -R "$WORK/src/amf-headers-$AMF_VERSION/AMF" "$PREFIX/include/AMF"

fetch "$VPX_URL" "$VPX_SHA256" "libvpx-$VPX_VERSION.tar.gz" >/dev/null
fetch "$DAV1D_URL" "$DAV1D_SHA256" "dav1d-$DAV1D_VERSION.tar.xz" >/dev/null
fetch "$SVTAV1_URL" "$SVTAV1_SHA256" "SVT-AV1-v$SVTAV1_VERSION.tar.bz2" >/dev/null
fetch "$OPUS_URL" "$OPUS_SHA256" "opus-$OPUS_VERSION.tar.gz" >/dev/null
codec_libs_unpack "$WORK/downloads" "$WORK/src"
CODECSRC="$NEUTRAL/src"
# libvpx finds mingw's pthread.h and would import libwinpthread-1.dll; switched off, it uses its own Win32 threads.
(cd "$CODECSRC/libvpx-$VPX_VERSION" && CROSS="$HOST-" ./configure --prefix="$PREFIX" --target=x86_64-win64-gcc \
  --as=nasm --enable-static --disable-shared --disable-vp8 --enable-vp9-highbitdepth --disable-libyuv \
  --disable-webm-io --disable-examples --disable-tools --disable-docs --disable-unit-tests >/dev/null &&
  sed -i 's/^#define HAVE_PTHREAD_\(H\|SETNAME_NP\) 1$/#define HAVE_PTHREAD_\1 0/' vpx_config.h &&
  sed -i 's/^HAVE_PTHREAD_\(H\|SETNAME_NP\)=yes$/HAVE_PTHREAD_\1=no/' libs-x86_64-win64-gcc.mk &&
  grep -q '^#define HAVE_PTHREAD_H 0$' vpx_config.h && make -j"$JOBS" >/dev/null && make install >/dev/null)
cat > "$WORK/cross.meson" <<CROSS
[binaries]
c = '$HOST-gcc'
ar = '$HOST-ar'
strip = '$HOST-strip'
windres = '$HOST-windres'
pkg-config = 'pkg-config'

[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
CROSS
meson setup "$CODECSRC/dav1d-build" "$CODECSRC/dav1d-$DAV1D_VERSION" --cross-file="$WORK/cross.meson" \
  --prefix="$PREFIX" --libdir=lib --buildtype=release --default-library=static -Denable_tools=false \
  -Denable_tests=false >/dev/null
meson install -C "$CODECSRC/dav1d-build" >/dev/null
cat > "$WORK/cross.cmake" <<CROSS
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER $HOST-gcc)
set(CMAKE_CXX_COMPILER $HOST-g++)
set(CMAKE_RC_COMPILER $HOST-windres)
set(CMAKE_ASM_NASM_COMPILER nasm)
CROSS
# EXCLUDE_HASH: the archive is no git checkout, and without it SVT-AV1 would stamp whatever repository encloses it.
cmake -S "$CODECSRC/SVT-AV1-v$SVTAV1_VERSION" -B "$CODECSRC/svt-av1-build" -G Ninja \
  -DCMAKE_TOOLCHAIN_FILE="$WORK/cross.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$PREFIX" \
  -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF -DBUILD_APPS=OFF -DBUILD_TESTING=OFF -DSVT_AV1_LTO=OFF \
  -DEXCLUDE_HASH=ON >/dev/null
cmake --build "$CODECSRC/svt-av1-build" >/dev/null
cmake --install "$CODECSRC/svt-av1-build" >/dev/null
(cd "$CODECSRC/opus-$OPUS_VERSION" && ./configure --host="$HOST" --prefix="$PREFIX" --enable-static --disable-shared \
  --disable-doc --disable-extra-programs >/dev/null && make -j"$JOBS" >/dev/null && make install >/dev/null)
if ls "$PREFIX"/lib/*.dll.a >/dev/null 2>&1; then
  echo "build-ffmpeg-shared-win: a codec library installed an import library in $PREFIX/lib; they link statically" >&2
  exit 1
fi

tar -xJf "$(fetch "$FFMPEG_URL" "$FFMPEG_SHA256" "ffmpeg-$FFMPEG_VERSION.tar.xz")" -C "$WORK/src"
FFSRC="$WORK/src/ffmpeg-$FFMPEG_VERSION"
# shellcheck disable=SC2086
(cd "$FFSRC" && PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig" PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig" ./configure \
  --prefix="$NEUTRAL/install" --pkg-config=pkg-config --extra-cflags="-I$PREFIX/include" \
  --extra-ldflags="-L$PREFIX/lib" $CONFIGURE >/dev/null || { tail -30 ffbuild/config.log >&2; exit 1; })
license=$(sed -n 's/^#define FFMPEG_LICENSE "\(.*\)"/\1/p' "$FFSRC/config.h")
if [ "$license" != "LGPL version 2.1 or later" ]; then
  echo "build-ffmpeg-shared-win: configure chose the licence '$license'" >&2
  exit 1
fi
codec_libs_check_config "$FFSRC"
(cd "$FFSRC" && make -j"$JOBS" >/dev/null && make install >/dev/null)

for dll in "$WORK"/install/bin/*.dll; do
  for dep in $("$HOST-objdump" -p "$dll" | sed -n 's/^\s*DLL Name: //p'); do
    name=$(echo "$dep" | tr 'A-Z' 'a-z')
    case "$name" in
      lib*) echo "build-ffmpeg-shared-win: $(basename "$dll") imports $dep, a runtime the DLLs must not need" >&2; exit 1 ;;
    esac
  done
  if grep -a -q -F -e "$HOME" -e "$WORK" "$dll"; then
    echo "build-ffmpeg-shared-win: $(basename "$dll") holds a path of this machine ($HOME or $WORK)" >&2
    exit 1
  fi
  echo "  $(basename "$dll") imports: $("$HOST-objdump" -p "$dll" | sed -n 's/^\s*DLL Name: //p' | tr '\n' ' ')"
done

rm -rf "$OUT"
mkdir -p "$OUT/bin" "$OUT/lib" "$OUT/include"
cp "$WORK"/install/bin/*.dll "$OUT/bin/"
cp -R "$WORK"/install/include/* "$OUT/include/"
for def in "$WORK"/install/lib/*.def "$FFSRC"/lib*/*.def; do
  [ -f "$def" ] || continue
  base=$(basename "$def" .def)
  name=${base%-*}
  [ -f "$OUT/lib/$name.lib" ] && continue
  cp "$def" "$OUT/lib/$base.def"
  "$LIBEXE" /nologo /machine:x64 /def:"$(wslpath -w "$OUT/lib/$base.def")" /out:"$(wslpath -w "$OUT/lib/$name.lib")" >/dev/null
done
for name in avcodec avformat avutil; do
  [ -f "$OUT/lib/$name.lib" ] || { echo "build-ffmpeg-shared-win: no $name.lib was made" >&2; exit 1; }
done
rm -f "$OUT"/lib/*.exp
cp "$FFSRC/COPYING.LGPLv2.1" "$OUT/COPYING.LGPLv2.1"
{
  cat <<NOTICE
FFmpeg $FFMPEG_VERSION for Windows x64 as shared libraries, built for the video-editor engine from the official source:
  $FFMPEG_URL
  SHA-256 $FFMPEG_SHA256
configure $CONFIGURE
The libraries are licensed LGPL-2.1-or-later (COPYING.LGPLv2.1). Built in, each under its own permissive licence:
  nv-codec-headers $NVCODEC_VERSION (MIT)   $NVCODEC_URL  SHA-256 $NVCODEC_SHA256
  AMF headers $AMF_VERSION (MIT)            $AMF_URL  SHA-256 $AMF_SHA256
  zlib $ZLIB_VERSION (zlib licence)          $ZLIB_URL  SHA-256 $ZLIB_SHA256
  GCC's runtime library (GCC Runtime Library Exception), linked in statically
Built with Ubuntu 24.04's pinned mingw-w64 GCC $GCC_MINGW_VERSION (win32 threads), binutils $BINUTILS_MINGW_VERSION,
nasm $NASM_VERSION, and mingw-w64 $MINGW_DEV_VERSION's Windows headers and import libraries.
FFmpeg is a trademark of Fabrice Bellard. https://ffmpeg.org

NOTICE
  codec_libs_notice "$WORK/src"
} > "$OUT/NOTICE.txt"
printf '%s' "$STAMP" > "$OUT/stamp.txt"
echo "build-ffmpeg-shared-win: $OUT holds FFmpeg $FFMPEG_VERSION ($(du -sh "$OUT" | cut -f1))"
