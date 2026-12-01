//! Hardware-accelerated H.264 720p preview proxy transcoder (M8b).
//!
//! Writes to `<out>.tmp.mp4` and atomically renames on completion. Uses FFmpeg/VideoToolbox `h264_videotoolbox`
//! (`NV12`, GOP 15, no B-frames for instant keyframe scrubbing) with automatic fallback to `hevc_videotoolbox` if
//! `h264_videotoolbox` cannot initialize.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NEXT_PROXY_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_proxy_path(out: &Path) -> PathBuf {
    let seq = NEXT_PROXY_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    out.with_extension(format!("tmp-{}-{seq}.mp4", std::process::id()))
}

struct TempProxyCleanup(Option<PathBuf>);

impl Drop for TempProxyCleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Parameters controlling preview proxy generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyOptions {
    pub max_width: u32,
    pub max_height: u32,
    pub bit_rate: i64,
    pub gop_size: i32,
}

impl Default for ProxyOptions {
    fn default() -> Self {
        Self {
            max_width: 1280,
            max_height: 720,
            bit_rate: 5_000_000,
            gop_size: 15,
        }
    }
}

/// Summary of a completed preview proxy file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxySummary {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub frames: i64,
    pub bytes: u64,
    pub codec: String,
}

/// Computes even target dimensions fitting inside `(max_w, max_h)` while preserving aspect ratio (never upscales).
pub fn fit_proxy_size(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let sw = src_w.max(2);
    let sh = src_h.max(2);
    let mw = max_w.max(2);
    let mh = max_h.max(2);
    let scale = (f64::from(mw) / f64::from(sw))
        .min(f64::from(mh) / f64::from(sh))
        .min(1.0);
    let make_even = |v: f64| -> u32 {
        let rounded = (v.round().max(2.0)) as u32;
        if rounded.is_multiple_of(2) {
            rounded
        } else {
            (rounded - 1).max(2)
        }
    };
    (
        make_even(f64::from(sw) * scale),
        make_even(f64::from(sh) * scale),
    )
}

