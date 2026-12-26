# Third-Party Notices (`video-editor`)

`video-editor` is dual-licensed under the GNU Affero General Public License v3.0 or later (`AGPL-3.0-or-later`, `LICENSE`) or a paid Commercial License. It isolates the generic editor engine, desktop shell, standalone app, MCP server, and migrated UI away from external host extensions and third-party GPL components. File provenance is recorded in `ORIGINS.md`.

## Upstream & Derived MIT Software

| Component | Where | License | Notice |
|---|---|---|---|
| FreeCut (`walterlow/freecut`) | `desktop/packages/editor-ui/src/` and `desktop/packages/editor-ui/public/moss-tts/` | MIT | `desktop/packages/editor-ui/src/studio/licenses/FREECUT-LICENSE.txt` (`Copyright (c) 2025 FreeCut`) |
| Electron | Desktop runtime (`45.3.4`) | MIT | `LICENSE.electron.txt` / `LICENSES.chromium.html` in Electron dist |
| wgpu / naga / glow | Rust GPU stack | MIT OR Apache-2.0 | Standard Cargo dependency notices |
| cpal / rustfft | Rust audio & FFT | Apache-2.0 / MIT | Standard Cargo dependency notices |
| assert_no_alloc (`1.1.2`) | Allocation checks around the audio device callback (debug and test builds) | BSD-1-Clause | `LICENSE` in the crate (`Copyright (c) 2020 Florian Jung`) |
| dotlottie-rs / vello / parley | Vector & text rendering | MIT OR Apache-2.0 | Build-time `cbindgen` (`MPL-2.0`, not linked) |
| `resvg` / `usvg` (`0.51.0`) & `tiny-skia` (`0.12.0`) | Pure-Rust offline SVG parsing and rasterization in `editor-media` (`default-features = false`, `raster-images`) | Apache-2.0 OR MIT (`resvg`, `usvg`), BSD-3-Clause (`tiny-skia`) | Standard Cargo dependency notices (`github.com/linebender/resvg`) |
| DirectX Shader Compiler (`dxcompiler.dll`, Windows only) | `v1.9.2609`, fetched by `scripts/fetch-dxc.sh` | Apache-2.0 WITH LLVM-exception / NCSA (LLVM Release License) and MIT | `LICENSE-LLVM.txt` and `LICENCE-MIT.txt` shipped beside `dxcompiler.dll` (`dxil.dll` is not bundled) |
| ONNX Runtime (`libonnxruntime`, `1.31.1`) | Local inference in `editor-vision`, fetched by `scripts/fetch-onnxruntime.sh` (macOS arm64 `onnxruntime-osx-arm64-1.31.1.tgz` SHA-256 `2e1344a1926ee50eb25b38153cb6992c3567515aef0e677a1a520a1798896d6f`; Windows x64 `onnxruntime-win-x64-1.31.1.zip` SHA-256 `5869e26bb25314375f2d5ef1877e3ea06b1543d6c710e6e4a1ec2f7177ab4b2c`) from `github.com/microsoft/onnxruntime/releases`, loaded at run time | MIT (`Copyright (c) Microsoft Corporation`) | `LICENSE` and `ThirdPartyNotices.txt` copied beside the library in the app's `Resources/onnxruntime/` (`resources/onnxruntime/` on Windows) |
| "Beat This!" small (`beat_this_small.onnx`, `mel_spectrogram.onnx`) | Finds the beats and bars of a song in `editor-vision`, fetched by `scripts/fetch-beat-model.sh` (SHA-256 of each file pinned there) from `github.com/danigb/beat-this-rs`; `beat_this.rs` follows the windows and peak picking of that port | MIT (`Copyright (c) 2024 Institute of Computational Perception, JKU Linz, Austria`; `Copyright (c) 2025 danigb`) | `LICENSE` copied beside the model in the app's `Resources/models/beat-this-small/` (`resources/models/beat-this-small/` on Windows) |
| `ort` / `ort-sys` (`2.0.0-rc.15`) | Rust bindings to ONNX Runtime in `editor-vision`, built without download features (`load-dynamic`) | MIT OR Apache-2.0 | Standard Cargo dependency notices |
| onnxruntime-web / `@huggingface/transformers` | In-browser ONNX inference in `editor-ui` | MIT / Apache-2.0 | Packaged headers; their Node-only `onnxruntime-node` and native `sharp` (`@img/sharp-libvips-*`, LGPL-3.0) are not in app bundles |

