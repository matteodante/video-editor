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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxySummary {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub frames: i64,
    pub bytes: u64,
    pub codec: String,
}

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
        use editor_gpu::working::WorkingFormat;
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
        // A proxy is an 8/10-bit display-referred file, so its transcode runs in half float whatever the project's
        // working format.
        let yuv_to_linear = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
        let compositor = Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
        let linear_to_yuv = LinearToYuv::new(&gpu.device);

        let make_backend = || -> Result<EncodeBackend, String> {
            #[cfg(target_os = "macos")]
            {
                Ok(EncodeBackend::VideoToolbox)
            }
            #[cfg(windows)]
            {
                Ok(EncodeBackend::Nvenc(crate::source::d3d11_device(
                    &importer,
                )?))
            }
        };
        let h264_settings = EncodeSettings {
            backend: make_backend()?,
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
                        backend: make_backend()?,
                        codec: EncodeCodec::HevcMain10,
                        ..h264_settings
                    };
                    let enc =
                        VideoEncoder::create(&tmp, &hevc_settings).map_err(|e| e.to_string())?;
                    (enc, "hevc".to_string(), PixelFormat::P010)
                }
            };
        #[cfg(windows)]
        let mut ring = importer
            .d3d11()
            .export_ring(out_pix_fmt, (target_w, target_h), 1)
            .map_err(|e| e.to_string())?;

        let out_info = FrameInfo {
            pts: 0,
            time_base: Rational::new(rate.den, rate.num)
                .ok_or_else(|| "invalid time base".to_string())?,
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

        let quarter = (probe.rotation_degrees / 90.0).round();
        let rot_steps = if (probe.rotation_degrees - quarter * 90.0).abs() <= 0.5 {
            (quarter as i64).rem_euclid(4)
        } else {
            0
        };
        let (to_layer, media_rect) = match rot_steps {
            // +90° CCW (display_rotation == +90): coded (0,0) maps to display bottom-left (0, target_h).
            1 => (
                [0.0, -1.0, target_h as f32, 1.0, 0.0, 0.0],
                [0.0, 0.0, target_h as f32, target_w as f32],
            ),
            // 180°: flip both axes.
            2 => (
                [-1.0, 0.0, target_w as f32, 0.0, -1.0, target_h as f32],
                [0.0, 0.0, target_w as f32, target_h as f32],
            ),
            // -90° CCW == 90° CW (standard portrait phone video): coded (0,0) maps to display top-right (target_w, 0).
            3 => (
                [0.0, 1.0, 0.0, -1.0, 0.0, target_w as f32],
                [0.0, 0.0, target_h as f32, target_w as f32],
            ),
            _ => (
                [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, target_w as f32, target_h as f32],
            ),
        };
        let placement = LayerPlacement {
            to_layer,
            media: media_rect,
            viewport: media_rect,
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
        let mut out_index = 0i64;
        let frame_dur_sec = rate.den as f64 / rate.num.max(1) as f64;
        let duration = probe.duration.max(0.001);
        on_progress(0.0);

        let mut pending_next = decoder.next_frame()?;
        let mut origin_pts: Option<f64> = None;

        while let Some(frame) = pending_next.take() {
            if cancel.load(Ordering::Relaxed) {
                encoder.cancel();
                let _ = std::fs::remove_file(&tmp);
                return Err("proxy generation cancelled".into());
            }
            pending_next = decoder.next_frame()?;

            let info = *frame.info();
            let pts_sec = info.pts as f64 * info.time_base.as_f64();
            let valid_pts = info.pts != i64::MIN && pts_sec.is_finite();
            let base_pts = if valid_pts {
                *origin_pts.get_or_insert(if pts_sec > 0.0 && pts_sec < frame_dur_sec * 2.0 {
                    0.0
                } else {
                    pts_sec
                })
            } else {
                0.0
            };
            let rel_pts = (pts_sec - base_pts).max(0.0);

            let emit_count: usize = if !valid_pts {
                1
            } else if let Some(ref next_f) = pending_next {
                let next_info = next_f.info();
                let next_pts = next_info.pts as f64 * next_info.time_base.as_f64();
                let next_rel = (next_pts - base_pts).max(rel_pts);
                if next_info.pts == i64::MIN || !next_pts.is_finite() || next_rel <= rel_pts + 1e-6
                {
                    1
                } else {
                    let mut count = 0usize;
                    while ((out_index + count as i64) as f64) * frame_dur_sec + 1e-4 < next_rel {
                        count += 1;
                        if count >= 600 {
                            break;
                        }
                    }
                    count
                }
            } else {
                let end_sec = probe.duration.max(rel_pts + frame_dur_sec);
                let mut count = 0usize;
                while ((out_index + count as i64) as f64) * frame_dur_sec + frame_dur_sec * 0.5
                    < end_sec
                {
                    count += 1;
                    if count >= 600 {
                        break;
                    }
                }
                if count == 0
                    && (out_index == 0 || (out_index as f64) * frame_dur_sec <= rel_pts + 1e-4)
                {
                    1
                } else {
                    count
                }
            };

            if emit_count == 0 {
                drop(frame);
                continue;
            }

            let in_conv =
                Conversion::display_referred(info.format, info.color).map_err(|e| e.to_string())?;
            let in_lease =
                import(&importer, &gpu.device, &gpu.queue, frame).map_err(|e| e.to_string())?;

            if !matches!(&src_tex, Some((w, h, _)) if *w == info.width && *h == info.height) {
                let t = YuvToLinear::output_texture(
                    &gpu.device,
                    &info,
                    WorkingFormat::Float16,
                    wgpu::TextureUsages::TEXTURE_BINDING,
                );
                src_tex = Some((info.width, info.height, t));
            }
            let Some((_, _, linear_tex)) = &src_tex else {
                return Err("proxy source texture missing".to_string());
            };
            let src_pic = Picture::from_view(linear_tex.create_view(&Default::default()));

            let mut prep_cmds = gpu.device.create_command_encoder(&Default::default());
            yuv_to_linear.encode(
                &gpu.device,
                &mut prep_cmds,
                &in_lease.planes,
                &in_conv,
                linear_tex,
            );
            compositor.encode_picture(
                &gpu.device,
                &mut prep_cmds,
                &canvas,
                &[(placement.clone(), &src_pic)],
            );
            gpu.queue.submit([prep_cmds.finish()]);
            in_lease.retire(&gpu.queue);

            for _ in 0..emit_count {
                if cancel.load(Ordering::Relaxed) {
                    encoder.cancel();
                    let _ = std::fs::remove_file(&tmp);
                    return Err("proxy generation cancelled".into());
                }
                let mut commands = gpu.device.create_command_encoder(&Default::default());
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
                    let slot = ring.begin().map_err(|e| e.to_string())?;
                    linear_to_yuv.encode(
                        &gpu.device,
                        &mut commands,
                        &canvas,
                        ring.planes(slot),
                        out_info.format,
                        &out_conv,
                    );
                    let rendered = ring.submit(commands.finish()).map_err(|e| e.to_string())?;
                    ring.export_frame(slot, rendered, &surface)
                        .map_err(|e| e.to_string())?;
                    surface
                };
                encoder
                    .send(returned_surface, out_index)
                    .map_err(|e| e.to_string())?;
                out_index += 1;
                if out_index % 5 == 0 {
                    on_progress((rel_pts / duration).clamp(0.01, 0.98) as f32);
                }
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

    #[test]
    fn vfr_proxy_preserves_duration_and_timestamps() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-vfr.mp4");
        let orig = editor_media::probe::probe_media(&fixture).expect("probe vfr");
        let out = std::env::temp_dir().join(format!(
            "editor-engine-vfr-proxy-test-{}.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&out);
        let cancel = AtomicBool::new(false);
        let summary = generate_proxy(&fixture, &out, &ProxyOptions::default(), &cancel, |_| {})
            .expect("generate vfr proxy");
        let probed = editor_media::probe::probe_media(&out).expect("probe vfr proxy");

        // Compare luma near the end of the clip (t = 1.4s, well past the 60fps burst).
        // If VFR timestamps were dropped and frames encoded sequentially, t = 1.4s in the proxy
        // either doesn't exist or shows a completely different frame than the original!
        let mut orig_dec =
            editor_media::decode::SoftwareDecoder::open(&fixture).expect("open orig");
        let mut proxy_dec = editor_media::decode::SoftwareDecoder::open(&out).expect("open proxy");
        let orig_f = orig_dec
            .sample_at(1.4)
            .expect("orig 1.4")
            .expect("orig frame");
        let proxy_f = proxy_dec
            .sample_at(1.4)
            .expect("proxy 1.4")
            .expect("proxy frame");
        let _ = std::fs::remove_file(&out);

        assert!(
            (probed.duration - orig.duration).abs() < 0.12,
            "VFR proxy duration drifted: orig={:.3}s proxy={:.3}s (frames={})",
            orig.duration,
            probed.duration,
            summary.frames
        );
        let mean_y_diff: f64 = orig_f.planes[0]
            .iter()
            .zip(proxy_f.planes[0].iter())
            .map(|(&a, &b)| (f64::from(a) - f64::from(b)).abs())
            .sum::<f64>()
            / (orig_f.planes[0].len().max(1) as f64);
        assert!(
            mean_y_diff < 18.0,
            "VFR proxy frame at t=1.4s drifted out of sync with original (mean Y diff={mean_y_diff:.1})"
        );
    }

    #[test]
    fn rotated_portrait_proxy_rotates_pixels_without_stretching() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let mut bytes = std::fs::read(&fixture).expect("read fixture");
        // Patch the MP4 tkhd 3x3 identity display matrix [1,0,0, 0,1,0, 0,0,0x40000000]
        // to 90° CW portrait [0,1,0, -1,0,0, 0,0,0x40000000] (rotation_degrees == -90.0).
        let ident: [u8; 36] = [
            0x00, 0x01, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x01, 0x00, 0x00, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x00, 0x00, 0x00,
        ];
        let rot_cw90: [u8; 36] = [
            0, 0, 0, 0, 0x00, 0x01, 0x00, 0x00, 0, 0, 0, 0, 0xff, 0xff, 0x00, 0x00, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x00, 0x00, 0x00,
        ];
        let pos = bytes
            .windows(ident.len())
            .rposition(|w| w == ident)
            .expect("find tkhd display matrix in fixture mp4");
        bytes[pos..pos + ident.len()].copy_from_slice(&rot_cw90);

        let rot_src = std::env::temp_dir().join(format!(
            "editor-engine-rot90-src-{}.mp4",
            std::process::id()
        ));
        let out = std::env::temp_dir().join(format!(
            "editor-engine-rot90-proxy-{}.mp4",
            std::process::id()
        ));
        std::fs::write(&rot_src, &bytes).expect("write rotated mp4");
        let _ = std::fs::remove_file(&out);

        let probed_src = editor_media::probe::probe_media(&rot_src).expect("probe rotated src");
        assert_eq!((probed_src.width, probed_src.height), (144, 256));
        assert!((probed_src.rotation_degrees - (-90.0)).abs() < 1.0);

        let cancel = AtomicBool::new(false);
        let summary = generate_proxy(&rot_src, &out, &ProxyOptions::default(), &cancel, |_| {})
            .expect("generate rotated proxy");
        let probed_out = editor_media::probe::probe_media(&out).expect("probe rotated proxy");

        // Compare decoded Y plane of proxy (144x256) against 90° CW rotated original (256x144).
        let mut src_dec =
            editor_media::decode::SoftwareDecoder::open(&rot_src).expect("open rot src");
        let mut out_dec =
            editor_media::decode::SoftwareDecoder::open(&out).expect("open rot proxy");
        let src_f = src_dec.next_frame().expect("src f").expect("src f0");
        let out_f = out_dec.next_frame().expect("out f").expect("out f0");
        let _ = std::fs::remove_file(&rot_src);
        let _ = std::fs::remove_file(&out);

        assert_eq!((summary.width, summary.height), (144, 256));
        assert_eq!((probed_out.width, probed_out.height), (144, 256));
        let (sw, sh) = (src_f.info.width as usize, src_f.info.height as usize);
        let (ow, oh) = (out_f.info.width as usize, out_f.info.height as usize);
        assert_eq!((sw, sh), (256, 144));
        assert_eq!((ow, oh), (144, 256));

        // For 90° CW rotation: display (x, y) comes from coded (u = y, v = sh - 1 - x).
        let luma_u8 = |f: &editor_media::decode::MemoryFrame, idx: usize| -> f64 {
            if f.info.format.bytes_per_sample() == 2 {
                let b = &f.planes[0];
                f64::from(u16::from_le_bytes([b[idx * 2], b[idx * 2 + 1]]) >> 8)
            } else {
                f64::from(f.planes[0][idx])
            }
        };
        let mut rotated_err = 0.0_f64;
        let mut stretched_err = 0.0_f64;
        let mut count = 0usize;
        for y in 8..(oh - 8) {
            for x in 8..(ow - 8) {
                let py = luma_u8(&out_f, y * ow + x);
                let rot_y = luma_u8(&src_f, (sh - 1 - x) * sw + y);
                let stretch_u = (x * sw) / ow;
                let stretch_v = (y * sh) / oh;
                let stretch_y = luma_u8(&src_f, stretch_v * sw + stretch_u);
                rotated_err += (py - rot_y).abs();
                stretched_err += (py - stretch_y).abs();
                count += 1;
            }
        }
        rotated_err /= count as f64;
        stretched_err /= count as f64;
        assert!(
            rotated_err < 16.0 && rotated_err * 2.0 < stretched_err,
            "portrait proxy was stretched instead of rotated: rotated_err={rotated_err:.1}, stretched_err={stretched_err:.1}"
        );
    }
}
