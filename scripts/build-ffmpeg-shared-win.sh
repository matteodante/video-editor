#!/bin/sh
# FFmpeg 9.0.2 as shared LGPL DLLs for the editor engine on Windows: the DLLs, headers and MSVC import libraries
# `editor-ffmpeg-sys` binds and links against, into vendor/ffmpeg/windows-x86_64/ (bin/ the DLLs, lib/ the .lib
# import libraries, include/ the headers).
#
#   sh scripts/build-ffmpeg-shared-win.sh        (inside WSL, from the repository root)
#
# Cross-compiled with mingw-w64 without GPL or non-free parts, with Windows hardware paths (D3D11VA, D3D12VA,
# DXVA2, Media Foundation) and NVIDIA/AMD MIT headers (nv-codec-headers: NVDEC, CUVID, NVENC; AMF). Threads use
# Windows w32threads and libgcc is linked statically so the DLLs only depend on Windows system DLLs.
# Never link a system FFmpeg: `editor-ffmpeg-sys` refuses any FFmpeg that is not this folder's.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)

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
# Ubuntu 24.04's mingw-w64 compiler and nasm, and mingw-w64 12's Windows headers and import libraries: 24.04's own
# (11.0.1) have no d3d12video.h, which FFmpeg's D3D12VA needs. 12.0.0, from a later Ubuntu, has it (the header in
# mingw-w64-common, linked from mingw-w64-x86-64-dev's include folder) and its IIDs in libdxguid.a.
# The win32 thread model's compiler: the posix one's runtime pulls libwinpthread-1.dll into avutil even with FFmpeg's
# own Windows threads (found on Windows, 26 Nov 2026).
TOOLCHAIN_PACKAGES="binutils-mingw-w64-x86-64 gcc-mingw-w64-base gcc-mingw-w64-x86-64-win32 \
gcc-mingw-w64-x86-64-win32-runtime nasm"
MINGW_DEV_VERSION=12.0.0-3
MINGW_POOL=http://archive.ubuntu.com/ubuntu/pool/universe/m/mingw-w64
MINGW_DEV_URL="$MINGW_POOL/mingw-w64-x86-64-dev_${MINGW_DEV_VERSION}_all.deb"
MINGW_DEV_SHA256=880be175362adef96bbe1fa9606308b55fe8bec89b7992040d9bad1041869152
MINGW_COMMON_URL="$MINGW_POOL/mingw-w64-common_${MINGW_DEV_VERSION}_all.deb"
MINGW_COMMON_SHA256=ceae1609618fce5e404d47ea3d1ab6af447705e05594ab1536ff835ecd876dc1

HOST=x86_64-w64-mingw32
CONFIGURE="--target-os=mingw32 --arch=x86_64 --enable-cross-compile --cross-prefix=$HOST- \
--enable-shared --disable-static --disable-autodetect --enable-w32threads \
--enable-d3d11va --enable-d3d12va --enable-dxva2 --enable-mediafoundation \
--enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-cuvid --enable-amf --enable-zlib \
--disable-avdevice --disable-avfilter --disable-programs --disable-doc --disable-debug --disable-network \
--extra-ldflags=-static-libgcc"
STAMP="$FFMPEG_VERSION $FFMPEG_SHA256 $NVCODEC_VERSION $AMF_VERSION $ZLIB_VERSION $MINGW_DEV_VERSION $CONFIGURE"

if [ "$(uname -s)" != "Linux" ]; then
  echo "build-ffmpeg-shared-win: this script cross-compiles on Linux (on Windows: inside WSL)" >&2
  exit 1
