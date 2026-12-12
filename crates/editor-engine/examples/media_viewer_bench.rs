//! Media viewer bench: Source Monitor open time and 2-up trim seek throughput on real clips.
//!
//! `cargo run --release -p editor-engine --example media_viewer_bench -- <clip-a> <clip-b> [out.json]`
//!
//! One open sample is the time from the open request (presenter creation included) to the first frame delivered to
//! the presenter after a seek to the clip's first frame. One 2-up sample is a paced run of 16.7 ms ticks in which
//! both viewers seek one frame (forward or backward); its figure is the frames each stream delivered per second.
//! Slots are released as soon as a frame arrives, so the 2-up figures are an upper bound for the app.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::time::Rate;
use editor_engine::api::EngineApi;
use editor_engine::playback::{Delivered, Playback};
use editor_engine::ram_cache::RamPreviewState;
use editor_engine::schedule::Request;
use editor_engine::viewer::MediaViewerSpec;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::device::Gpu;
use editor_gpu::viewport::{SharedFrame, SharedTexturePresenter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const RING: usize = 4;
const TICK: Duration = Duration::from_micros(16_667);
const SWEEP_TICKS: usize = 180;

type Arrivals = Arc<Mutex<Vec<(Instant, usize, u64)>>>;

struct Viewer {
    playback: Arc<Playback<SharedTexturePresenter>>,
    arrivals: Arrivals,
    stop: Arc<AtomicBool>,
    releaser: Option<std::thread::JoinHandle<()>>,
    ready_ms: f64,
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.releaser.take() {
            let _ = t.join();
        }
    }
}

fn spec_of(path: &Path, render: (u32, u32)) -> MediaViewerSpec {
    let probe = editor_media::probe::probe_media(path).expect("probe");
    let (num, den) = probe.fps_fraction;
    let frames = (probe.duration * f64::from(num) / f64::from(den)).floor() as usize;
    MediaViewerSpec {
        media_id: "m".into(),
        path: path.to_path_buf(),
        frames,
        rate: Rate::new(i64::from(num), i64::from(den)),
        size: (probe.width, probe.height),
        has_audio: probe.audio_codec.is_some(),
        render_size: render,
    }
}

fn open(gpu: &Gpu, spec: &MediaViewerSpec) -> Viewer {
    let started = Instant::now();
    let presenter = SharedTexturePresenter::new(
        &gpu.device,
        spec.render_size(),
        wgpu::TextureFormat::Bgra8Unorm,
        RING,
    )
    .expect("presenter");
    let (tx, rx) = mpsc::channel::<Delivered<SharedFrame>>();
    let playback = EngineApi::spawn_media_viewer(
        gpu.clone(),
        spec,
        presenter,
        Arc::new(ColorSpaceRegistry::with_defaults()),
        None,
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("viewer");
    let ready_ms = started.elapsed().as_secs_f64() * 1000.0;
    let playback = Arc::new(playback);
    let arrivals: Arrivals = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let releaser = {
        let playback = playback.clone();
        let arrivals = arrivals.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                if let Ok(d) = rx.recv_timeout(Duration::from_millis(5)) {
                    arrivals
                        .lock()
                        .unwrap()
                        .push((Instant::now(), d.n, d.request));
                    playback.release(d.frame.slot, d.frame.generation);
                }
            }
        })
    };
    Viewer {
        playback,
        arrivals,
        stop,
        releaser: Some(releaser),
        ready_ms,
    }
}