## MOSS-TTS tokenizer

The third-party components embedded in `desktop/packages/editor-ui/public/moss-tts/tokenizer_sandbox.js` retain their own terms. The bundle identifies `base64-js`, `ieee754`, `buffer` and the `@sctg/sentencepiece-js` wrapper. Its inline notices identify BSD-3-Clause for `ieee754` and MIT for `buffer`.

The wrapper embeds a separate SentencePiece WebAssembly binary (486,317 bytes, SHA-256 `762f35161c22bb6561c2300dd6f32e5ab682025dc718fd6568c71d1730283619`). Multiple wrapper releases contain the same binary, so its digest alone cannot identify the wrapper version.

## Weak Copyleft / Shared Native Dependencies

| Component | Version / Scope | License | Notes |
|---|---|---|---|
| FFmpeg (`libavformat`, `libavcodec`, `libavutil`, `libswresample`) | `9.0.2`, built by `scripts/build-ffmpeg-shared.sh` (macOS) and `scripts/build-ffmpeg-shared-win.sh` (Windows) | LGPL-2.1-or-later (no `--enable-gpl`, no `--enable-nonfree`) | Dynamically linked shared libraries; redistribute with `COPYING.LGPLv2.1` and `NOTICE.txt` so users can relink/replace them. `libavcodec` carries the permissive codec libraries below, linked in statically |
| `option-ext` (via `dirs-sys`) | `0.2.0` (Cargo transitive) | MPL-2.0 | File-level weak copyleft unmodified crates.io dependency |
| `mediabunny` + `@mediabunny/*` encoders | `1.66.1` (JS/UI) | MPL-2.0 | File-level weak copyleft dependency used for browser AI worker demux/helpers |
| Bundled web fonts (`@fontsource/*`, `apps/standalone/src/fonts/`, `docs/media/fonts/`) | WOFF2 UI, site & title families (Space Grotesk, Anton, IBM Plex Sans/Mono, title faces) | SIL OFL-1.1 / Apache-2.0 / Ubuntu Font Licence 1.0 | Per-family attribution in `desktop/packages/editor-ui/src/studio/licenses/font-licenses.ts`; `space-grotesk-OFL.txt` and per-package `@fontsource/*/LICENSE` files shipped under `fonts/` in app bundles |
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

## OpenColorIO and Its Libraries, Statically Linked into `editor-color`

`scripts/build-ocio-static.sh` and `scripts/build-ocio-static-win.sh` fetch these exact releases over HTTPS from upstream, check the SHA-256 pinned in `scripts/ocio-libs.sh` and build them as static libraries, which the `editor-color` crate links; no system, Homebrew or `pkg-config` copy is used. The licence texts are written to `vendor/ocio/<platform>/LICENSES/`, which `scripts/build-ocio-static.sh` (macOS) and `scripts/build-ocio-static-win.sh` (Windows, MSVC) write from each source archive, beside a `NOTICE.txt` naming every release below. `cargo xtask check-boundaries` fails when a version or SHA-256 pinned in `scripts/ocio-libs.sh` is missing from this table.

