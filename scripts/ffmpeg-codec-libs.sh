# The permissive codec libraries both FFmpeg builders (build-ffmpeg-shared.sh, build-ffmpeg-shared-win.sh) link
# statically into libavcodec, pinned to one release each and checked by SHA-256 before anything is built. Sourced, not
# run.

VPX_VERSION=1.17.0
VPX_URL="https://github.com/webmproject/libvpx/archive/refs/tags/v$VPX_VERSION.tar.gz"
VPX_SHA256=1020f184046187baa2985dbde38e0691f49c44088bca7a1842b0236c6081dc0a
DAV1D_VERSION=1.5.5
DAV1D_URL="https://downloads.videolan.org/pub/videolan/dav1d/$DAV1D_VERSION/dav1d-$DAV1D_VERSION.tar.xz"
DAV1D_SHA256=ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e
SVTAV1_VERSION=4.3.0
SVTAV1_URL="https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v$SVTAV1_VERSION/SVT-AV1-v$SVTAV1_VERSION.tar.bz2"
SVTAV1_SHA256=9223ce06e6172ad41357ed23b3b00f036e03794b86b0e20ea9ccb3f648b8955d
OPUS_VERSION=1.6.1
OPUS_URL="https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz"
OPUS_SHA256=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
CODEC_LIBS_STAMP="libvpx-$VPX_VERSION:$VPX_SHA256 dav1d-$DAV1D_VERSION:$DAV1D_SHA256 \
svt-av1-$SVTAV1_VERSION:$SVTAV1_SHA256 opus-$OPUS_VERSION:$OPUS_SHA256"
# What --enable-libvpx etc. must have turned on: configure only warns when libvpx lacks one codec.
CODEC_LIBS_CONFIG="CONFIG_LIBVPX_VP9_ENCODER CONFIG_LIBVPX_VP9_DECODER CONFIG_LIBDAV1D_DECODER CONFIG_LIBSVTAV1_ENCODER \
CONFIG_LIBOPUS_ENCODER CONFIG_LIBOPUS_DECODER"

# codec_libs_unpack DOWNLOADS SRC: unpacks the four archives (already checked) from DOWNLOADS into SRC.
codec_libs_unpack() {
  tar -xzf "$1/libvpx-$VPX_VERSION.tar.gz" -C "$2"
  tar -xJf "$1/dav1d-$DAV1D_VERSION.tar.xz" -C "$2"
  tar -xjf "$1/SVT-AV1-v$SVTAV1_VERSION.tar.bz2" -C "$2"
  tar -xzf "$1/opus-$OPUS_VERSION.tar.gz" -C "$2"
}

# codec_libs_check_config FFSRC: fails unless FFmpeg's configure, run in FFSRC, turned on every codec in
# CODEC_LIBS_CONFIG (per-codec switches live in config_components.h, not config.h).
codec_libs_check_config() {
  for name in $CODEC_LIBS_CONFIG; do
    if ! grep -q "^#define $name 1\$" "$1/config_components.h"; then
      echo "ffmpeg-codec-libs: configure left $name off" >&2
      return 1
    fi
  done
}

# codec_libs_notice SRC: the notice of the four libraries for NOTICE.txt, with the licence texts from their sources in
# SRC. Their BSD licences ask for the copyright notice and conditions to travel with the binaries.
codec_libs_notice() {
  cat <<EOF
Linked statically into libavcodec, each under its own permissive licence (full texts below):
  libvpx $VPX_VERSION (BSD-3-Clause, WebM patent grant; bundled x86inc.asm ISC, x86-64 only)   $VPX_URL
    SHA-256 $VPX_SHA256
  dav1d $DAV1D_VERSION (BSD-2-Clause)   $DAV1D_URL
    SHA-256 $DAV1D_SHA256
  SVT-AV1 $SVTAV1_VERSION (BSD-3-Clause-Clear and BSD-2-Clause, Alliance for Open Media Patent License 1.0; bundled
    fastfeat BSD-3-Clause, safestringlib MIT)   $SVTAV1_URL
    SHA-256 $SVTAV1_SHA256
  Opus $OPUS_VERSION (BSD-3-Clause)   $OPUS_URL
    SHA-256 $OPUS_SHA256
EOF
  for file in "libvpx-$VPX_VERSION/LICENSE" "libvpx-$VPX_VERSION/PATENTS" \
    "libvpx-$VPX_VERSION/third_party/x86inc/LICENSE" "dav1d-$DAV1D_VERSION/COPYING" \
    "SVT-AV1-v$SVTAV1_VERSION/LICENSE.md" "SVT-AV1-v$SVTAV1_VERSION/LICENSE-BSD2.md" \
    "SVT-AV1-v$SVTAV1_VERSION/PATENTS.md" "SVT-AV1-v$SVTAV1_VERSION/third_party/fastfeat/LICENSE" \
    "SVT-AV1-v$SVTAV1_VERSION/third_party/safestringlib/LICENSE" "opus-$OPUS_VERSION/COPYING"; do
    printf '\n==== %s\n\n' "$file"
    cat "$1/$file"
  done
}
