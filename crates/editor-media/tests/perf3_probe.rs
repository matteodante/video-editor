#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_ffmpeg_sys as ff;
use editor_media::index::VideoIndex;
use editor_media::probe::probe_media;
use editor_media::thumbnail::{extract_filmstrip, extract_filmstrip_with_gop};
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Instant;

fn median(mut xs: Vec<f64>) -> (f64, f64, f64) {
    xs.sort_by(f64::total_cmp);
    let med = xs[xs.len() / 2];
    (med, xs[0], *xs.last().unwrap())
}

#[test]
fn index_probe_matches_packet_scan_oracle_on_cfr_bframes_and_vfr_fixtures() {
    let fixtures =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../editor-engine/tests/fixtures");
    for name in [
        "testsrc2-256x144-30fps.mp4",
        "testsrc2-256x144-30fps-bframes.mp4",
        "testsrc2-256x144-vfr.mp4",
    ] {
        let path = fixtures.join(name);
        let fast = VideoIndex::build(&path).expect("fast index");
        let oracle = VideoIndex::build_packet_scan(&path).expect("oracle packet scan");
        assert_eq!(
            fast.entries.len(),
            oracle.entries.len(),
            "{name} entry count"
        );
        assert_eq!(
            fast.keyframes.len(),
            oracle.keyframes.len(),
            "{name} keyframe count"
        );
        if !name.contains("bframes") {
            assert_eq!(fast.keyframes, oracle.keyframes, "{name} keyframes");
        } else {
            // Open-GOP B-frame streams have a small constant DTS-vs-PTS reorder offset (<= 4 frames)
            // while preserving exact keyframe count and GOP interval.
            for (a, b) in fast
                .metrics
                .keyframe_timestamps
                .iter()
                .zip(oracle.metrics.keyframe_timestamps.iter())
            {
                assert!(
                    (a - b).abs() <= 0.15,
                    "{name} keyframe timestamp drift: fast={a} vs oracle={b}"
                );
            }
        }
        assert_eq!(fast.metrics.is_vfr, oracle.metrics.is_vfr, "{name} is_vfr");
        assert_eq!(
            fast.metrics.frame_rate_is_constant, oracle.metrics.frame_rate_is_constant,
            "{name} constant"
        );
        assert!(
            (fast.metrics.nominal_fps - oracle.metrics.nominal_fps).abs() < 0.05,
            "{name} nominal_fps: {} vs {}",
            fast.metrics.nominal_fps,
            oracle.metrics.nominal_fps
        );
        assert!(
            (fast.metrics.gop_interval_seconds - oracle.metrics.gop_interval_seconds).abs() < 1e-3,
            "{name} gop: {} vs {}",
            fast.metrics.gop_interval_seconds,
            oracle.metrics.gop_interval_seconds
        );
        assert_eq!(
            fast.metrics.keyframe_timestamps.len(),
            oracle.metrics.keyframe_timestamps.len(),
            "{name} kf count"
        );

        let probed = probe_media(&path).expect("probe_media");
        assert_eq!(probed.is_vfr, oracle.metrics.is_vfr, "{name} probe is_vfr");
        assert!(
            (probed.gop_interval - oracle.metrics.gop_interval_seconds).abs() < 1e-3,
            "{name} probe gop"
        );
    }

    // Verify extract_filmstrip_with_gop matches extract_filmstrip identically.
    let cfr = fixtures.join("testsrc2-256x144-30fps.mp4");
    let probed = probe_media(&cfr).expect("probe cfr");
    let a = extract_filmstrip(&cfr, &[0.0, 0.5, 1.0], 128, 72, None).expect("default filmstrip");
    let b = extract_filmstrip_with_gop(
        &cfr,
        &[0.0, 0.5, 1.0],
        128,
        72,
        None,
        Some(probed.gop_interval),
    )
    .expect("filmstrip with gop");
    assert_eq!(a.len(), b.len());
    for (ta, tb) in a.iter().zip(b.iter()) {
        assert_eq!(ta.png, tb.png);
    }
}