| Component | Version / Source | License | Notes |
|---|---|---|---|
| OpenColorIO (Academy Software Foundation) | `2.5.2`, `https://github.com/AcademySoftwareFoundation/OpenColorIO/archive/refs/tags/v2.5.2.tar.gz`, SHA-256 `722601e01b78b7a12da4829cb450674935f404b0e508f3f20046fa77570e3272` | BSD-3-Clause (`LICENSE`) | Built with `OCIO_USE_SIMD=OFF` and without its apps, Python and Java bindings, OpenFX and Nuke plugins, tests or docs. Compiles in from its own `ext/` folder xxHash `0.8.1` (BSD-2-Clause) and headers stripped from SampleICC `1.2.6` (ICC Software License, Version 0.2), whose texts `THIRD-PARTY.md` carries (shipped as `LICENSES/OpenColorIO-THIRD-PARTY.txt`); `src/OpenColorIO/fileformats/FileFormatCDL.cpp` keeps its own BSD-3-Clause notice (`Copyright (c) 2014 Cinesite VFX Ltd, et al.`), shipped as `LICENSES/OpenColorIO-FileFormatCDL.txt`. The argparse, strutil, UnitTest, `FindNuke.cmake` and OpenFX Support Library code that `THIRD-PARTY.md` also lists serves only the apps, tests, CMake modules and plugins this build leaves out |
| expat | `2.11.0`, `https://github.com/libexpat/libexpat/releases/download/R_2_11_0/expat-2.11.0.tar.xz`, SHA-256 `61e7614b602201c28a189dafee78f5bceaee192bbde46a930752ff09cf5542fa` | MIT (`COPYING`) | XML parser for the CLF and CTF LUT files of a config |
| yaml-cpp | `0.8.0`, `https://github.com/jbeder/yaml-cpp/archive/refs/tags/0.8.0.tar.gz`, SHA-256 `fbe74bbdcee21d656715688706da3c8becfd946d92cd44705cc6098bb23b3a16` | MIT (`LICENSE`) | YAML parser for `config.ocio` |
| pystring | `1.1.4`, `https://github.com/imageworks/pystring/archive/refs/tags/v1.1.4.tar.gz`, SHA-256 `49da0fe2a049340d3c45cce530df63a2278af936003642330287b68cefd788fb` | BSD-3-Clause (`LICENSE`) | String helpers; the builder compiles its one source file |
| Imath (Academy Software Foundation) | `3.2.1`, `https://github.com/AcademySoftwareFoundation/Imath/releases/download/v3.2.1/Imath-3.2.1.tar.gz`, SHA-256 `8e016fd33f240acacd457fcf9a2a0473e68aed57897fa4e27bc02a278aab23f8` | BSD-3-Clause (`LICENSE.md`) | The `half` float type (`Imath/half.h`), built with `IMATH_HALF_USE_LOOKUP_TABLE=OFF` |
| zlib | `1.3.1`, `https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.xz`, SHA-256 `38ef96b8dfe510d42707d9c781877914792541133e1870841463bfa73f883e32` | Zlib (`LICENSE`) | Deflate for minizip-ng; only the static archive is linked |
| minizip-ng | `4.0.10`, `https://github.com/zlib-ng/minizip-ng/archive/refs/tags/4.0.10.tar.gz`, SHA-256 `c362e35ee973fa7be58cc5e38a4a6c23cc8f7e652555daf4f115a9eb2d3a6be7` | Zlib (`LICENSE`) | Reads `.ocioz` config archives; built with zlib only (no bzip2, LZMA, zstd, OpenSSL, iconv or encryption) |

## Models Downloaded on User Demand (Not Bundled)

The editor makes no network request the user did not initiate. Optional AI models (RIFE interpolation, CLIP / MiniLM semantic search and the other browser-run models) are downloaded on demand from Hugging Face only when triggered by the user and stored in browser Cache Storage. The Whisper base speech model below is downloaded by the desktop shell only after the user clicks Download, checked against its SHA-256 and stored under `<userData>/models/`.

Local transcription (`editor-vision`) offers one model. Nothing in the editor downloads it on its own: the engine's model store installs a file the host has downloaded at the user's request (`visionInstallPart`), verified against the SHA-256 compiled into `crates/editor-vision/src/manifest.rs` before it is renamed into place:

| Model | Files (revision `27a07b4b52b3a4c5886134bb4320e93e1a4bbc7c`) | License |
|---|---|---|
| Whisper base, ONNX export `huggingface.co/onnx-community/whisper-base` | `onnx/encoder_model.onnx` (`a9f3b752833b49e880dec91ee5b6d936112be7c3ea07c221024ba493439f46fe`), `onnx/decoder_model_merged.onnx` (`514903744bb1b45803ec571af99b31110491c6f77b0a154825866995fb124b73`), `vocab.json` (`50d6a919f0a0601d56a04eb583c780d18553aa388254ba3158eb6a00f13e2c1a`), `generation_config.json` (`61070cf8de25b1e9256e8e102ded49d8d24a8369ed36ef84fdf21549e68125a0`), `config.json` (`f4d0608f7d918166da7edb3e188de5ef1bfe70d9802e785d271fd88111e9cf4b`) | Weights MIT (`github.com/openai/whisper` `LICENSE`, `Copyright (c) 2022 OpenAI`); ONNX export Apache-2.0 (model card of `onnx-community/whisper-base`) |

## Showcase Media (`docs/media/`)

Demonstration videos, comparisons, and screenshots under `docs/media/` are `Copyright (C) 2026 Matteo Dante` and are provided solely to illustrate the documentation in this repository. They are not licensed under `AGPL-3.0-or-later` or MIT for third-party redistribution or marketing without permission.
