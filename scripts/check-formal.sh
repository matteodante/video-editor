#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VE_ROOT="$(cd "$HERE/.." && pwd)"

FAILED=0
STATUS_ROWS=""

record() {
  STATUS_ROWS="${STATUS_ROWS}$1\t$2\n"
}

run_check() {
  local label="$1"
  shift
  echo "==> $label"
  if "$@"; then
    record "$label" "PASS"
  else
    record "$label" "FAIL"
    FAILED=1
  fi
}

if [[ -d "$VE_ROOT/desktop/node_modules" ]]; then
  run_check "knip (dead files & deps ratchet)" npm --prefix "$VE_ROOT/desktop" run check:knip
else
  record "knip (dead files & deps ratchet)" "SKIPPED (run npm ci in desktop/)"
fi

if cargo machete --version >/dev/null 2>&1; then
  run_check "cargo-machete" cargo machete "$VE_ROOT/crates"
else
  record "cargo-machete" "SKIPPED (not installed)"
fi

if command -v cargo-kani >/dev/null 2>&1 || cargo kani --version >/dev/null 2>&1; then
  run_check "cargo-kani (editor-core)" cargo kani --manifest-path "$VE_ROOT/Cargo.toml" -p editor-core
else
  record "cargo-kani (editor-core)" "SKIPPED (not installed)"
fi

# libFuzzer's sanitizer flags need a nightly compiler; `fuzz/` is its own workspace so they never reach the editor's.
if rustup run nightly cargo fuzz --help >/dev/null 2>&1; then
  run_check "cargo-fuzz check (fuzz/)" bash -c "cd '$VE_ROOT/fuzz' && rustup run nightly cargo fuzz check"
else
  record "cargo-fuzz check (fuzz/)" "SKIPPED (needs cargo-fuzz and a rustup nightly toolchain)"
fi

echo ""
echo "=== Formal & Dead-Code Summary ==="
printf "%b" "$STATUS_ROWS"

exit "$FAILED"
