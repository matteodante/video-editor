#!/bin/sh
# Builds OpenColorIO and every library it needs as static libraries for the editor-color crate (macOS). Each source
# archive is pinned by version and SHA-256 and built from its official release; no system, Homebrew or pkg-config copy
# of any library is ever used.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
parent=$(cd "$repo/.." && pwd)
if [ ! -e "$repo/.git" ] && [ -f "$parent/Cargo.toml" ] && [ -d "$parent/xtask" ]; then
  root="$parent"
else
  root="$repo"
fi

. "$here/ocio-libs.sh"
MIN_MACOS=13.0

if [ "$(uname -s)" != "Darwin" ]; then
  echo "build-ocio-static: macOS only (Windows: build-ocio-static-win.sh)" >&2
  exit 1
fi
arch=$(uname -m)
OUT="$root/vendor/ocio/macos-$arch"
WORK="$root/vendor/ocio/build"
# Every path the compilers see goes through NEUTRAL and DEPS, fixed folders of their own, so no path of the build
# machine (checkout, home folder) can reach the archives that end up inside the shipped binaries.
NEUTRAL=/tmp/video-editor-ocio-macos
DEPS=/tmp/video-editor-ocio-macos-deps
STAMP="$OCIO_LIBS_STAMP macos-$MIN_MACOS neutral-prefix-v1"

