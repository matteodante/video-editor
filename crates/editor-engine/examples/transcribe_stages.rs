//! Memory diagnosis for local transcription: loads Whisper base, then decodes the first 30 s window of `--media` in
//! stages (encoder, first decoder pass, greedy loop) and prints the process's physical footprint and its peak after
//! each stage. Takes the same `--arena`, `--mem-pattern` and `--prepack` switches as `transcribe_bench`.

use std::path::PathBuf;

use editor_engine::ram_cache::MemoryBudget;
use editor_engine::transcript::{
    SessionMemory, TranscriptionRequest, WHISPER_BASE, decode_speech, load_model_with,
};

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn switch(name: &str, default: bool) -> Result<bool, String> {
    match arg(name).as_deref() {
        None => Ok(default),
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(other) => Err(format!("{name} wants on or off, got {other:?}")),
    }
}

/// Current and lifetime-peak physical footprint of this process, in bytes.
#[cfg(target_os = "macos")]
fn footprint() -> (u64, u64) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: proc_pid_rusage fills a rusage_info_v4 for RUSAGE_INFO_V4; the buffer is sized for it.
    let rc = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as i32,
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast(),
        )
    };
    if rc != 0 {
        return (0, 0);
    }
    // SAFETY: rc == 0 means the kernel wrote the whole struct.
    let info = unsafe { info.assume_init() };
    (info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint)
}

#[cfg(not(target_os = "macos"))]
fn footprint() -> (u64, u64) {
    (0, 0)
}

fn report(stage: &str, detail: &str) {
    let (now, peak) = footprint();
    println!(
        "{stage:<20} footprint {:>7.1} MB  peak {:>7.1} MB  {detail}",
        now as f64 / 1e6,
        peak as f64 / 1e6
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let media = PathBuf::from(arg("--media").ok_or("--media <file>")?);
    let req = TranscriptionRequest {
        media: media.clone(),
        model: &WHISPER_BASE,
        models_root: PathBuf::from(arg("--models").ok_or("--models <root>")?),
        runtime: PathBuf::from(arg("--runtime").ok_or("--runtime <dylib>")?),
        language: Some("en".into()),
    };
    let defaults = SessionMemory::default();
    let memory = SessionMemory {
        arena: switch("--arena", defaults.arena)?,
        memory_pattern: switch("--mem-pattern", defaults.memory_pattern)?,
        prepacking: switch("--prepack", defaults.prepacking)?,
        full_optimization: switch("--level3", defaults.full_optimization)?,
        intra_threads: arg("--threads").map(|t| t.parse()).transpose()?,
    };
    report("start", &format!("{memory:?}"));
    let samples = decode_speech(&media)?;
    report("audio decoded", &format!("{} samples", samples.len()));
    let mut model = load_model_with(&req, &MemoryBudget::default(), memory)?;
    report(
        "sessions created",
        &format!(
            "intra-op threads {} per session",
            memory
                .intra_threads
                .unwrap_or_else(editor_vision::runtime::default_intra_threads)
        ),
    );
    // `--hold <s>` pauses after the second encoder run so `vmmap` can classify the resident memory.
    let hold: u64 = arg("--hold").map(|s| s.parse()).transpose()?.unwrap_or(0);
    model.stage_first_window(&samples, "en", &mut |stage, detail| {
        report(stage, &detail);
        if stage == "encoder again" && hold > 0 {
            std::thread::sleep(std::time::Duration::from_secs(hold));
        }
    })?;
    Ok(())
}
