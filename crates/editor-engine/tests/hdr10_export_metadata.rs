#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Independent HDR10 metadata and BT.2020 PQ round-trip verification.
//!
//! Exports colour-managed HDR10 (BT.2020 + SMPTE ST 2084 PQ), HLG, and SDR clips and inspects the written MP4 files
//! without sharing the encoder's metadata helpers or the GPU's YCbCr conversion code:
//! 1. A self-contained ISO BMFF box parser checks the `colr` (`nclx`), `mdcv`, and `clli` boxes directly in the file
//!    bytes.
//! 2. libavformat demuxing (`probe_video_color_metadata`) verifies the stream's `AVCodecParameters` colour tags and
//!    `AV_PKT_DATA_MASTERING_DISPLAY_METADATA` / `AV_PKT_DATA_CONTENT_LIGHT_LEVEL` side data.
//! 3. Software HEVC decoding into raw P010 planes, followed by textbook ITU-R BT.2020 NCL 10-bit limited-range
//!    YCbCr->R'G'B' math, verifies eight distinct colour patches against CPU OpenColorIO.

#[cfg(any(target_os = "macos", windows))]
mod suite {
    use editor_color::{Config, ConfigSource, STUDIO_CONFIG};
    use editor_core::project::ColorManagement;
    use editor_engine::api::EngineApi;
    use editor_engine::color_kit::PQ_DISPLAY;
    use editor_engine::export::{ExportAudioCodec, ExportCodec, ExportHdr, ExportOptions};
    use editor_gpu::device::Gpu;
    use editor_media::decode::SoftwareDecoder;
    use editor_media::probe::probe_video_color_metadata;
    use editor_types::PixelFormat;
    use serde_json::json;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;

    const W: u32 = 256;
    const H: u32 = 128;
    const PATCH_W: u32 = 64;
    const PATCH_H: u32 = 64;

