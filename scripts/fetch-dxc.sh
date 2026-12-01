#!/bin/sh
# Microsoft's DirectX Shader Compiler for the engine on Windows:
# `dxcompiler.dll` of one pinned release, checked by SHA-256, into vendor/dxc/windows-x86_64/, where editor-gpu's
# device loads it from (never a DLL found on PATH, never FXC).
#
#   sh scripts/fetch-dxc.sh
#
# Runs on any machine with curl and unzip (the DLL is only used on Windows). Licences: dxcompiler.dll under the LLVM
# Release licence with MIT parts (LICENSE-LLVM.txt, LICENCE-MIT.txt, copied beside it); dxil.dll, under Microsoft's
# distributable-code terms, is not needed by wgpu since DXC 1.8.2502 and is not taken.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)

VERSION=v1.9.2609
URL="https://github.com/microsoft/DirectXShaderCompiler/releases/download/$VERSION/dxc_2026_09_29.zip"
SHA256=ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1
OUT="$root/vendor/dxc/windows-x86_64"
STAMP="$VERSION $SHA256"

if [ -f "$OUT/dxcompiler.dll" ] && [ "$(cat "$OUT/stamp.txt" 2>/dev/null)" = "$STAMP" ]; then
  echo "fetch-dxc: $OUT is already DXC $VERSION"
  exit 0
fi
WORK="$root/vendor/dxc/download"
mkdir -p "$WORK"
ZIP="$WORK/dxc-$VERSION.zip"
if [ ! -f "$ZIP" ]; then
  curl --fail --location --silent --show-error --output "$ZIP.part" "$URL"
  mv "$ZIP.part" "$ZIP"
fi
if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL=$(sha256sum "$ZIP" | cut -d' ' -f1)
else
  ACTUAL=$(shasum -a 256 "$ZIP" | cut -d' ' -f1)
fi
if [ "$ACTUAL" != "$SHA256" ]; then
  echo "fetch-dxc: $ZIP has checksum $ACTUAL, not $SHA256; refusing it" >&2
  rm -f "$ZIP"
  exit 1
fi
rm -rf "$OUT"
mkdir -p "$OUT"
# The archive names its folders with backslashes: `?` matches the separator either way, and unzip's exit status 1 is
# its warning about them (an error is 2 or more).
unzip -q -j "$ZIP" 'bin?x64?dxcompiler.dll' 'LICENSE-LLVM.txt' 'LICENCE-MIT.txt' -d "$OUT" 2>/dev/null || [ $? -eq 1 ]
for f in dxcompiler.dll LICENSE-LLVM.txt LICENCE-MIT.txt; do
  [ -f "$OUT/$f" ] || { echo "fetch-dxc: $f is not in $ZIP" >&2; exit 1; }
done
printf '%s' "$STAMP" > "$OUT/stamp.txt"
echo "fetch-dxc: $OUT holds DXC $VERSION"
