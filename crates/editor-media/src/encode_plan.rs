use crate::decode::DecodeError as Error;
use crate::encode::EncodeCodec;
use editor_ffmpeg_sys as ff;
use editor_types::AlphaMode;

fn plain(op: &'static str, message: impl Into<String>) -> Error {
    Error {
        op,
        code: 0,
        message: message.into(),
    }
}

/// PCI vendor identity used to order Windows hardware video encoder candidates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    #[default]
    Unknown,
}

impl GpuVendor {
    pub fn from_pci_id(vendor_id: u32) -> Self {
        match vendor_id {
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CandidateMode {
    Default,
    MediaFoundationHw,
    MediaFoundationSw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EncoderCandidate {
    pub name: &'static str,
    pub hw_pix_fmt: Option<ff::AVPixelFormat::Type>,
    pub sw_pix_fmt: ff::AVPixelFormat::Type,
    pub mode: CandidateMode,
}

impl EncoderCandidate {
    pub(crate) const fn new(
        name: &'static str,
        hw_pix_fmt: Option<ff::AVPixelFormat::Type>,
        sw_pix_fmt: ff::AVPixelFormat::Type,
    ) -> Self {
        Self {
            name,
            hw_pix_fmt,
            sw_pix_fmt,
            mode: CandidateMode::Default,
        }
    }

    pub(crate) fn label(self) -> String {
        match self.mode {
            CandidateMode::Default => self.name.to_owned(),
            CandidateMode::MediaFoundationHw => format!("{}[hw]", self.name),
            CandidateMode::MediaFoundationSw => format!("{}[sw]", self.name),
        }
    }
}

pub(crate) fn software_candidate(codec: EncodeCodec) -> Result<EncoderCandidate, Error> {
    let (name, pix) = match codec {
        EncodeCodec::ProRes4444 => ("prores_ks", ff::AVPixelFormat::AV_PIX_FMT_YUVA444P10LE),
        EncodeCodec::WebmVp9Alpha => ("libvpx-vp9", ff::AVPixelFormat::AV_PIX_FMT_YUVA420P),
        EncodeCodec::DnxHrHq => ("dnxhd", ff::AVPixelFormat::AV_PIX_FMT_YUV422P),
        EncodeCodec::DnxHrHqx => ("dnxhd", ff::AVPixelFormat::AV_PIX_FMT_YUV422P10LE),
        EncodeCodec::DnxHr444 => ("dnxhd", ff::AVPixelFormat::AV_PIX_FMT_YUV444P10LE),
        EncodeCodec::Av1 => ("libsvtav1", ff::AVPixelFormat::AV_PIX_FMT_YUV420P),
        EncodeCodec::HevcMain10
        | EncodeCodec::H264Nv12
        | EncodeCodec::ProRes422
        | EncodeCodec::ProRes422Hq => {
            return Err(plain(
                "create",
                "software backend is only used for ProRes 4444, WebM VP9 alpha, DNxHR, and AV1",
            ));
        }
    };
    Ok(EncoderCandidate::new(name, None, pix))
}

/// Plans the ordered Windows encoder fallback chain for `vendor`, `codec`, and HDR state.
/// Compiled on all targets so vendor routing and fallback invariants stay tested on macOS too.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn windows_encoder_candidates(
    vendor: GpuVendor,
    codec: EncodeCodec,
    is_hdr: bool,
    has_d3d11: bool,
    allow_cpu_fallback: bool,
) -> Result<Vec<EncoderCandidate>, Error> {
    use ff::AVPixelFormat as F;
    let d3d11 = Some(F::AV_PIX_FMT_D3D11);
    let mf = |name: &'static str, mode: CandidateMode| EncoderCandidate {
        name,
        hw_pix_fmt: None,
        sw_pix_fmt: F::AV_PIX_FMT_NV12,
        mode,
    };
    let ordered_hw = |nvenc: EncoderCandidate,
                      amf: EncoderCandidate,
                      mf_hw: Option<EncoderCandidate>,
                      sw: Option<EncoderCandidate>| {
        let mut list = Vec::with_capacity(4);
        match vendor {
            GpuVendor::Amd => list.extend([amf, nvenc]),
            GpuVendor::Intel => {
                list.extend(mf_hw);
                list.extend([nvenc, amf]);
            }
            GpuVendor::Nvidia | GpuVendor::Unknown => list.extend([nvenc, amf]),
        }
        if vendor != GpuVendor::Intel {
            list.extend(mf_hw);
        }
        list.extend(sw);
        list
    };
    match codec {
        EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq => Err(plain(
            "create",
            "Apple ProRes hardware encode is only available on macOS",
        )),
        EncodeCodec::ProRes4444
        | EncodeCodec::WebmVp9Alpha
        | EncodeCodec::DnxHrHq
        | EncodeCodec::DnxHrHqx
        | EncodeCodec::DnxHr444 => Ok(vec![software_candidate(codec)?]),
        EncodeCodec::H264Nv12 => {
            let mf_hw = mf("h264_mf", CandidateMode::MediaFoundationHw);
            let mf_sw = mf("h264_mf", CandidateMode::MediaFoundationSw);
            if !has_d3d11 {
                return Ok(vec![mf_sw]);
            }
            Ok(ordered_hw(
                EncoderCandidate::new("h264_nvenc", d3d11, F::AV_PIX_FMT_NV12),
                EncoderCandidate::new("h264_amf", d3d11, F::AV_PIX_FMT_NV12),
                allow_cpu_fallback.then_some(mf_hw),
                allow_cpu_fallback.then_some(mf_sw),
            ))
        }
        EncodeCodec::HevcMain10 => {
            let mf_hw = mf("hevc_mf", CandidateMode::MediaFoundationHw);
            let mf_sw = mf("hevc_mf", CandidateMode::MediaFoundationSw);
            if !has_d3d11 {
                if is_hdr {
                    return Err(plain(
                        "create",
                        "10-bit HDR HEVC export on Windows requires a 10-bit hardware encoder (NVENC or AMF)",
                    ));
                }
                return Ok(vec![mf_sw]);
            }
            let allow_mf = allow_cpu_fallback && !is_hdr;
            Ok(ordered_hw(
                EncoderCandidate::new("hevc_nvenc", d3d11, F::AV_PIX_FMT_P010LE),
                EncoderCandidate::new("hevc_amf", d3d11, F::AV_PIX_FMT_P010LE),
                allow_mf.then_some(mf_hw),
                allow_mf.then_some(mf_sw),
            ))
        }
        EncodeCodec::Av1 => {
            let svt = EncoderCandidate::new("libsvtav1", None, F::AV_PIX_FMT_YUV420P);
            if !has_d3d11 || (vendor == GpuVendor::Intel && allow_cpu_fallback) {
                return Ok(vec![svt]);
            }
            Ok(ordered_hw(
                EncoderCandidate::new("av1_nvenc", d3d11, F::AV_PIX_FMT_NV12),
                EncoderCandidate::new("av1_amf", d3d11, F::AV_PIX_FMT_NV12),
                None,
                allow_cpu_fallback.then_some(svt),
            ))
        }
    }
}

/// Packs float RGBA into BT.709 limited-range NV12 (`data[0]` = Y, `data[1]` = interleaved UV).
pub(crate) fn pack_nv12_planes(
    (y_plane, y_stride): (&mut [u8], usize),
    (uv_plane, uv_stride): (&mut [u8], usize),
    rgba: &[f32],
    (width, height): (usize, usize),
    alpha_mode: AlphaMode,
) {
    let sample = |x: usize, y: usize| -> (f32, f32, f32) {
        let idx = (y * width + x) * 4;
        let r = rgba[idx].clamp(0.0, 1.0);
        let g = rgba[idx + 1].clamp(0.0, 1.0);
        let b = rgba[idx + 2].clamp(0.0, 1.0);
        let a = rgba[idx + 3].clamp(0.0, 1.0);
        let (r, g, b) = match alpha_mode {
            AlphaMode::Premultiplied => (r * a, g * a, b * a),
            AlphaMode::None | AlphaMode::Straight => (r, g, b),
        };
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let cb = (b - luma) / (2.0 * (1.0 - 0.0722));
        let cr = (r - luma) / (2.0 * (1.0 - 0.2126));
        (luma, cb, cr)
    };
    for row in 0..height {
        let y_row = &mut y_plane[row * y_stride..row * y_stride + width];
        for (col, y_out) in y_row.iter_mut().enumerate() {
            let (y, _, _) = sample(col, row);
            *y_out = (16.0 + 219.0 * y).round().clamp(16.0, 235.0) as u8;
        }
    }
    let cw = width.div_ceil(2);
    let ch = height.div_ceil(2);
    for cy in 0..ch {
        let uv_row = &mut uv_plane[cy * uv_stride..cy * uv_stride + cw * 2];
        for cx in 0..cw {
            let mut sum_cb = 0.0f32;
            let mut sum_cr = 0.0f32;
            for dy in 0..2 {
                let py = (cy * 2 + dy).min(height - 1);
                for dx in 0..2 {
                    let px = (cx * 2 + dx).min(width - 1);
                    let (_, cb, cr) = sample(px, py);
                    sum_cb += cb;
                    sum_cr += cr;
                }
            }
            uv_row[cx * 2] = (128.0 + 224.0 * (sum_cb * 0.25)).round().clamp(16.0, 240.0) as u8;
            uv_row[cx * 2 + 1] = (128.0 + 224.0 * (sum_cr * 0.25)).round().clamp(16.0, 240.0) as u8;
        }
    }
}

/// # Safety
/// `frame` must be an allocated `AV_PIX_FMT_NV12` frame of at least `width x height`.
pub(crate) unsafe fn pack_nv12_into_avframe(
    frame: *mut ff::AVFrame,
    rgba: &[f32],
    width: usize,
    height: usize,
    alpha_mode: AlphaMode,
) {
    // SAFETY: caller verified `frame` has allocated NV12 Y and UV planes for `width x height`.
    unsafe {
        let y_stride = (*frame).linesize[0] as usize;
        let uv_stride = (*frame).linesize[1] as usize;
        let ch = height.div_ceil(2);
        let y_plane = std::slice::from_raw_parts_mut((*frame).data[0], height * y_stride);
        let uv_plane = std::slice::from_raw_parts_mut((*frame).data[1], ch * uv_stride);
        pack_nv12_planes(
            (y_plane, y_stride),
            (uv_plane, uv_stride),
            rgba,
            (width, height),
            alpha_mode,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_encoder_candidates_route_by_gpu_vendor_and_fallback_cleanly() {
        assert_eq!(GpuVendor::from_pci_id(0x10DE), GpuVendor::Nvidia);
        assert_eq!(GpuVendor::from_pci_id(0x1002), GpuVendor::Amd);
        assert_eq!(GpuVendor::from_pci_id(0x1022), GpuVendor::Amd);
        assert_eq!(GpuVendor::from_pci_id(0x8086), GpuVendor::Intel);
        assert_eq!(GpuVendor::from_pci_id(0x1414), GpuVendor::Unknown);

        let names =
            |v: &[EncoderCandidate]| -> Vec<String> { v.iter().map(|c| c.label()).collect() };

        let nv_h264 =
            windows_encoder_candidates(GpuVendor::Nvidia, EncodeCodec::H264Nv12, false, true, true)
                .unwrap();
        assert_eq!(
            names(&nv_h264),
            ["h264_nvenc", "h264_amf", "h264_mf[hw]", "h264_mf[sw]"]
        );
        assert!(nv_h264[0].hw_pix_fmt.is_some() && nv_h264[1].hw_pix_fmt.is_some());
        assert!(nv_h264[2].hw_pix_fmt.is_none() && nv_h264[3].hw_pix_fmt.is_none());

        let amd_h264 =
            windows_encoder_candidates(GpuVendor::Amd, EncodeCodec::H264Nv12, false, true, true)
                .unwrap();
        assert_eq!(
            names(&amd_h264),
            ["h264_amf", "h264_nvenc", "h264_mf[hw]", "h264_mf[sw]"]
        );

        let intel_h264 =
            windows_encoder_candidates(GpuVendor::Intel, EncodeCodec::H264Nv12, false, true, true)
                .unwrap();
        assert_eq!(
            names(&intel_h264),
            ["h264_mf[hw]", "h264_nvenc", "h264_amf", "h264_mf[sw]"]
        );

        let sw_h264 = windows_encoder_candidates(
            GpuVendor::Unknown,
            EncodeCodec::H264Nv12,
            false,
            false,
            true,
        )
        .unwrap();
        assert_eq!(names(&sw_h264), ["h264_mf[sw]"]);

        let amd_hevc_sdr =
            windows_encoder_candidates(GpuVendor::Amd, EncodeCodec::HevcMain10, false, true, true)
                .unwrap();
        assert_eq!(
            names(&amd_hevc_sdr),
            ["hevc_amf", "hevc_nvenc", "hevc_mf[hw]", "hevc_mf[sw]"]
        );
        let amd_hevc_hdr =
            windows_encoder_candidates(GpuVendor::Amd, EncodeCodec::HevcMain10, true, true, true)
                .unwrap();
        assert_eq!(names(&amd_hevc_hdr), ["hevc_amf", "hevc_nvenc"]);
        let intel_hevc_sdr = windows_encoder_candidates(
            GpuVendor::Intel,
            EncodeCodec::HevcMain10,
            false,
            true,
            true,
        )
        .unwrap();
        assert_eq!(
            names(&intel_hevc_sdr),
            ["hevc_mf[hw]", "hevc_nvenc", "hevc_amf", "hevc_mf[sw]"]
        );
        assert!(
            windows_encoder_candidates(
                GpuVendor::Unknown,
                EncodeCodec::HevcMain10,
                true,
                false,
                true
            )
            .is_err()
        );

        let amd_av1 =
            windows_encoder_candidates(GpuVendor::Amd, EncodeCodec::Av1, false, true, true)
                .unwrap();
        assert_eq!(names(&amd_av1), ["av1_amf", "av1_nvenc", "libsvtav1"]);
        let intel_av1 =
            windows_encoder_candidates(GpuVendor::Intel, EncodeCodec::Av1, false, true, true)
                .unwrap();
        assert_eq!(names(&intel_av1), ["libsvtav1"]);

        let proxy_h264 = windows_encoder_candidates(
            GpuVendor::Nvidia,
            EncodeCodec::H264Nv12,
            false,
            true,
            false,
        )
        .unwrap();
        assert_eq!(names(&proxy_h264), ["h264_nvenc", "h264_amf"]);
        assert!(
            windows_encoder_candidates(
                GpuVendor::Nvidia,
                EncodeCodec::ProRes422,
                false,
                true,
                true
            )
            .is_err()
        );
    }

    #[test]
    fn pack_nv12_planes_writes_bt709_limited_luma_and_interleaved_chroma() {
        let (w, h) = (4usize, 4usize);
        let mut rgba = vec![0.0f32; w * h * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [1.0, 1.0, 1.0, 1.0];
        }
        let mut y = vec![0u8; w * h];
        let mut uv = vec![0u8; (w / 2) * 2 * (h / 2)];
        pack_nv12_planes((&mut y, w), (&mut uv, w), &rgba, (w, h), AlphaMode::None);
        assert!(y.iter().all(|&v| v == 235), "white Y must be 235: {y:?}");
        assert!(uv.iter().all(|&v| v == 128), "white UV must be 128: {uv:?}");

        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [1.0, 0.0, 0.0, 1.0];
        }
        pack_nv12_planes((&mut y, w), (&mut uv, w), &rgba, (w, h), AlphaMode::None);
        assert!(y.iter().all(|&v| (62..=64).contains(&v)), "red Y: {y:?}");
        for pair in uv.as_chunks::<2>().0 {
            assert!((101..=103).contains(&pair[0]), "red U: {pair:?}");
            assert_eq!(pair[1], 240, "red V: {pair:?}");
        }
    }
}
