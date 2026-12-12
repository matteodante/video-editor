//! Caption interchange for the desktop shell: SRT, WebVTT and ASS files read and written by `editor-core`, a
//! project's transcripts mapped onto its timeline as the cut plays them, and a transcript's pauses.

use editor_core::project::Project;
use editor_core::subtitle::{SubtitleCue, SubtitleFormat, parse_subtitles, write_subtitles};
use editor_core::transcript::{CueOptions, SourceRange, Transcript, timeline_cues};
use napi::bindgen_prelude::*;
use napi_derive::napi;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

fn format_of(format: &str) -> Result<SubtitleFormat> {
    SubtitleFormat::from_extension(format).ok_or_else(|| {
        reason(format!(
            "unknown subtitle format `{format}` (srt, vtt, ass)"
        ))
    })
}

/// One caption, in seconds.
#[napi(object)]
pub struct SubtitleCueJs {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

impl From<SubtitleCue> for SubtitleCueJs {
    fn from(c: SubtitleCue) -> Self {
        Self {
            start: c.start_seconds,
            end: c.end_seconds,
            text: c.text,
        }
    }
}

/// Parses a subtitle file's text; `format` is `srt`, `vtt` or `ass` (a file extension, with or without the dot).
#[napi(js_name = "subtitlesParse")]
pub fn subtitles_parse(text: String, format: String) -> Result<Vec<SubtitleCueJs>> {
    let cues = parse_subtitles(format_of(&format)?, &text).map_err(reason)?;
    Ok(cues.into_iter().map(SubtitleCueJs::from).collect())
}

/// Writes cues as a subtitle file in `format` (`srt`, `vtt` or `ass`), sorted by start time.
#[napi(js_name = "subtitlesWrite")]
pub fn subtitles_write(cues: Vec<SubtitleCueJs>, format: String) -> Result<String> {
    let cues: Vec<SubtitleCue> = cues
        .into_iter()
        .map(|c| SubtitleCue {
            id: None,
            start_seconds: c.start,
            end_seconds: c.end,
            text: c.text,
        })
        .collect();
    Ok(write_subtitles(format_of(&format)?, &cues))
}

/// A media file's transcript JSON (`segments[].words[]`, source seconds).
#[napi(object)]
pub struct MediaTranscriptJs {
    pub media_id: String,
    pub transcript_json: String,
}

/// Every transcript's words as the project's main timeline plays them: cues in timeline seconds, sorted, with the
/// cut parts left out.
#[napi(js_name = "captionsForProject")]
pub fn captions_for_project(
    project_json: String,
    transcripts: Vec<MediaTranscriptJs>,
) -> Result<Vec<SubtitleCueJs>> {
    let project = Project::parse(&project_json).map_err(|e| reason(e.0))?;
    let mut cues = Vec::new();
    for t in transcripts {
        let transcript: Transcript = serde_json::from_str(&t.transcript_json)
            .map_err(|e| reason(format!("transcript of {}: {e}", t.media_id)))?;
        cues.extend(timeline_cues(
            &project.timeline,
            project.fps,
            &t.media_id,
            &transcript,
            &CueOptions::default(),
        ));
    }
    cues.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
    Ok(cues.into_iter().map(SubtitleCueJs::from).collect())
}

/// A span of source media time in seconds.
#[napi(object)]
pub struct SourceSpanJs {
    pub start: f64,
    pub end: f64,
}

/// A transcript's pauses of at least `min_gap` seconds, as `Transcript::pauses` finds them: the quiet part of each
/// gap between words (all of it when the transcript has no measured silences), and before the first and after the
/// last word inside `window`, the source span a clip plays, when given. Source seconds.
#[napi(js_name = "transcriptPauses")]
pub fn transcript_pauses(
    transcript_json: String,
    min_gap: f64,
    window: Option<SourceSpanJs>,
) -> Result<Vec<SourceSpanJs>> {
    let transcript: Transcript = serde_json::from_str(&transcript_json).map_err(reason)?;
    let window = window.map(|w| SourceRange {
        start: w.start,
        end: w.end,
    });
    Ok(transcript
        .pauses(min_gap, window)
        .into_iter()
        .map(|r| SourceSpanJs {
            start: r.start,
            end: r.end,
        })
        .collect())
}
