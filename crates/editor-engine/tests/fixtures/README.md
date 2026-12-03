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

`testsrc2-256x144-30fps-bframes.mp4` (36 KB): the same 60 frames with B-frames (`has_b_frames` 2) and open GOPs, a
keyframe every 12 frames whose leading pictures come before it on screen, for `editor-media`'s seek test. Made on
3 Dec 2026 with FFmpeg 9.1 (gyan.dev's Windows build):

```sh
ffmpeg -f lavfi -i "testsrc2=size=256x144:rate=30" -frames:v 60 -c:v libx264 -pix_fmt yuv420p -profile:v high \
  -bf 3 -b_strategy 0 -g 12 -keyint_min 12 -sc_threshold 0 -crf 30 \
  -x264-params "open_gop=1:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=tv" \
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv -movflags +faststart -an \
  testsrc2-256x144-30fps-bframes.mp4
```

`testsrc2-256x144-vfr.mp4` (36 KB): 60 frames at a variable rate, 20 at 30 fps, 20 at 60 and 20 at 24, with B-frames
and open GOPs, in a 90 kHz track, for the same seek test. Made on 3 Dec 2026 with FFmpeg 9.1 (gyan.dev's Windows build):

```sh
ffmpeg -f lavfi -i "testsrc2=size=256x144:rate=30" -frames:v 60 \
  -vf "settb=1/90000,setpts='if(lt(N,20),N/30,if(lt(N,40),20/30+(N-20)/60,20/30+20/60+(N-40)/24))/TB'" \
  -fps_mode passthrough -enc_time_base 1/90000 -c:v libx264 -pix_fmt yuv420p -profile:v high \
  -bf 2 -b_strategy 0 -g 12 -keyint_min 12 -sc_threshold 0 -crf 30 \
  -x264-params "open_gop=1:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=tv" \
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv -video_track_timescale 90000 \
  -movflags +faststart -an testsrc2-256x144-vfr.mp4
```