/// Remuxes the video stream of `src` into `dst` using libavformat (`format_name` e.g. `"mp4"`,
/// `"matroska"`, `"mpegts"`), optionally shifting all packet PTS/DTS backwards by `shift_frames`
/// frame durations so MP4 writes an `elst` edit list with `AVINDEX_DISCARD_FRAME` pre-roll samples.
fn remux_fixture(src: &Path, dst: &Path, format_name: &str, shift_frames: i64) {
    let c_src = CString::new(src.to_string_lossy().as_bytes()).unwrap();
    let c_dst = CString::new(dst.to_string_lossy().as_bytes()).unwrap();
    let c_fmt = CString::new(format_name).unwrap();
    unsafe {
        let mut in_fmt: *mut ff::AVFormatContext = ptr::null_mut();
        assert!(
            ff::avformat_open_input(&mut in_fmt, c_src.as_ptr(), ptr::null(), ptr::null_mut()) >= 0
        );
        assert!(ff::avformat_find_stream_info(in_fmt, ptr::null_mut()) >= 0);
        let in_idx = ff::av_find_best_stream(
            in_fmt,
            ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
            -1,
            -1,
            ptr::null_mut(),
            0,
        );
        assert!(in_idx >= 0);
        let in_st = *(*in_fmt).streams.add(in_idx as usize);
        let in_tb = (*in_st).time_base;

        let mut out_fmt: *mut ff::AVFormatContext = ptr::null_mut();
        assert!(
            ff::avformat_alloc_output_context2(
                &mut out_fmt,
                ptr::null(),
                c_fmt.as_ptr(),
                c_dst.as_ptr(),
            ) >= 0
        );
        assert!(!out_fmt.is_null());
        let out_st = ff::avformat_new_stream(out_fmt, ptr::null());
        assert!(!out_st.is_null());
        assert!(ff::avcodec_parameters_copy((*out_st).codecpar, (*in_st).codecpar) >= 0);
        (*(*out_st).codecpar).codec_tag = 0;
        (*out_st).time_base = in_tb;

        assert!(
            ff::avio_open(
                &mut (*out_fmt).pb,
                c_dst.as_ptr(),
                ff::AVIO_FLAG_WRITE as i32
            ) >= 0
        );
        assert!(ff::avformat_write_header(out_fmt, ptr::null_mut()) >= 0);

        let mut pkt = ff::av_packet_alloc();
        assert!(!pkt.is_null());
        let mut shift_ts: Option<i64> = None;
        loop {
            let r = ff::av_read_frame(in_fmt, pkt);
            if r == ff::AVERROR_EOF {
                break;
            }
            assert!(r >= 0);
            if (*pkt).stream_index == in_idx {
                if shift_frames > 0 {
                    let shift = *shift_ts.get_or_insert_with(|| {
                        let dur = if (*pkt).duration > 0 {
                            (*pkt).duration
                        } else {
                            (in_tb.den as i64) / (in_tb.num.max(1) as i64 * 30)
                        };
                        dur * shift_frames
                    });
                    if (*pkt).pts != ff::AV_NOPTS_VALUE {
                        (*pkt).pts -= shift;
                    }
                    if (*pkt).dts != ff::AV_NOPTS_VALUE {
                        (*pkt).dts -= shift;
                    }
                }
                ff::av_packet_rescale_ts(pkt, in_tb, (*out_st).time_base);
                (*pkt).stream_index = 0;
                (*pkt).pos = -1;
                assert!(ff::av_interleaved_write_frame(out_fmt, pkt) >= 0);
            }
            ff::av_packet_unref(pkt);
        }
        ff::av_packet_free(&mut pkt);
        assert!(ff::av_write_trailer(out_fmt) >= 0);
        ff::avio_closep(&mut (*out_fmt).pb);
        ff::avformat_free_context(out_fmt);
        ff::avformat_close_input(&mut in_fmt);
    }
}

