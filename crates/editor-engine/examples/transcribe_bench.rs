//! One cold transcription sample for the local speech-to-text perf gate.
//!
//! `transcribe_bench --media <file> --models <root> --runtime <libonnxruntime> [--seconds N] [--language en]
//! [--out transcript.json] [--arena on|off] [--mem-pattern on|off] [--prepack on|off]` prints one JSON line: load,
//! decode and transcribe wall times, real-time factor, the sessions' memory settings, and the inference ceiling of
//! this host's `MemoryBudget`. Run it under `/usr/bin/time -l` for peak memory.

use std::path::PathBuf;
use std::time::Instant;

use editor_engine::ram_cache::MemoryBudget;
use editor_engine::transcript::{
    SessionMemory, TranscriptionRequest, WHISPER_BASE, decode_speech, load_model_with, to_core,
};
use editor_vision::provider::{TranscribeOptions, TranscriptProvider};

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

/// `--name on|off`, or `default` when the flag is absent.
fn switch(name: &str, default: bool) -> Result<bool, String> {
    match arg(name).as_deref() {
        None => Ok(default),
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(other) => Err(format!("{name} wants on or off, got {other:?}")),
    }
}

fn host_ram_bytes() -> Option<u64> {
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let media = PathBuf::from(arg("--media").ok_or("--media <file>")?);
    let req = TranscriptionRequest {
        media: media.clone(),
        model: &WHISPER_BASE,
        models_root: PathBuf::from(arg("--models").ok_or("--models <root>")?),
        runtime: PathBuf::from(arg("--runtime").ok_or("--runtime <dylib>")?),
        language: arg("--language"),
    };
    let budget = MemoryBudget::for_host_bytes(host_ram_bytes(), None);

    let defaults = SessionMemory::default();
    let memory = SessionMemory {
        arena: switch("--arena", defaults.arena)?,
        memory_pattern: switch("--mem-pattern", defaults.memory_pattern)?,
        prepacking: switch("--prepack", defaults.prepacking)?,
        full_optimization: switch("--level3", defaults.full_optimization)?,
        intra_threads: arg("--threads").map(|t| t.parse()).transpose()?,
    };
    let mut model = load_model_with(&req, &budget, memory)?;
    let t_loaded = t0.elapsed().as_secs_f64();

    let mut samples = decode_speech(&media)?;
    if let Some(s) = arg("--seconds") {
        let keep = (s.parse::<f64>()? * 16_000.0) as usize;
        samples.truncate(keep);
    }
    let audio_seconds = samples.len() as f64 / 16_000.0;
    let t_decoded = t0.elapsed().as_secs_f64();

    let options = TranscribeOptions {
        language: req.language.clone(),
    };
    let speech = model.transcribe(&samples, &options, &mut |_| true)?;
    let total = t0.elapsed().as_secs_f64();
    let transcript = to_core(speech);
    let words: usize = transcript.segments.iter().map(|s| s.words.len()).sum();

    if let Some(out) = arg("--out") {
        std::fs::write(out, serde_json::to_string_pretty(&transcript)?)?;
    }
    let first = transcript
        .segments
        .first()
        .map(|s| s.text.clone())
        .unwrap_or_default();
    println!(
        "{}",
        serde_json::json!({
            "audio_seconds": audio_seconds,
            "load_s": t_loaded,
            "decode_s": t_decoded - t_loaded,
            "transcribe_s": total - t_decoded,
            "total_s": total,
            "realtime_factor": audio_seconds / total,
            "segments": transcript.segments.len(),
            "words": words,
            "language": transcript.language,
            "inference_budget_bytes": budget.inference_bytes,
            "model_resident_estimate_bytes": WHISPER_BASE.resident_bytes(),
            "first_segment": first,
            "arena": memory.arena,
            "memory_pattern": memory.memory_pattern,
            "prepacking": memory.prepacking,
        })
    );
    Ok(())
}
