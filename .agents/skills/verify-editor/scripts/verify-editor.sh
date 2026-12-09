#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
RUN_ID="${RUN_ID:-verify-1}"
SCRATCH_DIR="/tmp/editor-verify-${RUN_ID}"
EVIDENCE_DIR="/tmp/editor-verify-evidence-${RUN_ID}"
FIXTURE="$ROOT_DIR/crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4"

find_cli() {
  for base in "$ROOT_DIR" "$ROOT_DIR/.."; do
    for cand in "$base/target/release/editor.exe" "$base/target/release/editor" "$base/target/debug/editor.exe" "$base/target/debug/editor"; do
      if [ -x "$cand" ]; then
        echo "$cand"
        return 0
      fi
    done
  done
  return 1
}

find_ffmpeg_lib() {
  for base in "$ROOT_DIR/vendor/ffmpeg" "$ROOT_DIR/../vendor/ffmpeg"; do
    for cand in \
      "$base/macos-arm64/lib" \
      "$base/linux-x64/lib" \
      "$base/windows-x86_64/bin"; do
      if [ -d "$cand" ]; then
        echo "$cand"
        return 0
      fi
    done
  done
  return 1
}

cmd_doctor() {
  local cli ffmpeg_lib addon_path
  cli="$(find_cli)" || {
    echo "MISSING editor CLI in target/{release,debug}/editor (run: cargo build -p editor-cli)" >&2
    return 1
  }
  ffmpeg_lib="$(find_ffmpeg_lib)" || {
    echo "MISSING vendored FFmpeg in vendor/ffmpeg/ (run: sh scripts/build-ffmpeg-shared.sh)" >&2
    return 1
  }
  addon_path="$ROOT_DIR/desktop/apps/standalone/dist/editor_bridge.node"
  if [ ! -f "$addon_path" ]; then
    echo "MISSING standalone native addon at $addon_path (run: npm --prefix desktop/apps/standalone run build)" >&2
    return 1
  fi
  if [ ! -f "$FIXTURE" ]; then
    echo "MISSING test fixture: $FIXTURE" >&2
    return 1
  fi
  echo "HEAD: $(git -C "$ROOT_DIR" rev-parse --short HEAD)"
  echo "CLI: $cli"
  echo "FFMPEG_LIB: $ffmpeg_lib"
  echo "ADDON: $addon_path"
  PATH="$ffmpeg_lib:$PATH" EDITOR_FFMPEG_LIBDIR="$ffmpeg_lib" "$cli" probe "$FIXTURE" >/dev/null
  echo "doctor: OK (probe succeeded)"
}

cmd_drive_render() {
  local cli ffmpeg_lib
  cli="$(find_cli)"
  ffmpeg_lib="$(find_ffmpeg_lib)"
  mkdir -p "$SCRATCH_DIR" "$EVIDENCE_DIR/render"
  local proj="$SCRATCH_DIR/verify-project.json"
  cat > "$proj" <<EOF
{
  "schemaVersion": "2.1",
  "id": "verify-$RUN_ID",
  "name": "Verify Render $RUN_ID",
  "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
  "media": { "clip0": "$FIXTURE" },
  "timeline": {
    "tracks": [{ "id": "t0", "name": "Video", "kind": "video", "visible": true, "solo": false, "locked": false, "muted": false, "volume": 0, "order": 0, "items": [] }],
    "items": [{
      "id": "item0",
      "type": "video",
      "trackId": "t0",
      "from": 0,
      "durationInFrames": 18,
      "mediaId": "clip0",
      "sourceWidth": 256,
      "sourceHeight": 144,
      "sourceFps": 30,
      "sourceStart": 0,
      "sourceDuration": 90,
      "speed": 1,
      "speedCurve": {
        "keys": [
          { "frame": 0, "speed": 2.0 },
          { "frame": 9, "speed": 0.5, "ease": "smooth" },
          { "frame": 18, "speed": 1.5 }
        ]
      },
      "motionBlur": {
        "shutterDegrees": 180,
        "smoothSlowMotion": "optical-flow",
        "flowDetail": "normal",
        "flowEdges": "mix"
      },
      "embeddedAudioMuted": true,
      "volume": -60
    }],
    "transitions": [],
    "keyframes": []
  }
}
EOF
  local log="$EVIDENCE_DIR/render/render.log"
  local png="$EVIDENCE_DIR/render/frame-006.png"
  local mp4="$EVIDENCE_DIR/render/out.mp4"
  local probe_txt="$EVIDENCE_DIR/render/ffprobe.txt"
  {
    echo "=== render frame 6 ==="
    PATH="$ffmpeg_lib:$PATH" EDITOR_FFMPEG_LIBDIR="$ffmpeg_lib" "$cli" render "$proj" --frame 6 --out "$png" --media "clip0=$FIXTURE"
    echo "=== export mp4 ==="
    PATH="$ffmpeg_lib:$PATH" EDITOR_FFMPEG_LIBDIR="$ffmpeg_lib" "$cli" export "$proj" --out "$mp4" --media "clip0=$FIXTURE" --codec h264 --audio-codec none
  } >"$log" 2>&1
  if command -v ffprobe >/dev/null 2>&1; then
    ffprobe -v error -show_entries stream=codec_name,width,height,nb_frames,r_frame_rate -show_entries format=duration,size -of default=noprint_wrappers=1 "$mp4" > "$probe_txt"
  else
    echo "WARN: ffprobe not installed" > "$probe_txt"
  fi
  test -s "$png"
  test -s "$mp4"
  cat "$probe_txt"
  echo "drive-render: OK -> $EVIDENCE_DIR/render"
}

cmd_drive_mcp() {
  mkdir -p "$EVIDENCE_DIR/mcp"
  local log="$EVIDENCE_DIR/mcp/mcp-test.log"
  local ffmpeg_lib
  ffmpeg_lib="$(find_ffmpeg_lib)"
  PATH="$ffmpeg_lib:$PATH" EDITOR_FFMPEG_LIBDIR="$ffmpeg_lib" npm --prefix "$ROOT_DIR/desktop/packages/mcp-server" test >"$log" 2>&1
  cat "$log"
  echo "drive-mcp: OK -> $log"
}

cmd_cleanup() {
  rm -rf "$SCRATCH_DIR"
  echo "cleanup: removed $SCRATCH_DIR (evidence preserved at $EVIDENCE_DIR)"
}

case "${1:-}" in
  doctor) cmd_doctor ;;
  drive-render) cmd_drive_render ;;
  drive-mcp) cmd_drive_mcp ;;
  cleanup) cmd_cleanup ;;
  *)
    echo "Usage: $0 {doctor|drive-render|drive-mcp|cleanup}" >&2
    exit 2
    ;;
esac