/// Transcodes `source` to an intra/short-GOP 720p hardware proxy at `out`, honoring `cancel` and reporting `0.0..=1.0`.
pub fn generate_proxy(
    source: &Path,
    out: &Path,
    options: &ProxyOptions,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(f32),
) -> Result<ProxySummary, String> {
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (source, out, options, cancel, &mut on_progress);
        Err("proxy transcoding runs on macOS (VideoToolbox) and Windows (NVENC)".into())
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        use crate::source::{Policy, import, open};
        use editor_gpu::color::{Conversion, LinearToYuv, YuvToLinear};
        use editor_gpu::compositing::{Compositor, Picture};
        use editor_gpu::device::Gpu;
        use editor_gpu::interop::Importer;
        #[cfg(target_os = "macos")]
        use editor_gpu::interop::corevideo::CoreVideoImporter;
        use editor_media::encode::{EncodeBackend, EncodeCodec, EncodeSettings, VideoEncoder};
        use editor_media::probe::probe_media;
        use editor_types::compose::{LayerPlacement, MaskSet};
        use editor_types::{
            ColorInfo, FrameInfo, Matrix, PixelFormat, Primaries, Range, Rational, Transfer,
        };
        use std::sync::atomic::Ordering;

        if cancel.load(Ordering::Relaxed) {
            return Err("proxy generation cancelled".into());
        }
        let probe = probe_media(source).map_err(|e| format!("probe failed: {e}"))?;
        if probe.media_type != "video" || probe.width == 0 || probe.height == 0 {
            return Err("source has no video frames".into());
        }
        let (target_w, target_h) = fit_proxy_size(
            probe.width,
            probe.height,
            options.max_width,
            options.max_height,
        );
        let rate = Rational::new(
            probe.fps_fraction.0 as i64,
            probe.fps_fraction.1.max(1) as i64,
        )
        .ok_or_else(|| "invalid frame rate".to_string())?;
        let color = ColorInfo {
            primaries: Primaries::Bt709,
            transfer: Transfer::Bt709,
            matrix: Matrix::Bt709,
            range: Range::Limited,
        };

        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("creating proxy dir {}: {e}", parent.display()))?;
        }
        let tmp = temp_proxy_path(out);
        let mut tmp_cleanup = TempProxyCleanup(Some(tmp.clone()));

        let gpu = Gpu::new(false)?;
        let importer = Importer::new(&gpu).map_err(|e| format!("importer: {e}"))?;
        let mut decoder = open(&importer, source, Policy::Fallback)?;
        #[cfg(target_os = "macos")]
        let writer = CoreVideoImporter::new_writable(&gpu.device).map_err(|e| e.to_string())?;
        let yuv_to_linear = YuvToLinear::new(&gpu.device);
        let compositor = Compositor::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
        let linear_to_yuv = LinearToYuv::new(&gpu.device);

        let make_backend = || {
            #[cfg(target_os = "macos")]
            {
                EncodeBackend::VideoToolbox
            }
            #[cfg(windows)]
            {
                EncodeBackend::Nvenc(editor_media::decode::D3d11Device(
                    importer.d3d11().decoder_device(),
                ))
            }
        };
        let h264_settings = EncodeSettings {
            backend: make_backend(),
            codec: EncodeCodec::H264Nv12,
            width: target_w,
            height: target_h,
            frame_rate: rate,
            bit_rate: options.bit_rate,
            color,
            gop_size: Some(options.gop_size.max(1)),
            max_b_frames: Some(0),
            audio: None,
        };
        let (mut encoder, codec_name, out_pix_fmt) =
            match VideoEncoder::create(&tmp, &h264_settings) {
                Ok(enc) => (enc, "h264".to_string(), PixelFormat::Nv12),
                Err(_) => {
                    let _ = std::fs::remove_file(&tmp);
                    let hevc_settings = EncodeSettings {
                        backend: make_backend(),
                        codec: EncodeCodec::HevcMain10,
                        ..h264_settings
                    };
                    let enc =
                        VideoEncoder::create(&tmp, &hevc_settings).map_err(|e| e.to_string())?;
                    (enc, "hevc".to_string(), PixelFormat::P010)
                }
            };
        #[cfg(windows)]
        let export_slot = importer
            .d3d11()
            .export_slot_for(out_pix_fmt, (target_w, target_h))
            .map_err(|e| e.to_string())?;

        let out_info = FrameInfo {
            pts: 0,
            time_base: Rational::new(rate.den, rate.num).expect("a time base"),
            width: target_w,
            height: target_h,
            format: out_pix_fmt,
            color,
        };
        let out_conv = Conversion::display_referred(out_info.format, out_info.color)
            .map_err(|e| e.to_string())?;

        let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("proxy canvas"),
            size: wgpu::Extent3d {
                width: target_w,
                height: target_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });

        let placement = LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, target_w as f32, target_h as f32],
            viewport: [0.0, 0.0, target_w as f32, target_h as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: MaskSet::default(),
        };

        let mut src_tex: Option<(u32, u32, wgpu::Texture)> = None;
        #[cfg(target_os = "macos")]
        let (tx, rx) = std::sync::mpsc::channel();
        let mut frames = 0i64;
        let duration = probe.duration.max(0.001);
        on_progress(0.0);

        loop {
            if cancel.load(Ordering::Relaxed) {
                encoder.cancel();
                let _ = std::fs::remove_file(&tmp);
                return Err("proxy generation cancelled".into());
            }
            let Some(frame) = decoder.next_frame()? else {
                break;
            };
            let info = *frame.info();
            let pts_sec = info.pts as f64 * info.time_base.as_f64();
            let in_conv =
                Conversion::display_referred(info.format, info.color).map_err(|e| e.to_string())?;
            let in_lease =
                import(&importer, &gpu.device, &gpu.queue, frame).map_err(|e| e.to_string())?;

            let linear_tex = match &src_tex {
                Some((w, h, _)) if *w == info.width && *h == info.height => {
                    &src_tex.as_ref().unwrap().2
                }
                _ => {
                    let t = YuvToLinear::output_texture(
                        &gpu.device,
                        &info,
                        wgpu::TextureUsages::TEXTURE_BINDING,
                    );
                    src_tex = Some((info.width, info.height, t));
                    &src_tex.as_ref().unwrap().2
                }
            };
            let src_pic = Picture::from_view(linear_tex.create_view(&Default::default()));

            let mut commands = gpu.device.create_command_encoder(&Default::default());
            yuv_to_linear.encode(
                &gpu.device,
                &mut commands,
                &in_lease.planes,
                &in_conv,
                linear_tex,
            );
            compositor.encode_picture(
                &gpu.device,
                &mut commands,
                &canvas,
                &[(placement.clone(), &src_pic)],
            );

            let surface = encoder.surface().map_err(|e| e.to_string())?;
            #[cfg(target_os = "macos")]
            let returned_surface = {
                let out_lease = writer
                    .import_surface(&gpu.device, surface, out_info)
                    .map_err(|e| e.to_string())?;
                linear_to_yuv.encode(
                    &gpu.device,
                    &mut commands,
                    &canvas,
                    &out_lease.planes,
                    out_info.format,
                    &out_conv,
                );

                gpu.queue.submit([commands.finish()]);
                in_lease.retire(&gpu.queue);
                let tx = tx.clone();
                out_lease.retire_with(&gpu.queue, move |kept| {
                    let _ = tx.send(kept);
                });
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .map_err(|e| e.to_string())?;
                let kept = rx
                    .recv()
                    .map_err(|_| "proxy encoder surface was not returned".to_string())?;
                *kept
                    .into_iter()
                    .find_map(|b| b.downcast::<editor_media::encode::EncoderSurface>().ok())
                    .ok_or("proxy lease kept no encoder surface")?
            };
            #[cfg(windows)]
            let returned_surface = {
                linear_to_yuv.encode(
                    &gpu.device,
                    &mut commands,
                    &canvas,
                    &export_slot.planes,
                    out_info.format,
                    &out_conv,
                );
                let rendered = importer
                    .d3d11()
                    .signal_next_submit()
                    .map_err(|e| e.to_string())?;
                gpu.queue.submit([commands.finish()]);
                in_lease.retire(&gpu.queue);
                importer
                    .d3d11()
                    .export_frame(&export_slot, rendered, &surface)
                    .map_err(|e| e.to_string())?;
                surface
            };
            encoder
                .send(returned_surface, frames)
                .map_err(|e| e.to_string())?;
            frames += 1;
            if frames % 5 == 0 {
                on_progress((pts_sec / duration).clamp(0.01, 0.98) as f32);
            }
        }

        let summary = encoder.finish().map_err(|e| e.to_string())?;
        if cancel.load(Ordering::Relaxed) {
            return Err("proxy generation cancelled".into());
        }
        if out.exists() {
            let _ = std::fs::remove_file(out);
        }
        std::fs::rename(&tmp, out).map_err(|e| format!("renaming proxy: {e}"))?;
        tmp_cleanup.0 = None;
        let bytes = std::fs::metadata(out)
            .map(|m| m.len())
            .unwrap_or(summary.bytes);
        on_progress(1.0);
        Ok(ProxySummary {
            path: out.to_path_buf(),
            width: target_w,
            height: target_h,
            frames: summary.frames,
            bytes,
            codec: codec_name,
        })
    }
}

