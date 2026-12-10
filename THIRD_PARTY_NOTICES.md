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
| FFmpeg (`libavformat`, `libavcodec`, `libavutil`, `libswresample`) | `9.0.2`, built by `scripts/build-ffmpeg-shared.sh` (macOS) and `scripts/build-ffmpeg-shared-win.sh` (Windows) | LGPL-2.1-or-later (no `--enable-gpl`, no `--enable-nonfree`) | Dynamically linked shared libraries; redistribute with `COPYING.LGPLv2.1` and `NOTICE.txt` so users can relink/replace them. `libavcodec` carries the permissive codec libraries below, linked in statically |
| `option-ext` (via `dirs-sys`) | `0.2.0` (Cargo transitive) | MPL-2.0 | File-level weak copyleft unmodified crates.io dependency |
| `mediabunny` + `@mediabunny/*` encoders | `1.66.1` (JS/UI) | MPL-2.0 | File-level weak copyleft dependency used for browser AI worker demux/helpers |
| Bundled web fonts (`@fontsource/*`) | WOFF2 UI & title families | SIL OFL-1.1 / Apache-2.0 / Ubuntu Font Licence 1.0 | Per-family attribution in `desktop/packages/editor-ui/src/studio/licenses/font-licenses.ts` |
| Anime4K CNN x2 M weights | `src/infrastructure/upscale/models/` | MIT (`bloc97/Anime4K`, `sb2702/websr`) | `NOTICE.md` alongside `.onnx` files |

## Codec Libraries Linked into the Vendored `libavcodec`

Both FFmpeg builders fetch these exact releases over HTTPS from upstream, check the SHA-256 pinned in `scripts/ffmpeg-codec-libs.sh`, build them as static libraries and link them into the shared `libavcodec`. FFmpeg's `NOTICE.txt` names each one and carries its full licence and patent texts, so every package that ships `NOTICE.txt` ships them.

| Component | Version / Source | License | Notes |
|---|---|---|---|
| libvpx (WebM Project) | `1.17.0`, `https://github.com/webmproject/libvpx/archive/refs/tags/v1.17.0.tar.gz` | BSD-3-Clause, plus the WebM Project's additional IP rights grant (`PATENTS`) | VP9 only (`--disable-vp8`), high bit depth. The bundled `third_party/x86inc/x86inc.asm` (ISC) is assembled on x86-64 only |
| dav1d (VideoLAN) | `1.5.5`, `https://downloads.videolan.org/pub/videolan/dav1d/1.5.5/dav1d-1.5.5.tar.xz` | BSD-2-Clause | AV1 software decoder (`libdav1d`); hardware AV1 decode stays on FFmpeg's own `av1` decoder |
| SVT-AV1 (Alliance for Open Media) | `4.3.0`, `https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v4.3.0/SVT-AV1-v4.3.0.tar.bz2` | BSD-3-Clause-Clear (`LICENSE.md`; code from up to v0.8.7 also BSD-2-Clause, `LICENSE-BSD2.md`), with the Alliance for Open Media Patent License 1.0 (`PATENTS.md`) | AV1 software encoder (`libsvtav1`). Bundles `third_party/fastfeat` (BSD-3-Clause) and `third_party/safestringlib` (MIT) |
| Opus (Xiph.Org) | `1.6.1`, `https://downloads.xiph.org/releases/opus/opus-1.6.1.tar.gz` | BSD-3-Clause, with the royalty-free patent licences of Xiph.Org, Microsoft and Broadcom that `COPYING` names | Opus audio encoder and decoder (`libopus`) |

## Test Fonts (`crates/editor-text/tests/fonts/`, Not Shipped)

`scripts/build-text-test-fonts.py` subsets these faces from pinned Fontsource npm tarballs (SHA-256 checked) for the text tests; `SOURCES.txt` in that folder lists versions, hashes and character sets. Each subset is a Modified Version under the SIL Open Font License 1.1 and keeps its upstream names, none of which uses a Reserved Font Name. `test-bitmap-sbix.ttf` and `test-bitmap-cbdt.ttf` there are drawn from code and carry no third-party data.

| Component | Files | License | Notice |
|---|---|---|---|
| Inter 4.001 (`@fontsource/inter` `5.3.0`, `@fontsource-variable/inter` `5.3.1`) | `inter-latin-400.ttf`, `inter-latin-700.ttf`, `inter-latin-ext-400.ttf`, `inter-variable-latin.ttf` | SIL OFL-1.1 | `OFL-inter.txt` (`Copyright 2016 The Inter Project Authors`) |
| Noto Sans Arabic 2.012 (`@fontsource/noto-sans-arabic` `5.3.1`) | `noto-sans-arabic-400.ttf` | SIL OFL-1.1 | `OFL-noto-sans-arabic.txt` (`Copyright 2022 The Noto Project Authors`) |
| Noto Sans SC 2.004 (`@fontsource/noto-sans-sc` `5.3.2`) | `noto-sans-cjk-400.ttf` | SIL OFL-1.1, Reserved Font Name `Source` (not used by the subset's names) | `OFL-noto-sans-cjk.txt`; the font's name ID 0 reads `(c) 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source'.` |
| Noto Color Emoji 2.055 (`@fontsource/noto-color-emoji` `5.3.4`) | `noto-color-emoji-colrv1.ttf` | SIL OFL-1.1 | `OFL-noto-color-emoji.txt` (`Copyright 2021 Google Inc.`) |

## Models Downloaded on User Demand (Not Bundled)

The editor makes no network request the user did not initiate. Optional AI models (Whisper / Parakeet ASR, RIFE interpolation, CLIP / MiniLM semantic search) are downloaded on demand from Hugging Face only when triggered by the user and stored locally under `<userData>/models/` or browser Cache Storage.

## Showcase Media (`docs/media/`)

Demonstration videos, comparisons, and screenshots under `docs/media/` are `Copyright (C) 2026 Matteo Dante` and are provided solely to illustrate the documentation in this repository. They are not licensed under `AGPL-3.0-or-later` or MIT for third-party redistribution or marketing without permission.
