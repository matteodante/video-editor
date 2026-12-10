//! Reverse audio bench: how much faster than real time the reverse chunks mix, per speed and chunk size.
//!
//! `cargo run --release -p editor-engine --example reverse_audio_bench -- <media-with-audio> [out.json]`
//!
//! One sample renders 10 s of reverse output from the middle of the file, unpaced, through the forward mixer (one
//! backward decoder seek per chunk). The figure is output seconds per wall second: above 1 keeps real time, and the
//! margin is what the reverse thread has left to stay its three chunks ahead.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::time::Rate;
use editor_engine::audio_mixer::AudioMixer;
use editor_engine::reverse_audio::{
    CROSSFADE_FRAMES, PREROLL_FRAMES, REVERSE_SPEEDS, ReverseChunks,
};
use editor_engine::viewer::MediaViewerSpec;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const OUTPUT_SECONDS: f64 = 10.0;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = PathBuf::from(args.first().expect("media"));
    let out = args.get(1).map(PathBuf::from);
    let probe = editor_media::probe::probe_media(&path).expect("probe");
    assert!(probe.audio_codec.is_some(), "the media has no audio");
    let spec = MediaViewerSpec {
        media_id: "m".into(),
        path: path.clone(),
        frames: (probe.duration * 30.0).floor() as usize,
        rate: Rate::new(30, 1),
        size: (64, 64),
        has_audio: true,
        render_size: (64, 64),
    };
    let plan = Arc::new(spec.project().expect("project").audio().expect("plan"));
    let files = spec.files();
    let origin = (probe.duration * 0.6 * 48_000.0) as u64;
    let target = (OUTPUT_SECONDS * 48_000.0) as usize;
    let mut rows = Vec::new();
    for chunk in [1024_usize, 2048, 4096, 8192] {
        for speed in REVERSE_SPEEDS {
            let mut samples = Vec::new();
            for _ in 0..3 {
                let mut mixer = AudioMixer::new(plan.clone(), files.clone());
                let mut chunks =
                    ReverseChunks::new(origin, speed, chunk, CROSSFADE_FRAMES, PREROLL_FRAMES);
                let mut buf = Vec::with_capacity(target * 2 + chunk * 2);
                let started = Instant::now();
                while buf.len() / 2 < target && chunks.next_chunk(&mut mixer, &mut buf) {}
                let wall = started.elapsed().as_secs_f64();
                samples.push((buf.len() / 2) as f64 / 48_000.0 / wall);
            }
            samples.sort_by(f64::total_cmp);
            let worst_chunk_ms = {
                let mut mixer = AudioMixer::new(plan.clone(), files.clone());
                let mut chunks =
                    ReverseChunks::new(origin, speed, chunk, CROSSFADE_FRAMES, PREROLL_FRAMES);
                let mut buf = Vec::new();
                let mut worst = 0.0_f64;
                for _ in 0..40 {
                    let t = Instant::now();
                    if !chunks.next_chunk(&mut mixer, &mut buf) {
                        break;
                    }
                    worst = worst.max(t.elapsed().as_secs_f64() * 1000.0);
                }
                worst
            };
            let row = serde_json::json!({
                "chunkFrames": chunk,
                "speed": speed,
                "realtimeRatio": samples,
                "medianRealtimeRatio": samples[1],
                "chunkMs": chunk as f64 / 48.0,
                "worstChunkRenderMs": worst_chunk_ms,
            });
            eprintln!("{row}");
            rows.push(row);
        }
    }
    let report = serde_json::json!({
        "method": {
            "sample": "10 s of reverse output from 60% into the file, unpaced, through AudioMixer; ratio = output seconds / wall seconds; 3 samples per cell",
            "worstChunkRenderMs": "slowest of 40 consecutive chunk renders; must stay well under chunkMs to keep three chunks queued",
            "media": {"audioCodec": probe.audio_codec, "sampleRate": probe.audio_sample_rate, "channels": probe.audio_channels, "durationS": probe.duration},
            "crossfadeFrames": CROSSFADE_FRAMES, "prerollFrames": PREROLL_FRAMES,
        },
        "rows": rows,
    });
    let text = serde_json::to_string_pretty(&report).expect("json");
    match out {
        Some(p) => std::fs::write(p, text).expect("write"),
        None => println!("{text}"),
    }
}