#[cfg(all(test, any(target_os = "macos", windows)))]
mod tests {
    use super::*;

    #[test]
    fn generates_720p_h264_proxy_from_fixture() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let out = std::env::temp_dir().join(format!(
            "editor-engine-proxy-test-{}.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&out);
        let cancel = AtomicBool::new(false);
        let mut last = 0.0f32;
        let summary = generate_proxy(&fixture, &out, &ProxyOptions::default(), &cancel, |p| {
            last = p;
        })
        .expect("generate proxy");
        let probed = editor_media::probe::probe_media(&out).expect("probe proxy");
        let _ = std::fs::remove_file(&out);
        assert_eq!((summary.width, summary.height), (256, 144));
        assert!(summary.frames > 0);
        assert!(summary.bytes > 0);
        assert!((last - 1.0).abs() < 1e-4);
        assert_eq!((probed.width, probed.height), (256, 144));
        assert!(probed.gop_interval > 0.0 && probed.gop_interval <= 1.0);
    }

    #[test]
    fn temp_proxy_path_generates_unique_per_job_paths() {
        let out = Path::new("/tmp/proxies/media-1.mp4");
        let a = temp_proxy_path(out);
        let b = temp_proxy_path(out);
        assert_ne!(a, b);
        assert_eq!(a.parent(), out.parent());
        assert!(a.to_string_lossy().contains(".tmp-"));
        assert_eq!(a.extension().and_then(|e| e.to_str()), Some("mp4"));
    }
}
