// The FFmpeg headers editor-ffmpeg-sys binds. Platform hardware headers (hwcontext_videotoolbox.h, the D3D ones) are
// left out on purpose: the device and pixel-format enums are in hwcontext.h and pixfmt.h, and the platform surface a
// frame carries is read as a raw pointer by the module that imports it.
#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libavutil/avutil.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixdesc.h>
#include <libavutil/opt.h>
#include <libavutil/channel_layout.h>
#include <libavutil/mastering_display_metadata.h>
#include <libswresample/swresample.h>