if [ -f "$OUT/lib/libOpenColorIO.a" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "build-ocio-static: $OUT is already OpenColorIO $OCIO_VERSION built this way"
  exit 0
fi
for tool in cmake ninja; do
  if ! command -v "$tool" >/dev/null; then
    echo "build-ocio-static: $tool is missing (brew install cmake ninja)" >&2
    exit 1
  fi
done

mkdir -p "$WORK"
ocio_libs_fetch "$WORK"

rm -rf "$DEPS" "$OUT"
mkdir -p "$DEPS/src" "$OUT"
ln -sfn "$OUT" "$NEUTRAL"
ocio_libs_unpack "$WORK" "$DEPS/src"
MACOSX_DEPLOYMENT_TARGET=$MIN_MACOS
export MACOSX_DEPLOYMENT_TARGET
# The find modules of OpenColorIO and its libraries fall back to pkg-config and to the usual prefixes, which could pick
# a Homebrew copy: pkg-config is disabled and the Homebrew prefixes ignored, so they see only DEPS.
COMMON="-G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=$MIN_MACOS -DCMAKE_OSX_ARCHITECTURES=$arch \
-DCMAKE_POSITION_INDEPENDENT_CODE=ON -DCMAKE_INSTALL_PREFIX=$DEPS -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH=$DEPS \
-DCMAKE_IGNORE_PREFIX_PATH=/opt/homebrew;/usr/local -DCMAKE_FIND_FRAMEWORK=NEVER -DCMAKE_DISABLE_FIND_PACKAGE_PkgConfig=ON \
-DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DBUILD_SHARED_LIBS=OFF -DCMAKE_CXX_STANDARD=17"

cmake_build() {
  name=$1
  shift
  # shellcheck disable=SC2086
  cmake -S "$DEPS/src/$name" -B "$DEPS/build/$name" $COMMON "$@"
  cmake --build "$DEPS/build/$name"
  cmake --install "$DEPS/build/$name"
}

cmake_build "zlib-$ZLIB_VERSION" -DZLIB_BUILD_EXAMPLES=OFF
# zlib's CMake project always builds the shared library too; only the archive may be linked.
rm -f "$DEPS"/lib/libz*.dylib
cmake_build "expat-$EXPAT_VERSION" -DEXPAT_BUILD_DOCS=OFF -DEXPAT_BUILD_EXAMPLES=OFF -DEXPAT_BUILD_TESTS=OFF \
  -DEXPAT_BUILD_TOOLS=OFF -DEXPAT_SHARED_LIBS=OFF -DEXPAT_BUILD_PKGCONFIG=OFF
cmake_build "yaml-cpp-$YAMLCPP_VERSION" -DYAML_BUILD_SHARED_LIBS=OFF -DYAML_CPP_BUILD_TESTS=OFF \
  -DYAML_CPP_BUILD_TOOLS=OFF -DYAML_CPP_BUILD_CONTRIB=OFF -DYAML_CPP_INSTALL=ON
cmake_build "Imath-$IMATH_VERSION" -DBUILD_TESTING=OFF -DPYTHON=OFF -DDOCS=OFF -DIMATH_HALF_USE_LOOKUP_TABLE=OFF \
  -DIMATH_INSTALL_PKG_CONFIG=OFF
cmake_build "minizip-ng-$MINIZIP_VERSION" -DMZ_COMPAT=OFF -DMZ_ZLIB=ON -DMZ_BZIP2=OFF -DMZ_LZMA=OFF -DMZ_ZSTD=OFF \
  -DMZ_LIBCOMP=OFF -DMZ_OPENSSL=OFF -DMZ_LIBBSD=OFF -DMZ_ICONV=OFF -DMZ_PKCRYPT=OFF -DMZ_WZAES=OFF -DMZ_SIGNING=OFF \
  -DMZ_BUILD_TESTS=OFF -DMZ_FETCH_LIBS=OFF -DMZ_FORCE_FETCH_LIBS=OFF -DZLIB_LIBRARY="$DEPS/lib/libz.a" \
  -DZLIB_INCLUDE_DIR="$DEPS/include"
# pystring ships a CMake file that builds only a shared library and installs no header: compile its one source here.
mkdir -p "$DEPS/build/pystring" "$DEPS/include/pystring"
(cd "$DEPS/build/pystring" && c++ -std=c++17 -O2 -fPIC -mmacosx-version-min=$MIN_MACOS -arch "$arch" \
  -c "$DEPS/src/pystring-$PYSTRING_VERSION/pystring.cpp" -o pystring.o && ar rcs "$DEPS/lib/libpystring.a" pystring.o)
cp "$DEPS/src/pystring-$PYSTRING_VERSION/pystring.h" "$DEPS/include/pystring/pystring.h"

if ls "$DEPS"/lib/*.dylib >/dev/null 2>&1; then
  echo "build-ocio-static: a library installed a dylib in $DEPS/lib; editor-color links them statically" >&2
  exit 1
fi

# OCIO_USE_SIMD=OFF: the SIMD path on arm64 needs sse2neon, fetched at configure time; the engine applies OpenColorIO
# only to bake LUT lattices on the CPU, so the plain path costs nothing that matters.
cmake_build "OpenColorIO-$OCIO_VERSION" -DOCIO_INSTALL_EXT_PACKAGES=NONE -DOCIO_BUILD_APPS=OFF -DOCIO_BUILD_TESTS=OFF \
  -DOCIO_BUILD_GPU_TESTS=OFF -DOCIO_BUILD_PYTHON=OFF -DOCIO_BUILD_DOCS=OFF -DOCIO_BUILD_OPENFX=OFF \
  -DOCIO_BUILD_JAVA=OFF -DOCIO_BUILD_NUKE=OFF -DOCIO_USE_SIMD=OFF -DOCIO_USE_OIIO_FOR_APPS=OFF -DOCIO_WARNING_AS_ERROR=OFF \
  -Dexpat_ROOT="$DEPS" -Dexpat_STATIC_LIBRARY=ON -Dyaml-cpp_ROOT="$DEPS" -Dpystring_ROOT="$DEPS" -DImath_ROOT="$DEPS" \
  -DZLIB_ROOT="$DEPS" -DZLIB_LIBRARY="$DEPS/lib/libz.a" -DZLIB_INCLUDE_DIR="$DEPS/include" \
  -Dminizip-ng_ROOT="$DEPS" -Dminizip-ng_STATIC_LIBRARY=ON

mkdir -p "$OUT/lib" "$OUT/include" "$OUT/LICENSES"
cp -R "$DEPS/include/OpenColorIO" "$OUT/include/"
for lib in OpenColorIO expat yaml-cpp pystring minizip-ng z; do
  cp "$DEPS/lib/lib$lib.a" "$OUT/lib/"
done
cp "$DEPS"/lib/libImath*.a "$OUT/lib/"
for a in "$OUT"/lib/*.a; do
  if LC_ALL=C grep -a -q -F -e "$root" -e "$HOME" "$a"; then
    echo "build-ocio-static: $a holds a path of this machine ($root or $HOME)" >&2
    exit 1
  fi
done
ocio_libs_licenses "$DEPS/src" "$OUT/LICENSES"
ocio_libs_notice > "$OUT/NOTICE.txt"
printf '%s' "$STAMP" > "$OUT/stamp.txt"
rm -rf "$DEPS"
echo "build-ocio-static: $OUT holds OpenColorIO $OCIO_VERSION ($(du -sh "$OUT" | cut -f1))"