fn stream_index_stats(path: &Path) -> (i32, usize, usize) {
    let c_path = CString::new(path.to_string_lossy().as_bytes()).unwrap();
    unsafe {
        let mut fmt: *mut ff::AVFormatContext = ptr::null_mut();
        assert!(
            ff::avformat_open_input(&mut fmt, c_path.as_ptr(), ptr::null(), ptr::null_mut()) >= 0
        );
        assert!(ff::avformat_find_stream_info(fmt, ptr::null_mut()) >= 0);
        let idx = ff::av_find_best_stream(
            fmt,
            ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
            -1,
            -1,
            ptr::null_mut(),
            0,
        );
        assert!(idx >= 0);
        let st = *(*fmt).streams.add(idx as usize);
        let count = ff::avformat_index_get_entries_count(st);
        let mut discarded = 0usize;
        let mut non_keyframes = 0usize;
        for i in 0..count {
            let e = ff::avformat_index_get_entry(st, i);
            if !e.is_null() {
                if ((*e).flags() & ff::AVINDEX_DISCARD_FRAME as i32) != 0 {
                    discarded += 1;
                }
                if ((*e).flags() & ff::AVINDEX_KEYFRAME as i32) == 0 {
                    non_keyframes += 1;
                }
            }
        }
        ff::avformat_close_input(&mut fmt);
        (count, discarded, non_keyframes)
    }
}

