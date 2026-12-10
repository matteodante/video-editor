# OpenColorIO and the libraries it needs, which both OpenColorIO builders (build-ocio-static.sh,
# build-ocio-static-win.sh) build as static libraries for the editor-color crate. Each is pinned to one release and
# checked by SHA-256 before anything is built. Sourced, not run.

OCIO_VERSION=2.5.2
OCIO_URL="https://github.com/AcademySoftwareFoundation/OpenColorIO/archive/refs/tags/v$OCIO_VERSION.tar.gz"
OCIO_SHA256=722601e01b78b7a12da4829cb450674935f404b0e508f3f20046fa77570e3272
# expat parses the CLF/CTF LUT files of a config: the newest release, for its security fixes (OpenColorIO needs 2.6.0).
EXPAT_VERSION=2.11.0
EXPAT_URL="https://github.com/libexpat/libexpat/releases/download/R_2_11_0/expat-$EXPAT_VERSION.tar.xz"
EXPAT_SHA256=61e7614b602201c28a189dafee78f5bceaee192bbde46a930752ff09cf5542fa
YAMLCPP_VERSION=0.8.0
YAMLCPP_URL="https://github.com/jbeder/yaml-cpp/archive/refs/tags/$YAMLCPP_VERSION.tar.gz"
YAMLCPP_SHA256=fbe74bbdcee21d656715688706da3c8becfd946d92cd44705cc6098bb23b3a16
PYSTRING_VERSION=1.1.4
PYSTRING_URL="https://github.com/imageworks/pystring/archive/refs/tags/v$PYSTRING_VERSION.tar.gz"
PYSTRING_SHA256=49da0fe2a049340d3c45cce530df63a2278af936003642330287b68cefd788fb
IMATH_VERSION=3.2.1
IMATH_URL="https://github.com/AcademySoftwareFoundation/Imath/releases/download/v$IMATH_VERSION/Imath-$IMATH_VERSION.tar.gz"
IMATH_SHA256=8e016fd33f240acacd457fcf9a2a0473e68aed57897fa4e27bc02a278aab23f8
ZLIB_VERSION=1.3.1
ZLIB_URL="https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.xz"
ZLIB_SHA256=38ef96b8dfe510d42707d9c781877914792541133e1870841463bfa73f883e32
MINIZIP_VERSION=4.0.10
MINIZIP_URL="https://github.com/zlib-ng/minizip-ng/archive/refs/tags/$MINIZIP_VERSION.tar.gz"
MINIZIP_SHA256=c362e35ee973fa7be58cc5e38a4a6c23cc8f7e652555daf4f115a9eb2d3a6be7
OCIO_LIBS_STAMP="opencolorio-$OCIO_VERSION:$OCIO_SHA256 expat-$EXPAT_VERSION:$EXPAT_SHA256 \
yaml-cpp-$YAMLCPP_VERSION:$YAMLCPP_SHA256 pystring-$PYSTRING_VERSION:$PYSTRING_SHA256 \
imath-$IMATH_VERSION:$IMATH_SHA256 zlib-$ZLIB_VERSION:$ZLIB_SHA256 minizip-ng-$MINIZIP_VERSION:$MINIZIP_SHA256 \
simd-off-v1 licences-v2"

# ocio_libs_fetch DOWNLOADS: downloads each archive into DOWNLOADS once and refuses one whose SHA-256 differs.
ocio_libs_fetch() {
  _ocio_fetch "$1" "$OCIO_URL" "$OCIO_SHA256" "OpenColorIO-$OCIO_VERSION.tar.gz"
  _ocio_fetch "$1" "$EXPAT_URL" "$EXPAT_SHA256" "expat-$EXPAT_VERSION.tar.xz"
  _ocio_fetch "$1" "$YAMLCPP_URL" "$YAMLCPP_SHA256" "yaml-cpp-$YAMLCPP_VERSION.tar.gz"
  _ocio_fetch "$1" "$PYSTRING_URL" "$PYSTRING_SHA256" "pystring-$PYSTRING_VERSION.tar.gz"
  _ocio_fetch "$1" "$IMATH_URL" "$IMATH_SHA256" "Imath-$IMATH_VERSION.tar.gz"
  _ocio_fetch "$1" "$ZLIB_URL" "$ZLIB_SHA256" "zlib-$ZLIB_VERSION.tar.xz"
  _ocio_fetch "$1" "$MINIZIP_URL" "$MINIZIP_SHA256" "minizip-ng-$MINIZIP_VERSION.tar.gz"
}