fn first_frame_ms(gpu: &Gpu, spec: &MediaViewerSpec, at: usize) -> (f64, f64, Viewer) {
    let started = Instant::now();
    let viewer = open(gpu, spec);
    viewer.playback.request(Request::Seek(at)).expect("seek");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if viewer.arrivals.lock().unwrap().iter().any(|a| a.1 == at) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no first frame: {:?}",
            viewer.playback.failure()
        );
        std::thread::sleep(Duration::from_micros(250));
    }
    let first = viewer.arrivals.lock().unwrap()[0].0;
    let total = first.duration_since(started).as_secs_f64() * 1000.0;
    (viewer.ready_ms, total, viewer)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn wait_warm(viewer: &Viewer) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while viewer.playback.cache_status().ram_preview_state == RamPreviewState::Caching {
        assert!(Instant::now() < deadline, "warm did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[derive(Clone, Copy, Debug)]
enum Warm {
    None,
    Completed,
    DuringSeeks,
}

fn sweep(
    a: &Viewer,
    b: &Viewer,
    a0: usize,
    b0: usize,
    backward: bool,
    warm: Warm,
) -> serde_json::Value {
    let span = SWEEP_TICKS + 8;
    let range = |at: usize| {
        if backward {
            (at.saturating_sub(span), at + 1)
        } else {
            (at, at + span)
        }
    };
    if !matches!(warm, Warm::None) {
        for (v, at) in [(a, a0), (b, b0)] {
            let (from, end) = range(at);
            v.playback
                .request(Request::RamPreview {
                    from,
                    end: Some(end),
                })
                .expect("warm");
        }
        if matches!(warm, Warm::Completed) {
            wait_warm(a);
            wait_warm(b);
        }
    }
    let warmed: Vec<_> = [a, b]
        .iter()
        .map(|v| {
            let st = v.playback.cache_status();
            serde_json::json!({"ranges": st.ranges, "bytes": st.bytes, "maxBytes": st.max_bytes})
        })
        .collect();
    for v in [a, b] {
        v.arrivals.lock().unwrap().clear();
    }
    let started = Instant::now();
    let mut last_req = [0_u64; 2];
    for k in 0..SWEEP_TICKS {
        let tick_at = started + TICK * k as u32;
        if let Some(wait) = tick_at.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        for (i, (v, at)) in [(a, a0), (b, b0)].into_iter().enumerate() {
            let n = if backward { at - k } else { at + k };
            last_req[i] = v.playback.request(Request::Seek(n)).expect("seek");
        }
    }
    let ended = started + TICK * SWEEP_TICKS as u32;
    std::thread::sleep(Duration::from_millis(300));
    let stats = |v: &Viewer| {
        let arrivals = v.arrivals.lock().unwrap().clone();
        let in_window: Vec<_> = arrivals.iter().filter(|a| a.0 <= ended).collect();
        let secs = ended.duration_since(started).as_secs_f64();
        let mut gaps: Vec<f64> = in_window
            .windows(2)
            .map(|w| w[1].0.duration_since(w[0].0).as_secs_f64() * 1000.0)
            .collect();
        gaps.sort_by(f64::total_cmp);
        let p95 = gaps.get(gaps.len() * 95 / 100).copied().unwrap_or(f64::NAN);
        serde_json::json!({
            "framesInWindow": in_window.len(),
            "fps": in_window.len() as f64 / secs,
            "p95GapMs": p95,
            "maxGapMs": gaps.last().copied().unwrap_or(f64::NAN),
            "totalReseeks": v.playback.total_reseeks(),
        })
    };
    serde_json::json!({
        "direction": if backward { "backward" } else { "forward" },
        "warm": format!("{warm:?}"),
        "cacheBeforeSweep": warmed,
        "a": stats(a),
        "b": stats(b),
    })
}

fn gop_seconds(path: &Path) -> f64 {
    editor_media::probe::probe_media(path)
        .map(|p| p.gop_interval)
        .unwrap_or(f64::NAN)
}

fn open_samples(gpu: &Gpu, spec: &MediaViewerSpec, at: &[usize]) -> serde_json::Value {
    let mut ready = Vec::new();
    let mut first = Vec::new();
    for &n in at {
        let (r, f, v) = first_frame_ms(gpu, spec, n);
        drop(v);
        ready.push(r);
        first.push(f);
    }
    serde_json::json!({
        "frames": at, "readyMs": ready, "firstFrameMs": first,
        "medianFirstFrameMs": median(first.clone()),
        "maxFirstFrameMs": first.iter().copied().fold(f64::MIN, f64::max),
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let clip_a = PathBuf::from(args.first().expect("clip a"));
    let clip_b = PathBuf::from(args.get(1).expect("clip b"));
    let out = args.get(2).map(PathBuf::from);
    let sweeps_on = std::env::var_os("VIEWER_BENCH_NO_SWEEPS").is_none();
    let gpu = Gpu::shared(false).expect("gpu");
    let color_spaces = Arc::new(ColorSpaceRegistry::with_defaults());
    let monitor = spec_of(&clip_a, (1920, 1440));
    let trim_a = spec_of(&clip_a, (960, 720));
    let trim_b = spec_of(&clip_b, (960, 720));
    let program_spec = spec_of(&clip_b, (1920, 1440));
    eprintln!(
        "clip a: {}x{} {}/{} {} frames audio={} gop={:.3}s; clip b gop={:.3}s",
        monitor.size.0,
        monitor.size.1,
        monitor.rate.num,
        monitor.rate.den,
        monitor.frames,
        monitor.has_audio,
        gop_seconds(&clip_a),
        gop_seconds(&clip_b),
    );

    // As the app: the addon prewarms one kit set at load, then the program playback takes it.
    let prewarm_started = Instant::now();
    editor_engine::playback::prewarm_project_kits(&gpu, color_spaces).expect("prewarm");
    let prewarm_ms = prewarm_started.elapsed().as_secs_f64() * 1000.0;
    let (program_ready, program_first, program) = first_frame_ms(&gpu, &program_spec, 0);
    eprintln!(
        "prewarm {prewarm_ms:.1} ms; program ready {program_ready:.1} first {program_first:.1}"
    );

    let (cold_ready, cold_first, cold) = first_frame_ms(&gpu, &monitor, 0);
    drop(cold);
    eprintln!("first viewer in process: ready {cold_ready:.1} ms, first frame {cold_first:.1} ms");

    let warm_frame0 = open_samples(&gpu, &monitor, &[0, 0, 0, 0, 0]);
    eprintln!("warm frame 0: {warm_frame0}");
    let mids: Vec<usize> = (1..=5).map(|k| monitor.frames * k / 6 + 17).collect();
    let warm_mid = open_samples(&gpu, &monitor, &mids);
    eprintln!("warm mid-clip: {warm_mid}");

    let (trim_in_ready, trim_in_first, trim_in) = first_frame_ms(&gpu, &trim_a, trim_a.frames / 2);
    let (trim_out_ready, trim_out_first, trim_out) =
        first_frame_ms(&gpu, &trim_b, trim_b.frames / 3);
    eprintln!(
        "trim pair next to the program: in {trim_in_ready:.1}/{trim_in_first:.1} out {trim_out_ready:.1}/{trim_out_first:.1}"
    );
    drop((trim_in, trim_out));

    let mut sweeps = Vec::new();
    if sweeps_on {
        let a = open(&gpu, &trim_a);
        let b = open(&gpu, &trim_b);
        let span = SWEEP_TICKS + 8;
        let configs = [
            (false, Warm::None),
            (true, Warm::None),
            (false, Warm::Completed),
            (true, Warm::Completed),
            (false, Warm::DuringSeeks),
            (true, Warm::DuringSeeks),
        ];
        let start_at = |frames: usize, idx: usize, backward: bool| -> usize {
            let min_start = if backward { span } else { 0 };
            let max_start = if backward {
                frames.saturating_sub(1)
            } else {
                frames.saturating_sub(span + 1)
            };
            if max_start <= min_start {
                return min_start.min(frames.saturating_sub(1));
            }
            let usable = max_start - min_start;
            min_start + (usable * (idx + 1)) / (configs.len() + 1)
        };
        for (idx, (backward, warm)) in configs.into_iter().enumerate() {
            let a0 = start_at(trim_a.frames, idx, backward);
            let b0 = start_at(trim_b.frames, idx, backward);
            let s = sweep(&a, &b, a0, b0, backward, warm);
            eprintln!("{s}");
            sweeps.push(s);
        }
        drop((a, b));
    }
    drop(program);

    let report = serde_json::json!({
        "method": {
            "openSample": "open request (presenter creation included) to the first frame delivered after one Seek; the addon's kit prewarm ran and a program playback on another clip holds the parked kits, as in the app",
            "sweepSample": "180 paced ticks of 16.7 ms; each tick both viewers seek one frame; fps = frames delivered per stream per second inside the window; slots released on arrival (upper bound); a program playback stays open",
            "render": {"monitor": monitor.render_size(), "trim": trim_a.render_size()},
            "source": {"width": monitor.size.0, "height": monitor.size.1, "rateNum": monitor.rate.num, "rateDen": monitor.rate.den, "frames": monitor.frames, "gopSecondsA": gop_seconds(&clip_a), "gopSecondsB": gop_seconds(&clip_b)},
        },
        "prewarmMs": prewarm_ms,
        "program": {"readyMs": program_ready, "firstFrameMs": program_first},
        "open": {
            "firstViewerInProcess": {"frame": 0, "readyMs": cold_ready, "firstFrameMs": cold_first},
            "warmFrame0": warm_frame0,
            "warmMidClip": warm_mid,
            "trimPair": {"in": {"readyMs": trim_in_ready, "firstFrameMs": trim_in_first}, "out": {"readyMs": trim_out_ready, "firstFrameMs": trim_out_first}},
        },
        "sweeps": sweeps,
    });
    let text = serde_json::to_string_pretty(&report).expect("json");
    match out {
        Some(path) => std::fs::write(path, text).expect("write report"),
        None => println!("{text}"),
    }
}
