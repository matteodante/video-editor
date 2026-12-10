#!/bin/sh
# Builds OpenColorIO and every library it needs as static MSVC libraries for the editor-color crate (Windows x64).
# Run it from Git Bash inside an MSVC x64 developer environment (vcvars64: `cl`, `lib`, `cmake` and `ninja` on PATH),
# because the Rust target is x86_64-pc-windows-msvc and C++ archives do not mix across toolchains (the FFmpeg script
# cross-compiles C with MinGW; that cannot work here). Each source archive is pinned by version and SHA-256 in
# ocio-libs.sh and built from its official release; no system or vcpkg copy of any library is used.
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

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) ;;
  *)
    echo "build-ocio-static-win: Windows only, from Git Bash in an MSVC x64 developer environment (macOS: build-ocio-static.sh)" >&2
    exit 1
    ;;
esac
OUT="$root/vendor/ocio/windows-x64"
WORK="$root/vendor/ocio/build"
# The compilers see sources only under DEPS, a short fixed folder of its own, so no path of the build machine
# (checkout, user folder) can reach the archives that end up inside the shipped binaries.
DEPS=/c/ve-ocio-deps
DEPS_W=C:/ve-ocio-deps
STAMP="$OCIO_LIBS_STAMP windows-x64-md neutral-prefix-v1"