_ocio_fetch() {
  if [ ! -f "$1/$4" ]; then
    curl --fail --location --silent --show-error --output "$1/$4.part" "$2"
    mv "$1/$4.part" "$1/$4"
  fi
  if command -v shasum >/dev/null; then
    actual=$(shasum -a 256 "$1/$4" | cut -d' ' -f1)
  else
    actual=$(sha256sum "$1/$4" | cut -d' ' -f1)
  fi
  if [ "$actual" != "$3" ]; then
    echo "ocio-libs: $1/$4 has checksum $actual, not $3; refusing to build it" >&2
    rm -f "$1/$4"
    exit 1
  fi
}

# ocio_libs_unpack DOWNLOADS SRC: unpacks the seven archives (already checked) from DOWNLOADS into SRC.
ocio_libs_unpack() {
  tar -xzf "$1/OpenColorIO-$OCIO_VERSION.tar.gz" -C "$2"
  tar -xJf "$1/expat-$EXPAT_VERSION.tar.xz" -C "$2"
  tar -xzf "$1/yaml-cpp-$YAMLCPP_VERSION.tar.gz" -C "$2"
  tar -xzf "$1/pystring-$PYSTRING_VERSION.tar.gz" -C "$2"
  tar -xzf "$1/Imath-$IMATH_VERSION.tar.gz" -C "$2"
  tar -xJf "$1/zlib-$ZLIB_VERSION.tar.xz" -C "$2"
  tar -xzf "$1/minizip-ng-$MINIZIP_VERSION.tar.gz" -C "$2"
}

# ocio_libs_licenses SRC DEST: copies each library's licence text, as its source archive ships it, into DEST.
ocio_libs_licenses() {
  cp "$1/OpenColorIO-$OCIO_VERSION/LICENSE" "$2/OpenColorIO.txt"
  cp "$1/OpenColorIO-$OCIO_VERSION/THIRD-PARTY.md" "$2/OpenColorIO-THIRD-PARTY.txt"
  # FileFormatCDL.cpp, compiled into the library, carries its own BSD-3-Clause notice, which THIRD-PARTY.md omits.
  sed -n '1,/^\*\//p' "$1/OpenColorIO-$OCIO_VERSION/src/OpenColorIO/fileformats/FileFormatCDL.cpp" \
    > "$2/OpenColorIO-FileFormatCDL.txt"
  cp "$1/expat-$EXPAT_VERSION/COPYING" "$2/expat.txt"
  cp "$1/yaml-cpp-$YAMLCPP_VERSION/LICENSE" "$2/yaml-cpp.txt"
  cp "$1/pystring-$PYSTRING_VERSION/LICENSE" "$2/pystring.txt"
  cp "$1/Imath-$IMATH_VERSION/LICENSE.md" "$2/Imath.txt"
  cp "$1/zlib-$ZLIB_VERSION/LICENSE" "$2/zlib.txt"
  cp "$1/minizip-ng-$MINIZIP_VERSION/LICENSE" "$2/minizip-ng.txt"
}

# ocio_libs_notice: the notice for NOTICE.txt beside the archives.
ocio_libs_notice() {
  cat <<EOF
Static libraries linked into the editor-color crate, each built from its official release (licence texts in
LICENSES/):
  OpenColorIO $OCIO_VERSION (BSD-3-Clause; bundles xxHash BSD-2-Clause and SampleICC, ICC Software License 0.2,
    see OpenColorIO-THIRD-PARTY.txt; FileFormatCDL.cpp keeps its own BSD-3-Clause notice,
    OpenColorIO-FileFormatCDL.txt)   $OCIO_URL
    SHA-256 $OCIO_SHA256
  expat $EXPAT_VERSION (MIT)   $EXPAT_URL
    SHA-256 $EXPAT_SHA256
  yaml-cpp $YAMLCPP_VERSION (MIT)   $YAMLCPP_URL
    SHA-256 $YAMLCPP_SHA256
  pystring $PYSTRING_VERSION (BSD-3-Clause)   $PYSTRING_URL
    SHA-256 $PYSTRING_SHA256
  Imath $IMATH_VERSION (BSD-3-Clause)   $IMATH_URL
    SHA-256 $IMATH_SHA256
  zlib $ZLIB_VERSION (Zlib)   $ZLIB_URL
    SHA-256 $ZLIB_SHA256
  minizip-ng $MINIZIP_VERSION (Zlib)   $MINIZIP_URL
    SHA-256 $MINIZIP_SHA256
OpenColorIO is built with OCIO_USE_SIMD=OFF and without its apps, Python bindings, tests or docs.
EOF
}
