# Third-Party Notices (`video-editor`)

`video-editor` is dual-licensed under the GNU Affero General Public License v3.0 or later (`AGPL-3.0-or-later`, `LICENSE`) or a paid Commercial License. It isolates the generic editor engine, desktop shell, standalone app, MCP server, and migrated UI away from external host extensions and third-party GPL components. File provenance is recorded in `ORIGINS.md`.

## Upstream & Derived MIT Software

| Component | Where | License | Notice |
|---|---|---|---|
| FreeCut (`walterlow/freecut`) | `desktop/packages/editor-ui/src/` | MIT | `desktop/packages/editor-ui/src/studio/licenses/FREECUT-LICENSE.txt` (`Copyright (c) 2025 FreeCut`) |
| Electron | Desktop runtime (`45.3.4`) | MIT | `LICENSE.electron.txt` / `LICENSES.chromium.html` in Electron dist |
| wgpu / naga / glow | Rust GPU stack | MIT OR Apache-2.0 | Standard Cargo dependency notices |
| cpal / rustfft | Rust audio & FFT | Apache-2.0 / MIT | Standard Cargo dependency notices |
| assert_no_alloc (`1.1.2`) | Allocation checks around the audio device callback (debug and test builds) | BSD-1-Clause | `LICENSE` in the crate (`Copyright (c) 2020 Florian Jung`) |
| dotlottie-rs / vello / parley | Vector & text rendering | MIT OR Apache-2.0 | Build-time `cbindgen` (`MPL-2.0`, not linked) |
| DirectX Shader Compiler (`dxcompiler.dll`, Windows only) | `v1.9.2609`, fetched by `scripts/fetch-dxc.sh` | Apache-2.0 WITH LLVM-exception / NCSA (LLVM Release License) and MIT | `LICENSE-LLVM.txt` and `LICENCE-MIT.txt` shipped beside `dxcompiler.dll` (`dxil.dll` is not bundled) |
| onnxruntime-web / onnxruntime-node / `@huggingface/transformers` | Local ONNX AI runtimes | MIT / Apache-2.0 | Packaged headers; native `sharp` (`@img/sharp-libvips-*`, LGPL-3.0) excluded from app bundles |

## Weak Copyleft / Shared Native Dependencies

| Component | Version / Scope | License | Notes |
|---|---|---|---|
| FFmpeg (`libavformat`, `libavcodec`, `libavutil`, `libswresample`) | `9.0.2`, built by `scripts/build-ffmpeg-shared.sh` | LGPL-2.1-or-later (no `--enable-gpl`, no `--enable-nonfree`) | Dynamically linked shared libraries; redistribute with `COPYING.LGPLv2.1` and `NOTICE.txt` so users can relink/replace them |
| `option-ext` (via `dirs-sys`) | `0.2.0` (Cargo transitive) | MPL-2.0 | File-level weak copyleft unmodified crates.io dependency |
| `mediabunny` + `@mediabunny/*` encoders | `1.66.1` (JS/UI) | MPL-2.0 | File-level weak copyleft dependency used for browser AI worker demux/helpers |
| Bundled web fonts (`@fontsource/*`) | WOFF2 UI & title families | SIL OFL-1.1 / Apache-2.0 / Ubuntu Font Licence 1.0 | Per-family attribution in `desktop/packages/editor-ui/src/studio/licenses/font-licenses.ts` |
| Anime4K CNN x2 M weights | `src/infrastructure/upscale/models/` | MIT (`bloc97/Anime4K`, `sb2702/websr`) | `NOTICE.md` alongside `.onnx` files |

## Models Downloaded on User Demand (Not Bundled)

The editor makes no network request the user did not initiate. Optional AI models (Whisper / Parakeet ASR, RIFE interpolation, CLIP / MiniLM semantic search) are downloaded on demand from Hugging Face only when triggered by the user and stored locally under `<userData>/models/` or browser Cache Storage.

## Showcase Media (`docs/media/`)

Demonstration videos, comparisons, and screenshots under `docs/media/` are `Copyright (C) 2026 Matteo Dante` and are provided solely to illustrate the documentation in this repository. They are not licensed under `AGPL-3.0-or-later` or MIT for third-party redistribution or marketing without permission.
