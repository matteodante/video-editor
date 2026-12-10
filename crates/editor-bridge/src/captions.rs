//! Caption interchange for the desktop shell: SRT, WebVTT and ASS files read and written by `editor-core`, and a
//! project's transcripts mapped onto its timeline as the cut plays them.

use editor_core::project::Project;
use editor_core::subtitle::{SubtitleCue, SubtitleFormat, parse_subtitles, write_subtitles};
use editor_core::transcript::{CueOptions, Transcript, timeline_cues};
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
