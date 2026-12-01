# Test clips

`testsrc2-256x144-30fps.mp4` (40 KB): 60 frames of FFmpeg's `testsrc2` pattern, H.264 8-bit 4:2:0, tagged BT.709
limited range, no B-frames, a keyframe every 10 frames, so frame k is decoded at k / 30 s and a seek lands at most 9
frames before its target. Made on 26 Nov 2026 with Homebrew's FFmpeg (the vendored build has no command line):

```sh
ffmpeg -f lavfi -i "testsrc2=size=256x144:rate=30" -frames:v 60 -c:v libx264 -pix_fmt yuv420p -profile:v high \
  -bf 0 -g 10 -keyint_min 10 -sc_threshold 0 -crf 30 \
  -x264-params "colorprim=bt709:transfer=bt709:colormatrix=bt709:range=tv" \
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv -movflags +faststart -an \
  testsrc2-256x144-30fps.mp4
```
