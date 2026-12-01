# Render and export

Verifies that a timeline project with variable `speedCurve`, optical-flow slow motion, and vector motion blur renders an accurate PNG frame and exports a valid MP4 stream through the native GPU pipeline.

## Sub-features

- `retime-frame`: decodes unique source frames, applies optical-flow interpolation + RSMB vector motion blur, and composites PNG frame 6.
- `h264-export`: encodes all 18 frames to H.264 MP4 and writes valid stream metadata.

## How to get to it (user POV)

- Open or import a project in Editor Standalone and click Export, or run `editor render` / `editor export` from the CLI.

## Driving it with verify-editor.sh

Preconditions: `verify-editor.sh doctor` exits 0.

- Render frame + export MP4: `RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh drive-render` -> creates non-empty `frame-006.png`, `out.mp4`, `ffprobe.txt` (`codec_name=h264`, `duration=1.000000`, `nb_frames=30`), and exits 0.
- Clean scratch: `RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh cleanup` -> removes `/tmp/editor-verify-verify-1` while preserving `/tmp/editor-verify-evidence-verify-1/render/`.

## Gotchas

- Running `editor` without `EDITOR_FFMPEG_LIBDIR` pointing to `vendor/ffmpeg/macos-arm64/lib` fails dynamic library lookup for `libavcodec`.
- Projects using `speedCurve` must keep the clip's embedded audio muted (`embeddedAudioMuted: true` or `volume <= -59.9`) until variable-speed audio resampling is implemented.
