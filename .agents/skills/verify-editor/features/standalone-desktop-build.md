# Standalone desktop build

Verifies TypeScript compilation, boundary enforcement, UI unit suites, native N-API addon packaging (`editor_bridge.node`), and Vite/Electron bundling.

## Sub-features

- `boundary-and-types`: enforces Rustfmt, `tsc --noEmit`, `check-boundaries.mjs`, and node/UI test suites.
- `standalone-dist`: compiles `editor-addon` (`editor_bridge.node`), Vite renderer bundle, and Electron main script into `desktop/apps/standalone/dist/`.

## How to get to it (user POV)

- Build and launch `@editor/standalone` desktop app via `npm --prefix desktop/apps/standalone run build`.

## Driving it with verify-editor.sh

Preconditions: Node 24+, Rust 1.100+, and `vendor/ffmpeg` built on local machine.

- Check doctor: `RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh doctor` -> verifies `desktop/apps/standalone/dist/editor_bridge.node` is present alongside `editor` CLI and FFmpeg.
- Full verification gate: `cargo xtask verify && npm --prefix desktop/apps/standalone run build` -> exits 0 with clean formatting, tests, and dist bundles.

## Gotchas

- `kokoro-js -> onnxruntime-node` postinstall tries to fetch CUDA binaries on Linux x64 and fails unless `desktop/.npmrc` (`onnxruntime-node-install-cuda=skip`) or `ONNXRUNTIME_NODE_INSTALL_CUDA=skip` is set.