fi
OUT="$root/vendor/ffmpeg/windows-x86_64"
WORK="${WORK:-$HOME/.cache/editor-ffmpeg-win}"
if [ -f "$OUT/lib/avcodec.lib" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "build-ffmpeg-shared-win: $OUT is already FFmpeg $FFMPEG_VERSION built this way"
  exit 0
fi
# MSVC's lib.exe, through WSL's interop
LIBEXE=$(ls -d "/mnt/c/Program Files/Microsoft Visual Studio/2022/"*/VC/Tools/MSVC/*/bin/Hostx64/x64/lib.exe 2>/dev/null | sort | tail -1)
if [ -z "$LIBEXE" ]; then
  echo "build-ffmpeg-shared-win: no MSVC lib.exe under C:\\Program Files\\Microsoft Visual Studio\\2022" >&2
  exit 1
fi
mkdir -p "$WORK/downloads"
JOBS=$(nproc 2>/dev/null || echo 4)

# fetch <url> <sha256> <file name>: download once into the work folder, refuse a file whose checksum differs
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

# The compiler: always Ubuntu's packages unpacked under $WORK/toolchain (relocatable, no root), never an installed one,
# so the Windows headers are the pinned ones
TOOLROOT="$WORK/toolchain/root"
if [ "$(cat "$WORK/toolchain/stamp.txt" 2>/dev/null)" != "$TOOLCHAIN_PACKAGES $MINGW_DEV_VERSION" ]; then
  rm -rf "$WORK/toolchain"
  mkdir -p "$WORK/toolchain/debs" "$TOOLROOT" "$WORK/toolchain/bin"
  # shellcheck disable=SC2086
  (cd "$WORK/toolchain/debs" && apt-get download $TOOLCHAIN_PACKAGES)
  for deb in "$WORK"/toolchain/debs/*.deb; do dpkg -x "$deb" "$TOOLROOT"; done
  dpkg -x "$(fetch "$MINGW_COMMON_URL" "$MINGW_COMMON_SHA256" "mingw-w64-common_${MINGW_DEV_VERSION}_all.deb")" "$TOOLROOT"
  dpkg -x "$(fetch "$MINGW_DEV_URL" "$MINGW_DEV_SHA256" "mingw-w64-x86-64-dev_${MINGW_DEV_VERSION}_all.deb")" "$TOOLROOT"
  for tool in gcc cpp gcc-ar gcc-nm gcc-ranlib; do
    ln -sf "$TOOLROOT/usr/bin/$HOST-$tool-win32" "$WORK/toolchain/bin/$HOST-$tool"
  done
  printf '%s' "$TOOLCHAIN_PACKAGES $MINGW_DEV_VERSION" > "$WORK/toolchain/stamp.txt"
fi
PATH="$WORK/toolchain/bin:$TOOLROOT/usr/bin:$PATH"
export PATH
"$HOST-gcc" --version | head -1

PREFIX="$WORK/prefix"
rm -rf "$PREFIX" "$WORK/src" "$WORK/install"
mkdir -p "$PREFIX/include" "$PREFIX/lib/pkgconfig" "$WORK/src"

# zlib, static (linked into the DLLs that use it)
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

# nv-codec-headers: headers and ffnvcodec.pc
tar -xzf "$(fetch "$NVCODEC_URL" "$NVCODEC_SHA256" "nv-codec-headers-$NVCODEC_VERSION.tar.gz")" -C "$WORK/src"
(cd "$WORK/src/nv-codec-headers-$NVCODEC_VERSION" && make PREFIX="$PREFIX" install >/dev/null)

# AMF: headers only, where FFmpeg looks for them (<AMF/core/Factory.h>)
tar -xzf "$(fetch "$AMF_URL" "$AMF_SHA256" "AMF-headers-$AMF_VERSION.tar.gz")" -C "$WORK/src"
cp -R "$WORK/src/amf-headers-$AMF_VERSION/AMF" "$PREFIX/include/AMF"

# FFmpeg
tar -xJf "$(fetch "$FFMPEG_URL" "$FFMPEG_SHA256" "ffmpeg-$FFMPEG_VERSION.tar.xz")" -C "$WORK/src"
FFSRC="$WORK/src/ffmpeg-$FFMPEG_VERSION"
# shellcheck disable=SC2086
(cd "$FFSRC" && PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig" PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig" ./configure \
  --prefix="$WORK/install" --pkg-config=pkg-config --extra-cflags="-I$PREFIX/include" \
  --extra-ldflags="-L$PREFIX/lib" $CONFIGURE >/dev/null || { tail -30 ffbuild/config.log >&2; exit 1; })
(cd "$FFSRC" && make -j"$JOBS" >/dev/null && make install >/dev/null)

# The DLLs need no mingw runtime DLL (libgcc, libwinpthread, libstdc++, ...: every one is named lib*), only each
# other and Windows' own: every DLL they import, listed and checked
for dll in "$WORK"/install/bin/*.dll; do
  for dep in $("$HOST-objdump" -p "$dll" | sed -n 's/^\s*DLL Name: //p'); do
    name=$(echo "$dep" | tr 'A-Z' 'a-z')
    case "$name" in
      lib*) echo "build-ffmpeg-shared-win: $(basename "$dll") imports $dep, a runtime the DLLs must not need" >&2; exit 1 ;;
    esac
  done
  echo "  $(basename "$dll") imports: $("$HOST-objdump" -p "$dll" | sed -n 's/^\s*DLL Name: //p' | tr '\n' ' ')"
done

rm -rf "$OUT"
mkdir -p "$OUT/bin" "$OUT/lib" "$OUT/include"
cp "$WORK"/install/bin/*.dll "$OUT/bin/"
cp -R "$WORK"/install/include/* "$OUT/include/"
# MSVC import libraries from FFmpeg's .def files (avcodec-62.def -> avcodec.lib)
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
cat > "$OUT/NOTICE.txt" <<NOTICE
FFmpeg $FFMPEG_VERSION for Windows x64 as shared libraries, built for the editor engine from the official source:
  $FFMPEG_URL
  SHA-256 $FFMPEG_SHA256
configure $CONFIGURE
The libraries are licensed LGPL-2.1-or-later (COPYING.LGPLv2.1). Built in, each under its own permissive licence:
  nv-codec-headers $NVCODEC_VERSION (MIT)   $NVCODEC_URL  SHA-256 $NVCODEC_SHA256
  AMF headers $AMF_VERSION (MIT)            $AMF_URL  SHA-256 $AMF_SHA256
  zlib $ZLIB_VERSION (zlib licence)          $ZLIB_URL  SHA-256 $ZLIB_SHA256
  GCC's runtime library (GCC Runtime Library Exception), linked in statically
Built with Ubuntu 24.04's mingw-w64 GCC (win32 threads) and mingw-w64 $MINGW_DEV_VERSION's Windows headers and import
libraries.
FFmpeg is a trademark of Fabrice Bellard. https://ffmpeg.org
NOTICE
printf '%s' "$STAMP" > "$OUT/stamp.txt"
echo "build-ffmpeg-shared-win: $OUT holds FFmpeg $FFMPEG_VERSION ($(du -sh "$OUT" | cut -f1))"
