# Standalone desktop build

Verifies TypeScript compilation, boundary enforcement, UI unit suites, native N-API addon packaging (`editor_bridge.node`), and Vite/Electron bundling.

## Sub-features

- `boundary-and-types`: enforces Rustfmt, `tsc --noEmit`, `check-boundaries.mjs`, and node/UI test suites.
- `standalone-dist`: compiles `editor-addon` (`editor_bridge.node`), Vite renderer bundle, and Electron main script into `desktop/apps/standalone/dist/`.

## How to get to it (user POV)

- Build and launch `@editor/standalone` desktop app via `npm --prefix desktop/apps/standalone run build`.

## Driving it with verify-editor.sh

Preconditions: Node 22.18+/24+, Rust 1.100+, and `vendor/` built (`ffmpeg`, `ocio`, `onnxruntime`, `models/beat-this-small`, plus `dxc` on Windows).

- Check doctor: `RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh doctor` -> verifies `desktop/apps/standalone/dist/editor_bridge.node` is present alongside `editor` CLI and FFmpeg.
- Full verification gate: `cargo xtask verify` (or `npm --prefix desktop run check` for TypeScript/Vitest/AST boundaries and `npm --prefix desktop run test:e2e` for the full hidden CDP suite).

## Gotchas

- `kokoro-js -> onnxruntime-node` postinstall tries to fetch CUDA binaries on Linux x64 and fails unless `desktop/.npmrc` (`onnxruntime-node-install-cuda=skip`) or `ONNXRUNTIME_NODE_INSTALL_CUDA=skip` is set.