if [ -f "$OUT/lib/OpenColorIO.lib" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "build-ocio-static-win: $OUT is already OpenColorIO $OCIO_VERSION built this way"
  exit 0
fi
for tool in cl lib cmake ninja; do
  if ! command -v "$tool" >/dev/null; then
    echo "build-ocio-static-win: $tool is missing (run inside an MSVC x64 developer environment with CMake and Ninja)" >&2
    exit 1
  fi
done

mkdir -p "$WORK"
ocio_libs_fetch "$WORK"

rm -rf "$DEPS" "$OUT"
mkdir -p "$DEPS/src" "$OUT"
ocio_libs_unpack "$WORK" "$DEPS/src"
NINJA_BIN=$(cygpath -m "$(command -v ninja)")
CL_BIN=$(cygpath -m "$(command -v cl)")
RC_BIN=$(cygpath -m "$(command -v rc)")
MT_BIN=$(cygpath -m "$(command -v mt)")
# /MD everywhere (CMP0091 + MultiThreadedDLL): Rust's MSVC target links the dynamic CRT.
COMMON="-G Ninja -DCMAKE_BUILD_TYPE=Release \
-DCMAKE_POLICY_DEFAULT_CMP0091=NEW -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL \
-DCMAKE_INSTALL_PREFIX=$DEPS_W -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH=$DEPS_W \
-DCMAKE_FIND_USE_SYSTEM_ENVIRONMENT_PATH=OFF -DCMAKE_DISABLE_FIND_PACKAGE_PkgConfig=ON \
-DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DBUILD_SHARED_LIBS=OFF -DCMAKE_CXX_STANDARD=17"

cmake_build() {
  name=$1
  shift
  # shellcheck disable=SC2086
  cmake -S "$DEPS_W/src/$name" -B "$DEPS_W/build/$name" $COMMON \
    -DCMAKE_MAKE_PROGRAM="$NINJA_BIN" -DCMAKE_C_COMPILER="$CL_BIN" -DCMAKE_CXX_COMPILER="$CL_BIN" \
    -DCMAKE_RC_COMPILER="$RC_BIN" -DCMAKE_MT="$MT_BIN" "$@"
  cmake --build "$DEPS_W/build/$name"
  cmake --install "$DEPS_W/build/$name"
}

cmake_build "zlib-$ZLIB_VERSION" -DZLIB_BUILD_EXAMPLES=OFF
# zlib's CMake project always builds the DLL and its import library too; only zlibstatic.lib may be linked.
rm -f "$DEPS"/bin/zlib*.dll "$DEPS"/lib/zlib.lib
ZLIB_STATIC="$DEPS_W/lib/zlibstatic.lib"
cmake_build "expat-$EXPAT_VERSION" -DEXPAT_BUILD_DOCS=OFF -DEXPAT_BUILD_EXAMPLES=OFF -DEXPAT_BUILD_TESTS=OFF \
  -DEXPAT_BUILD_TOOLS=OFF -DEXPAT_SHARED_LIBS=OFF -DEXPAT_BUILD_PKGCONFIG=OFF -DEXPAT_MSVC_STATIC_CRT=OFF
cmake_build "yaml-cpp-$YAMLCPP_VERSION" -DYAML_BUILD_SHARED_LIBS=OFF -DYAML_CPP_BUILD_TESTS=OFF \
  -DYAML_CPP_BUILD_TOOLS=OFF -DYAML_CPP_BUILD_CONTRIB=OFF -DYAML_CPP_INSTALL=ON -DYAML_MSVC_SHARED_RT=ON
cmake_build "Imath-$IMATH_VERSION" -DBUILD_TESTING=OFF -DPYTHON=OFF -DDOCS=OFF -DIMATH_HALF_USE_LOOKUP_TABLE=OFF \
  -DIMATH_INSTALL_PKG_CONFIG=OFF
cmake_build "minizip-ng-$MINIZIP_VERSION" -DMZ_COMPAT=OFF -DMZ_ZLIB=ON -DMZ_BZIP2=OFF -DMZ_LZMA=OFF -DMZ_ZSTD=OFF \
  -DMZ_LIBCOMP=OFF -DMZ_OPENSSL=OFF -DMZ_LIBBSD=OFF -DMZ_ICONV=OFF -DMZ_PKCRYPT=OFF -DMZ_WZAES=OFF -DMZ_SIGNING=OFF \
  -DMZ_BUILD_TESTS=OFF -DMZ_FETCH_LIBS=OFF -DMZ_FORCE_FETCH_LIBS=OFF -DZLIB_LIBRARY="$ZLIB_STATIC" \
  -DZLIB_INCLUDE_DIR="$DEPS_W/include"
# pystring ships a CMake file that builds only a shared library and installs no header: compile its one source here.
mkdir -p "$DEPS/build/pystring" "$DEPS/include/pystring"
(cd "$DEPS/build/pystring" && cl -nologo -O2 -MD -EHsc -std:c++17 -c "$DEPS_W/src/pystring-$PYSTRING_VERSION/pystring.cpp" \
  -Fopystring.obj && lib -nologo -OUT:"$DEPS_W/lib/pystring.lib" pystring.obj)
cp "$DEPS/src/pystring-$PYSTRING_VERSION/pystring.h" "$DEPS/include/pystring/pystring.h"

# OCIO_USE_SIMD=OFF matches the macOS build, so both platforms bake the same LUT lattices from the same code path.
cmake_build "OpenColorIO-$OCIO_VERSION" -DOCIO_INSTALL_EXT_PACKAGES=NONE -DOCIO_BUILD_APPS=OFF -DOCIO_BUILD_TESTS=OFF \
  -DOCIO_BUILD_GPU_TESTS=OFF -DOCIO_BUILD_PYTHON=OFF -DOCIO_BUILD_DOCS=OFF -DOCIO_BUILD_OPENFX=OFF \
  -DOCIO_BUILD_JAVA=OFF -DOCIO_BUILD_NUKE=OFF -DOCIO_USE_SIMD=OFF -DOCIO_USE_OIIO_FOR_APPS=OFF -DOCIO_WARNING_AS_ERROR=OFF \
  -Dexpat_ROOT="$DEPS_W" -Dexpat_STATIC_LIBRARY=ON -Dyaml-cpp_ROOT="$DEPS_W" -Dpystring_ROOT="$DEPS_W" \
  -DImath_ROOT="$DEPS_W" -DZLIB_ROOT="$DEPS_W" -DZLIB_LIBRARY="$ZLIB_STATIC" -DZLIB_INCLUDE_DIR="$DEPS_W/include" \
  -Dminizip-ng_ROOT="$DEPS_W" -Dminizip-ng_STATIC_LIBRARY=ON

if ls "$DEPS"/bin/*.dll >/dev/null 2>&1; then
  echo "build-ocio-static-win: a library installed a DLL in $DEPS/bin; editor-color links them statically" >&2
  exit 1
fi
mkdir -p "$OUT/lib" "$OUT/include" "$OUT/LICENSES"
cp -R "$DEPS/include/OpenColorIO" "$OUT/include/"
# The libraries name their MSVC archives differently from release to release (libexpatMD, zlibstatic, Imath-3_2,
# lib-prefixed static builds): each is copied under one fixed name, and a missing or ambiguous match stops the build.
take() {
  pattern=$1
  name=$2
  found=$(cd "$DEPS/lib" && ls $pattern 2>/dev/null || true)
  count=$(printf '%s\n' "$found" | grep -c . || true)
  if [ "$count" != 1 ]; then
    echo "build-ocio-static-win: expected one archive matching $pattern in $DEPS/lib, found: $found" >&2
    exit 1
  fi
  cp "$DEPS/lib/$found" "$OUT/lib/$name.lib"
}
take '*OpenColorIO*.lib' OpenColorIO
take '*expat*.lib' expat
take '*yaml-cpp*.lib' yaml-cpp
take 'pystring.lib' pystring
take '*minizip*.lib' minizip-ng
take 'zlibstatic.lib' z
take 'Imath*.lib' Imath
root_w=$(cygpath -m "$root")
home_w=$(cygpath -m "$USERPROFILE")
for a in "$OUT"/lib/*.lib; do
  if LC_ALL=C grep -a -q -i -F -e "$root_w" -e "$home_w" -e "$(cygpath -w "$root")" -e "$USERPROFILE" "$a"; then
    echo "build-ocio-static-win: $a holds a path of this machine ($root_w or $home_w)" >&2
    exit 1
  fi
done
ocio_libs_licenses "$DEPS/src" "$OUT/LICENSES"
ocio_libs_notice > "$OUT/NOTICE.txt"
printf '%s' "$STAMP" > "$OUT/stamp.txt"
rm -rf "$DEPS"
echo "build-ocio-static-win: $OUT holds OpenColorIO $OCIO_VERSION ($(du -sh "$OUT" | cut -f1))"