#[test]
fn index_and_probe_handle_edit_list_mp4_cues_only_mkv_and_indexless_ts() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4");
    let dir = std::env::temp_dir().join(format!("perf3-containers-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let edit_mp4 = dir.join("editlist-preroll.mp4");
    let cues_mkv = dir.join("cues-only.mkv");
    let indexless_ts = dir.join("indexless.ts");

    remux_fixture(&src, &edit_mp4, "mp4", 5);
    remux_fixture(&src, &cues_mkv, "matroska", 0);
    remux_fixture(&src, &indexless_ts, "mpegts", 0);

    // 1. Edit-list MP4 with AVINDEX_DISCARD_FRAME pre-roll samples must fall back to packet scan
    //    and match the packet-scan oracle exactly (zero timestamp shift drift).
    let (_mp4_cnt, mp4_discarded, _) = stream_index_stats(&edit_mp4);
    assert!(
        mp4_discarded >= 1,
        "edit-list MP4 fixture must carry AVINDEX_DISCARD_FRAME entries"
    );
    let edit_fast = VideoIndex::build(&edit_mp4).expect("edit-list index");
    let edit_oracle = VideoIndex::build_packet_scan(&edit_mp4).expect("edit-list oracle");
    assert_eq!(edit_fast.entries, edit_oracle.entries);
    assert_eq!(edit_fast.keyframes, edit_oracle.keyframes);
    assert_eq!(
        edit_fast.metrics.keyframe_timestamps,
        edit_oracle.metrics.keyframe_timestamps
    );
    let edit_probe = probe_media(&edit_mp4).expect("probe edit-list mp4");
    assert_eq!(
        edit_probe.keyframe_timestamps,
        edit_oracle.metrics.keyframe_timestamps
    );
    assert!(
        (edit_probe.gop_interval - edit_oracle.metrics.gop_interval_seconds).abs() < 1e-4,
        "edit-list probe gop mismatch"
    );

    // 2. Cues-only MKV (keyframe-only index) must fall back to packet scan and report all frames.
    let (_mkv_cnt, _, mkv_non_kf) = stream_index_stats(&cues_mkv);
    assert_eq!(mkv_non_kf, 0, "MKV fixture should have keyframe-only cues");
    let mkv_fast = VideoIndex::build(&cues_mkv).expect("mkv index");
    let mkv_oracle = VideoIndex::build_packet_scan(&cues_mkv).expect("mkv oracle");
    assert_eq!(mkv_fast.entries.len(), 60);
    assert_eq!(mkv_fast.entries, mkv_oracle.entries);
    assert_eq!(mkv_fast.keyframes, mkv_oracle.keyframes);
    assert!(mkv_fast.keyframes.len() >= 2);
    let mkv_probe = probe_media(&cues_mkv).expect("probe mkv");
    assert_eq!((mkv_probe.width, mkv_probe.height), (256, 144));
    assert_eq!(
        mkv_probe.keyframe_timestamps.len(),
        mkv_oracle.keyframes.len()
    );
    assert!(mkv_probe.gop_interval > 0.1);

    // 3. Indexless MPEG-TS must keep bitstream parsing enabled so AV_PKT_FLAG_KEY and all frames
    //    are detected cleanly on fallback.
    let (ts_cnt, _, _) = stream_index_stats(&indexless_ts);
    assert_eq!(ts_cnt, 0, "MPEG-TS fixture should be indexless");
    let ts_fast = VideoIndex::build(&indexless_ts).expect("ts index");
    let ts_oracle = VideoIndex::build_packet_scan(&indexless_ts).expect("ts oracle");
    assert_eq!(ts_fast.entries.len(), 60);
    assert_eq!(ts_fast.entries, ts_oracle.entries);
    assert_eq!(ts_fast.keyframes, ts_oracle.keyframes);
    assert!(
        ts_fast.keyframes.len() >= 2,
        "MPEG-TS fallback must detect keyframes (got {:?})",
        ts_fast.keyframes
    );
    let ts_probe = probe_media(&indexless_ts).expect("probe ts");
    assert_eq!((ts_probe.width, ts_probe.height), (256, 144));
    assert_eq!(
        ts_probe.keyframe_timestamps.len(),
        ts_oracle.keyframes.len()
    );
    assert!(
        ts_probe.gop_interval > 0.1,
        "MPEG-TS probe must report non-zero GOP interval (got {})",
        ts_probe.gop_interval
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "PERF-3.1 probe and filmstrip benchmark; run with --release -- --ignored --nocapture"]
fn perf3_probe_and_filmstrip_bench() {
    let dir = Path::new("/tmp/perf3-bench");
    let cfr_30s = dir.join("cfr_30s_1080p.mp4");
    let cfr_4k = dir.join("cfr_4s_4k.mp4");
    let vfr = dir.join("vfr_6s_720p.mp4");
    let vfr_bf = dir.join("vfr_6s_720p_bframes.mp4");
    let mkv = dir.join("cues_only_5s_720p.mkv");
    let ts = dir.join("indexless_5s_720p.ts");

    for (label, path) in [
        ("cfr_30s_1080p.mp4", &cfr_30s),
        ("cfr_4s_4k.mp4", &cfr_4k),
        ("vfr_6s_720p.mp4", &vfr),
        ("vfr_6s_720p_bframes.mp4", &vfr_bf),
        ("cues_only_5s_720p.mkv", &mkv),
        ("indexless_5s_720p.ts", &ts),
    ] {
        assert!(path.is_file(), "missing bench clip {}", path.display());
        // Warm OS page cache once, then measure 7 runs.
        let p0 = probe_media(path).expect("warmup probe");
        let mut times = Vec::with_capacity(7);
        for _ in 0..7 {
            let t0 = Instant::now();
            let p = probe_media(path).expect("probe");
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(p.width, p0.width);
            assert_eq!(p.height, p0.height);
        }
        let (med, lo, hi) = median(times);
        let idx = VideoIndex::build(path).expect("VideoIndex::build");
        println!(
            "[P3.1 probe] {label}: med={med:.2}ms (min={lo:.2} max={hi:.2}) | dur={:.3}s fps={:.3} ({}/{}) vfr={} min_fps={:.2} max_fps={:.2} gop={:.3}s kf_count={} idx_entries={} kf0={:?} kf_last={:?}",
            p0.duration,
            p0.fps,
            p0.fps_fraction.0,
            p0.fps_fraction.1,
            p0.is_vfr,
            p0.min_fps,
            p0.max_fps,
            p0.gop_interval,
            p0.keyframe_timestamps.len(),
            idx.entries.len(),
            p0.keyframe_timestamps.first(),
            p0.keyframe_timestamps.last(),
        );
    }

    let stamps = [0.0, 5.0, 10.0, 15.0, 20.0, 25.0];
    let _ = extract_filmstrip(&cfr_30s, &stamps, 160, 90, None).expect("warmup filmstrip");
    let mut fs_times = Vec::with_capacity(5);
    for _ in 0..5 {
        let t0 = Instant::now();
        let tiles = extract_filmstrip(&cfr_30s, &stamps, 160, 90, None).expect("filmstrip");
        fs_times.push(t0.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(tiles.len(), stamps.len());
    }
    let (med, lo, hi) = median(fs_times);
    println!(
        "[P3.1 filmstrip] cfr_30s_1080p.mp4 (6 tiles): med={med:.2}ms (min={lo:.2} max={hi:.2})"
    );
}