    /// Eight distinct patches arranged in a 4x2 grid (black, dark grey, mid grey, white, red, green, blue, ochre).
    const PATCHES: [(&str, [u8; 3]); 8] = [
        ("black", [0x10, 0x10, 0x10]),
        ("dark_grey", [0x48, 0x48, 0x48]),
        ("mid_grey", [0x80, 0x80, 0x80]),
        ("white", [0xf0, 0xf0, 0xf0]),
        ("red", [0xd9, 0x38, 0x2e]),
        ("green", [0x34, 0xb8, 0x4a]),
        ("blue", [0x26, 0x5c, 0xd8]),
        ("ochre", [0xc8, 0x8a, 0x3c]),
    ];

    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("editor-hdr10-meta-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            let _ = std::fs::remove_file(&path);
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct Mp4Nclx {
        primaries: u16,
        transfer: u16,
        matrix: u16,
        full_range: bool,
    }

    /// Raw ISO/IEC 14496-12 `mdcv` box payload (SMPTE ST 2086 order: Green, Blue, Red, White Point).
    #[derive(Debug, PartialEq, Eq)]
    struct Mp4Mdcv {
        green: (u16, u16),
        blue: (u16, u16),
        red: (u16, u16),
        white_point: (u16, u16),
        max_luminance: u32,
        min_luminance: u32,
    }

    /// Raw ISO/IEC 14496-12 `clli` box payload (CTA-861.3).
    #[derive(Debug, PartialEq, Eq)]
    struct Mp4Clli {
        max_cll: u16,
        max_fall: u16,
    }

    #[derive(Debug, Default)]
    struct Mp4VideoBoxes {
        nclx: Option<Mp4Nclx>,
        mdcv: Option<Mp4Mdcv>,
        clli: Option<Mp4Clli>,
    }

    fn read_u16_be(b: &[u8], at: usize) -> u16 {
        u16::from_be_bytes([b[at], b[at + 1]])
    }

    fn read_u32_be(b: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    fn read_u64_be(b: &[u8], at: usize) -> u64 {
        u64::from_be_bytes([
            b[at],
            b[at + 1],
            b[at + 2],
            b[at + 3],
            b[at + 4],
            b[at + 5],
            b[at + 6],
            b[at + 7],
        ])
    }

    /// Walks ISO BMFF boxes in `slice` to extract `colr` (`nclx`), `mdcv`, and `clli` under video sample entries.
    fn parse_mp4_boxes(slice: &[u8], out: &mut Mp4VideoBoxes) {
        let mut pos = 0usize;
        while pos + 8 <= slice.len() {
            let size32 = read_u32_be(slice, pos) as u64;
            let fourcc = &slice[pos + 4..pos + 8];
            let (box_size, header_len) = match size32 {
                0 => ((slice.len() - pos) as u64, 8usize),
                1 => {
                    if pos + 16 > slice.len() {
                        break;
                    }
                    (read_u64_be(slice, pos + 8), 16usize)
                }
                n => (n, 8usize),
            };
            let box_size = box_size as usize;
            if box_size < header_len || pos + box_size > slice.len() {
                break;
            }
            let payload = &slice[pos + header_len..pos + box_size];
            match fourcc {
                b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                    parse_mp4_boxes(payload, out);
                }
                b"stsd" if payload.len() >= 8 => {
                    // FullBox: 4 bytes version/flags + 4 bytes entry_count, followed by sample entry boxes.
                    parse_mp4_boxes(&payload[8..], out);
                }
                b"hvc1" | b"hev1" | b"avc1" if payload.len() >= 78 => {
                    // VisualSampleEntry fixed fields occupy 78 bytes before child boxes.
                    parse_mp4_boxes(&payload[78..], out);
                }
                b"colr" if payload.len() >= 11 && &payload[0..4] == b"nclx" => {
                    out.nclx = Some(Mp4Nclx {
                        primaries: read_u16_be(payload, 4),
                        transfer: read_u16_be(payload, 6),
                        matrix: read_u16_be(payload, 8),
                        full_range: (payload[10] & 0x80) != 0,
                    });
                }
                b"mdcv" if payload.len() == 24 => {
                    out.mdcv = Some(Mp4Mdcv {
                        green: (read_u16_be(payload, 0), read_u16_be(payload, 2)),
                        blue: (read_u16_be(payload, 4), read_u16_be(payload, 6)),
                        red: (read_u16_be(payload, 8), read_u16_be(payload, 10)),
                        white_point: (read_u16_be(payload, 12), read_u16_be(payload, 14)),
                        max_luminance: read_u32_be(payload, 16),
                        min_luminance: read_u32_be(payload, 20),
                    });
                }
                b"clli" if payload.len() == 4 => {
                    out.clli = Some(Mp4Clli {
                        max_cll: read_u16_be(payload, 0),
                        max_fall: read_u16_be(payload, 2),
                    });
                }
                _ => {}
            }
            pos += box_size;
        }
    }

    fn inspect_mp4_boxes(path: &Path) -> Mp4VideoBoxes {
        let bytes = std::fs::read(path).expect("read exported mp4");
        let mut boxes = Mp4VideoBoxes::default();
        parse_mp4_boxes(&bytes, &mut boxes);
        boxes
    }

    fn patch_project_json(color: &ColorManagement) -> String {
        let mut items = Vec::with_capacity(PATCHES.len());
        for (idx, (name, rgb)) in PATCHES.iter().enumerate() {
            let col = (idx % 4) as u32;
            let row = (idx / 4) as u32;
            let cx = col * PATCH_W + PATCH_W / 2;
            let cy = row * PATCH_H + PATCH_H / 2;
            let x = cx as f64 - (W as f64) / 2.0;
            let y = cy as f64 - (H as f64) / 2.0;
            let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
            items.push(json!({
                "id": format!("patch-{name}"),
                "type": "shape",
                "trackId": "t1",
                "from": 0,
                "durationInFrames": 12,
                "shapeType": "rectangle",
                "fillColor": hex,
                "transform": {
                    "x": x,
                    "y": y,
                    "width": PATCH_W,
                    "height": PATCH_H,
                    "rotation": 0,
                    "opacity": 1
                }
            }));
        }
        json!({
            "schemaVersion": "2.1",
            "id": "hdr10-meta",
            "name": "hdr10-meta",
            "metadata": {
                "width": W,
                "height": H,
                "fps": 30,
                "backgroundColor": "#000000",
                "workingFormat": "float32",
                "colorManagement": {
                    "config": color.config,
                    "workingSpace": color.working_space,
                    "display": color.display,
                    "view": color.view,
                    "hdrView": color.hdr_view,
                }
            },
            "media": {},
            "timeline": {
                "tracks": [{
                    "id": "t1",
                    "name": "V1",
                    "kind": "video",
                    "order": 0,
                    "visible": true,
                    "muted": false,
                    "solo": false,
                    "volume": 0,
                    "items": []
                }],
                "items": items,
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        })
        .to_string()
    }

    fn run_export(gpu: &Gpu, api: &EngineApi, out: &Path, hdr: Option<ExportHdr>) {
        let options = ExportOptions {
            codec: ExportCodec::HevcMain10,
            audio_codec: ExportAudioCodec::None,
            bits_per_pixel: 1.0,
            bit_rate: None,
            audio_bit_rate: 192_000,
            size: None,
            hdr,
            no_edit_list: false,
        };
        api.export(gpu, 0..6, out, &options, &AtomicBool::new(false), |_| {})
            .expect("export succeeds");
    }

    /// Independent textbook ITU-R BT.2020 NCL 10-bit limited-range YCbCr -> R'G'B' conversion on raw P010 planes.
    fn sample_p010_bt2020_ncl_limited(
        planes: &[Vec<u8>; 2],
        width: u32,
        x: u32,
        y: u32,
    ) -> [f64; 3] {
        let y_off = ((y * width + x) * 2) as usize;
        let y10 = f64::from(u16::from_le_bytes([planes[0][y_off], planes[0][y_off + 1]]) >> 6);

        let uv_x = x / 2;
        let uv_y = y / 2;
        let uv_stride = (width as usize) * 2;
        let uv_off = (uv_y as usize) * uv_stride + (uv_x as usize) * 4;
        let cb10 = f64::from(u16::from_le_bytes([planes[1][uv_off], planes[1][uv_off + 1]]) >> 6);
        let cr10 =
            f64::from(u16::from_le_bytes([planes[1][uv_off + 2], planes[1][uv_off + 3]]) >> 6);

        // ITU-R BT.2020 / BT.2100 Table 4 & 9: 10-bit narrow range Y in [64, 940], Cb/Cr in [64, 960] centered at 512.
        let yp = (y10 - 64.0) / 876.0;
        let cb = (cb10 - 512.0) / 896.0;
        let cr = (cr10 - 512.0) / 896.0;

        // ITU-R BT.2020 non-constant luminance coefficients.
        const KR: f64 = 0.2627;
        const KB: f64 = 0.0593;
        const KG: f64 = 1.0 - KR - KB;

        let r = yp + 2.0 * (1.0 - KR) * cr;
        let b = yp + 2.0 * (1.0 - KB) * cb;
        let g = yp - (2.0 * KR * (1.0 - KR) / KG) * cr - (2.0 * KB * (1.0 - KB) / KG) * cb;
        [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
    }

    fn cpu_ocio_pq(config: &Config, color: &ColorManagement, rgb: [u8; 3]) -> [f64; 3] {
        let mut px = [[
            f32::from(rgb[0]) / 255.0,
            f32::from(rgb[1]) / 255.0,
            f32::from(rgb[2]) / 255.0,
        ]];
        config
            .processor("sRGB - Display", &color.working_space)
            .unwrap()
            .apply(&mut px)
            .unwrap();
        config
            .display_view(&color.working_space, PQ_DISPLAY, &color.hdr_view)
            .unwrap()
            .apply(&mut px)
            .unwrap();
        [
            f64::from(px[0][0]),
            f64::from(px[0][1]),
            f64::from(px[0][2]),
        ]
    }

    #[test]
    fn hdr10_export_writes_mdcv_clli_and_independent_bt2020_pq_codes() {
        let gpu = Gpu::new(false).expect("GPU");
        let color = ColorManagement::aces();
        let config = Config::load(&ConfigSource::parse(STUDIO_CONFIG).unwrap()).unwrap();
        let api = EngineApi::open(&patch_project_json(&color), HashMap::new()).unwrap();

        let pq_file = TempFile::new("hdr10-pq.mp4");
        run_export(&gpu, &api, pq_file.path(), Some(ExportHdr::Pq));

        // 1. Independent ISO BMFF MP4 container box inspection (colr nclx, mdcv, clli).
        let boxes = inspect_mp4_boxes(pq_file.path());
        assert_eq!(
            boxes.nclx,
            Some(Mp4Nclx {
                primaries: 9, // ITU-T H.273 BT.2020
                transfer: 16, // ITU-T H.273 SMPTE ST 2084 (PQ)
                matrix: 9,    // ITU-T H.273 BT.2020 NCL
                full_range: false,
            }),
            "HDR10 MP4 must write BT.2020 / PQ / BT.2020-NCL limited-range nclx box"
        );
        assert_eq!(
            boxes.mdcv,
            Some(Mp4Mdcv {
                // Display P3 D65 in SMPTE ST 2086 / ISO BMFF (G, B, R, WP) order, units of 1/50_000.
                green: (13_250, 34_500),
                blue: (7_500, 3_000),
                red: (34_000, 16_000),
                white_point: (15_635, 16_450),
                // Luminance in 1/10_000 cd/m²: 1000.0 cd/m² max, 0.0050 cd/m² min.
                max_luminance: 10_000_000,
                min_luminance: 50,
            }),
            "HDR10 MP4 must write Display P3 D65 0.005..1000 cd/m² mdcv box"
        );
        assert_eq!(
            boxes.clli,
            Some(Mp4Clli {
                max_cll: 1000,
                max_fall: 400,
            }),
            "HDR10 MP4 must write MaxCLL=1000 / MaxFALL=400 clli box"
        );

        // 2. Independent libavformat stream metadata inspection.
        let probed = probe_video_color_metadata(pq_file.path()).expect("probe HDR10 metadata");
        assert_eq!(probed.color_primaries, 9);
        assert_eq!(probed.color_trc, 16);
        assert_eq!(probed.color_space, 9);
        assert_eq!(probed.color_range, 1); // AVCOL_RANGE_MPEG (limited)

        let mdm = probed
            .mastering_display
            .expect("AV_PKT_DATA_MASTERING_DISPLAY_METADATA missing");
        assert!(mdm.has_primaries && mdm.has_luminance);
        // FFmpeg AVMasteringDisplayMetadata stores primaries in (R, G, B) order.
        assert_eq!(
            mdm.display_primaries[0],
            [(34_000, 50_000), (16_000, 50_000)]
        );
        assert_eq!(
            mdm.display_primaries[1],
            [(13_250, 50_000), (34_500, 50_000)]
        );
        assert_eq!(mdm.display_primaries[2], [(7_500, 50_000), (3_000, 50_000)]);
        assert_eq!(mdm.white_point, [(15_635, 50_000), (16_450, 50_000)]);
        assert_eq!(mdm.min_luminance, (50, 10_000));
        assert_eq!(mdm.max_luminance, (10_000_000, 10_000));

        let cll = probed
            .content_light_level
            .expect("AV_PKT_DATA_CONTENT_LIGHT_LEVEL missing");
        assert_eq!((cll.max_cll, cll.max_fall), (1000, 400));

        // 3. Independent pixel round-trip: software HEVC -> raw P010 -> textbook BT.2020 NCL limited YCbCr->R'G'B'.
        let mut decoder = SoftwareDecoder::open(pq_file.path()).expect("software HEVC decoder");
        let frame = decoder
            .next_frame()
            .expect("decode first frame")
            .expect("first frame present");
        assert_eq!(frame.info.format, PixelFormat::P010);
        assert_eq!((frame.info.width, frame.info.height), (W, H));

        for (idx, (name, rgb)) in PATCHES.iter().enumerate() {
            let col = (idx % 4) as u32;
            let row = (idx / 4) as u32;
            let cx = col * PATCH_W + PATCH_W / 2;
            let cy = row * PATCH_H + PATCH_H / 2;
            let got = sample_p010_bt2020_ncl_limited(&frame.planes, W, cx, cy);
            let want = cpu_ocio_pq(&config, &color, *rgb);
            for ch in 0..3 {
                let diff = (got[ch] - want[ch]).abs();
                assert!(
                    diff < 0.025,
                    "patch {name} channel {ch}: decoded BT.2020 PQ {got:?} vs CPU OCIO {want:?} (diff {diff:.4})"
                );
            }
        }
    }

    #[test]
    fn sdr_and_hlg_exports_do_not_emit_hdr10_mastering_or_cll_metadata() {
        let gpu = Gpu::new(false).expect("GPU");
        let color = ColorManagement::aces();
        let api = EngineApi::open(&patch_project_json(&color), HashMap::new()).unwrap();

        // SDR export: BT.709 nclx, no mdcv, no clli.
        let sdr_file = TempFile::new("sdr-no-hdr10.mp4");
        run_export(&gpu, &api, sdr_file.path(), None);

        let sdr_boxes = inspect_mp4_boxes(sdr_file.path());
        assert_eq!(
            sdr_boxes.nclx,
            Some(Mp4Nclx {
                primaries: 1, // BT.709
                transfer: 1,  // BT.709
                matrix: 1,    // BT.709
                full_range: false,
            })
        );
        assert_eq!(sdr_boxes.mdcv, None, "SDR export must not write mdcv box");
        assert_eq!(sdr_boxes.clli, None, "SDR export must not write clli box");

        let sdr_probed = probe_video_color_metadata(sdr_file.path()).expect("probe SDR metadata");
        assert_eq!(sdr_probed.mastering_display, None);
        assert_eq!(sdr_probed.content_light_level, None);

        // HLG export: BT.2020 + ARIB STD-B67 nclx, no HDR10 mdcv/clli.
        let hlg_file = TempFile::new("hlg-no-hdr10.mp4");
        run_export(&gpu, &api, hlg_file.path(), Some(ExportHdr::Hlg));

        let hlg_boxes = inspect_mp4_boxes(hlg_file.path());
        assert_eq!(
            hlg_boxes.nclx,
            Some(Mp4Nclx {
                primaries: 9, // BT.2020
                transfer: 18, // ARIB STD-B67 (HLG)
                matrix: 9,    // BT.2020 NCL
                full_range: false,
            })
        );
        assert_eq!(hlg_boxes.mdcv, None, "HLG export must not write mdcv box");
        assert_eq!(hlg_boxes.clli, None, "HLG export must not write clli box");

        let hlg_probed = probe_video_color_metadata(hlg_file.path()).expect("probe HLG metadata");
        assert_eq!(hlg_probed.mastering_display, None);
        assert_eq!(hlg_probed.content_light_level, None);
    }
}
