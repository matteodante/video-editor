//! `editor transcribe` (local Whisper, model already installed) and `editor captions` (a transcript's words as the
//! timeline plays them, written as SRT, WebVTT or ASS), plus `editor subtitles` (convert between the three formats).

use std::path::Path;

use editor_core::project::Project;
use editor_core::subtitle::{SubtitleFormat, parse_subtitles_bytes, write_subtitles};
use editor_core::transcript::{CueOptions, Transcript, timeline_cues};
use editor_engine::ram_cache::MemoryBudget;
use editor_engine::transcript::{
    TranscribeError, TranscriptionRequest, VisionError, find_manifest, transcribe_file,
};

pub fn transcribe(
    media: &Path,
    models: &Path,
    runtime: &Path,
    model: &str,
    language: Option<String>,
    allow_over_budget: bool,
    out: &Path,
) -> Result<(), String> {
    let model = find_manifest(model).ok_or_else(|| format!("unknown model `{model}`"))?;
    let req = TranscriptionRequest {
        media: media.to_path_buf(),
        model,
        models_root: models.to_path_buf(),
        runtime: runtime.to_path_buf(),
        language,
        allow_over_budget,
    };
    let transcript = transcribe_file(&req, &MemoryBudget::for_this_host(), &mut |_, _| true)
        .map_err(|e| match e {
            TranscribeError::Vision(VisionError::OverBudget { .. }) => {
                format!("{e} (pass --allow-over-budget to transcribe anyway)")
            }
            e => e.to_string(),
        })?;
    let json = serde_json::to_string_pretty(&transcript).map_err(|e| e.to_string())?;
    std::fs::write(out, json).map_err(|e| format!("{}: {e}", out.display()))?;
    let words: usize = transcript.segments.iter().map(|s| s.words.len()).sum();
    println!(
        "{{\"segments\":{},\"words\":{words},\"out\":{}}}",
        transcript.segments.len(),
        serde_json::to_string(&out.to_string_lossy()).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn format_for(path: &Path, explicit: Option<&str>) -> Result<SubtitleFormat, String> {
    let ext = explicit
        .map(str::to_owned)
        .or_else(|| path.extension().map(|e| e.to_string_lossy().into_owned()))
        .unwrap_or_default();
    SubtitleFormat::from_extension(&ext)
        .ok_or_else(|| format!("unknown subtitle format `{ext}` (srt, vtt, ass)"))
}

pub fn captions(
    project: &Path,
    media_id: &str,
    transcript: &Path,
    format: Option<&str>,
    out: &Path,
) -> Result<(), String> {
    let json =
        std::fs::read_to_string(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let project = Project::parse(&json).map_err(|e| e.0)?;
    let raw = std::fs::read_to_string(transcript)
        .map_err(|e| format!("{}: {e}", transcript.display()))?;
    let transcript: Transcript =
        serde_json::from_str(&raw).map_err(|e| format!("transcript: {e}"))?;
    let cues = timeline_cues(
        &project.timeline,
        project.fps,
        media_id,
        &transcript,
        &CueOptions::default(),
    );
    let format = format_for(out, format)?;
    std::fs::write(out, write_subtitles(format, &cues))
        .map_err(|e| format!("{}: {e}", out.display()))?;
    println!("{{\"cues\":{}}}", cues.len());
    Ok(())
}

pub fn convert(input: &Path, out: &Path, format: Option<&str>) -> Result<(), String> {
    let bytes = std::fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let cues =
        parse_subtitles_bytes(format_for(input, None)?, &bytes).map_err(|e| e.to_string())?;
    std::fs::write(out, write_subtitles(format_for(out, format)?, &cues))
        .map_err(|e| format!("{}: {e}", out.display()))?;
    println!("{{\"cues\":{}}}", cues.len());
    Ok(())
}
