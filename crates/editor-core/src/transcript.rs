//! A media file's transcript and its projection onto a timeline.
//!
//! Word and segment times are seconds of SOURCE MEDIA time, so a transcript stays valid however the clips
//! that play the media are cut, moved or retimed. [`timeline_cues`] maps the words through the items that
//! play the media at the moment of the call, so captions follow every cut.

use std::collections::HashSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::project::{Content, Layer, Timeline};
use crate::subtitle::SubtitleCue;

/// Same JSON shape as the editor's `MediaTranscript` (`segments[].words[]`); other fields are ignored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub segments: Vec<TranscriptSegment>,
    /// Stretches where the audio is quiet, measured on the audio when it was transcribed. `None` for a transcript
    /// from a tool that did not measure them; [`Transcript::pauses`] then falls back to the gaps between words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silences: Option<Vec<SourceRange>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSegment {
    pub text: String,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub words: Vec<TranscriptWord>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

/// A span of source media time in seconds, `start <= end`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceRange {
    pub start: f64,
    pub end: f64,
}

impl Transcript {
    /// Every word in order. A segment without word timings counts as one word spanning the segment.
    pub fn words(&self) -> Vec<TranscriptWord> {
        let mut out = Vec::new();
        for seg in &self.segments {
            if seg.words.is_empty() {
                if !seg.text.trim().is_empty() {
                    out.push(TranscriptWord {
                        text: seg.text.clone(),
                        start: seg.start,
                        end: seg.end,
                        confidence: None,
                    });
                }
            } else {
                out.extend(seg.words.iter().cloned());
            }
        }
        out
    }

    /// Sentences as ranges of indices into [`Transcript::words`], split after a word that ends with
    /// `.`, `?`, `!` or `…` (closing quotes and brackets after the mark are allowed).
    pub fn sentences(&self) -> Vec<Range<usize>> {
        let words = self.words();
        let mut out = Vec::new();
        let mut start = 0;
        for (i, w) in words.iter().enumerate() {
            if ends_sentence(&w.text) {
                out.push(start..i + 1);
                start = i + 1;
            }
        }
        if start < words.len() {
            out.push(start..words.len());
        }
        out
    }

    /// Pauses of at least `min_gap` seconds: gaps between consecutive words, and, when `window` (the source span
    /// a clip plays) is given, before the first and after the last word inside it. When the transcript carries
    /// measured [`Transcript::silences`], a pause is only the part of a gap where the audio is quiet, so a gap the
    /// decoder left in speech it missed is never cut.
    pub fn pauses(&self, min_gap: f64, window: Option<SourceRange>) -> Vec<SourceRange> {
        let gaps = self.word_gaps(window);
        let Some(silences) = &self.silences else {
            return gaps
                .into_iter()
                .filter(|g| g.end - g.start >= min_gap)
                .collect();
        };
        let mut out = Vec::new();
        for gap in gaps {
            for quiet in silences {
                let start = gap.start.max(quiet.start);
                let end = gap.end.min(quiet.end);
                if end - start >= min_gap {
                    out.push(SourceRange { start, end });
                }
            }
        }
        out
    }

    fn word_gaps(&self, window: Option<SourceRange>) -> Vec<SourceRange> {
        let words: Vec<TranscriptWord> = match window {
            Some(w) => self
                .words()
                .into_iter()
                .filter(|x| x.end > w.start && x.start < w.end)
                .collect(),
            None => self.words(),
        };
        let mut out = Vec::new();
        let mut push = |start: f64, end: f64| {
            if end > start {
                out.push(SourceRange { start, end });
            }
        };
        if let Some(w) = window {
            match words.first() {
                Some(first) => push(w.start, first.start),
                None => push(w.start, w.end),
            }
        }
        for pair in words.windows(2) {
            push(pair[0].end, pair[1].start);
        }
        if let (Some(w), Some(last)) = (window, words.last()) {
            push(last.end, w.end);
        }
        out
    }

    /// The source span from the start of word `first` to the end of word `last` (indices into
    /// [`Transcript::words`]).
    pub fn word_span_to_source_range(&self, first: usize, last: usize) -> Option<SourceRange> {
        let words = self.words();
        let (a, b) = (words.get(first)?, words.get(last)?);
        (first <= last).then_some(SourceRange {
            start: a.start,
            end: b.end.max(a.start),
        })
    }
}

fn ends_sentence(text: &str) -> bool {
    let t = text.trim().trim_end_matches([
        '"', '\'', ')', ']', '»', '”', '’', '」', '』', '）', '】', '》', '〉',
    ]);
    t.ends_with(['.', '?', '!', '…', '。', '！', '？', '؟', '۔'])
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c,
        '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
            | '\u{3100}'..='\u{312F}'
            | '\u{31F0}'..='\u{31FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF65}'..='\u{FF9F}'
            | '\u{20000}'..='\u{2FA1F}'
    )
}

fn is_cjk_punctuation(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
}

fn is_trailing_rtl_punctuation(c: char) -> bool {
    matches!(c, '؟' | '۔' | '؛' | '،')
}

fn needs_word_separator(previous: &str, next: &str) -> bool {
    let Some(prev_ch) = previous.trim_end().chars().last() else {
        return false;
    };
    let Some(next_ch) = next.trim_start().chars().next() else {
        return false;
    };
    !(is_cjk_char(prev_ch)
        || is_cjk_char(next_ch)
        || is_cjk_punctuation(prev_ch)
        || is_cjk_punctuation(next_ch)
        || is_trailing_rtl_punctuation(next_ch))
}

fn exact_fps(fps: f64) -> f64 {
    let r = crate::time::to_rate(fps);
    (r.num as f64 / r.den as f64).max(1e-6)
}

/// How one timeline item plays its media: record frames `[from, from + duration)` show source seconds
/// from `source_start`, advancing `speed` source seconds per timeline second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SourceWindow {
    pub from: i64,
    pub duration: i64,
    pub source_start: f64,
    pub speed: f64,
    pub fps: f64,
}

impl SourceWindow {
    pub fn source_end(&self) -> f64 {
        self.source_start + self.duration as f64 / self.fps * self.speed
    }

    pub fn record_seconds(&self, source: f64) -> f64 {
        self.from as f64 / self.fps + (source - self.source_start) / self.speed
    }

    /// The record frames that play any part of `[start, end)`: the first frame rounds down and the end
    /// rounds up, so a cut never keeps a sliver of the range. Clipped to the item; `None` when empty.
    pub fn record_frames(&self, range: SourceRange) -> Option<(i64, i64)> {
        const EPS: f64 = 1e-6;
        let local = |s: f64| (s - self.source_start) * self.fps / self.speed;
        let k0 = (local(range.start) + EPS).floor().max(0.0);
        let k1 = (local(range.end) - EPS).ceil().min(self.duration as f64);
        (k1 > k0).then(|| (self.from + k0 as i64, self.from + k1 as i64))
    }

    /// Timeline seconds minus source seconds over speed: two windows with the same media, speed and
    /// offset play that media in sync.
    pub fn sync_offset(&self) -> f64 {
        self.from as f64 / self.fps - self.source_start / self.speed
    }
}

/// Which media an item plays and how, for video layers and media audio items at a constant forward
/// speed. Reversed and speed-curve clips have no linear mapping and return `None`.
pub(crate) fn media_window<'a>(
    timeline: &'a Timeline,
    item_id: &str,
    fps: f64,
) -> Option<(&'a str, SourceWindow)> {
    if let Some(layer) = timeline.layers.iter().find(|l| l.id == item_id) {
        return video_window(layer, fps);
    }
    let a = timeline.audio.iter().find(|a| a.id == item_id)?;
    if a.composition_id.is_some() || a.is_reversed || !forward(a.speed) {
        return None;
    }
    let proj_fps = exact_fps(fps);
    let source_fps = exact_fps(a.source_fps.unwrap_or(fps));
    Some((
        a.media_id.as_str(),
        SourceWindow {
            from: a.from,
            duration: a.duration_in_frames,
            source_start: a.source_start_exact / source_fps,
            speed: a.speed,
            fps: proj_fps,
        },
    ))
}

fn forward(speed: f64) -> bool {
    speed.is_finite() && speed > 0.0
}

fn video_window(layer: &Layer, fps: f64) -> Option<(&str, SourceWindow)> {
    let Content::Video { media_id, clip, .. } = &layer.content else {
        return None;
    };
    let t = &clip.timing;
    let speed = t.speed.unwrap_or(1.0);
    if t.reversed || t.speed_curve.is_some() || !forward(speed) {
        return None;
    }
    let proj_fps = exact_fps(fps);
    let source_fps = exact_fps(clip.source_fps.unwrap_or(fps));
    let at_clip_from = t.source_start.unwrap_or(0.0).max(0.0) / source_fps;
    let source_start = at_clip_from + (layer.from - clip.from) as f64 / proj_fps * speed;
    Some((
        media_id.as_str(),
        SourceWindow {
            from: layer.from,
            duration: layer.duration_in_frames,
            source_start,
            speed,
            fps: proj_fps,
        },
    ))
}

/// How [`timeline_cues`] groups words into cues.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CueOptions {
    pub max_chars: usize,
    pub max_seconds: f64,
}

impl Default for CueOptions {
    fn default() -> Self {
        Self {
            max_chars: 42,
            max_seconds: 6.0,
        }
    }
}

/// Captions for `media_id` as the timeline plays it now. Each word whose midpoint falls inside an item's
/// source window is placed at that item's record time; words a cut removed disappear and later words move
/// with the ripple. Video layers are used when any plays the media (their linked audio would repeat the
/// same words), audio items otherwise. A cue breaks after a sentence, before `max_chars` or `max_seconds`
/// is exceeded, and at every item boundary (a cut).
pub fn timeline_cues(
    timeline: &Timeline,
    fps: f64,
    media_id: &str,
    transcript: &Transcript,
    options: &CueOptions,
) -> Vec<SubtitleCue> {
    let proj_fps = exact_fps(fps);
    let any_solo = timeline.tracks.iter().any(|t| t.solo);
    let track_audible = |track_id: &str| {
        timeline
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .is_none_or(|t| !t.muted && (!any_solo || t.solo))
    };

    let mut raw_windows: Vec<SourceWindow> = Vec::new();
    for layer in &timeline.layers {
        let Content::Video { embedded_audio, .. } = &layer.content else {
            continue;
        };
        if embedded_audio.muted || !track_audible(&layer.track_id) {
            continue;
        }
        if let Some((m, w)) = video_window(layer, fps)
            && m == media_id
        {
            raw_windows.push(w);
        }
    }
    for audio in &timeline.audio {
        if !track_audible(&audio.track_id) {
            continue;
        }
        if let Some((m, w)) = media_window(timeline, &audio.id, fps)
            && m == media_id
        {
            raw_windows.push(w);
        }
    }
    // Merge overlapping or contiguous synced windows (e.g. a video clip and its L/J-cut audio)
    // so duplicated spans don't repeat words or inject spurious cue breaks at the video cut edge.
    raw_windows.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.source_start.total_cmp(&b.source_start))
    });
    let mut windows: Vec<SourceWindow> = Vec::with_capacity(raw_windows.len());
    for w in raw_windows {
        let merged = windows.iter_mut().find(|existing| {
            let ex_end = existing.from.saturating_add(existing.duration);
            let w_end = w.from.saturating_add(w.duration);
            (existing.speed - w.speed).abs() < 1e-9
                && (existing.sync_offset() - w.sync_offset()).abs() < 0.5 / proj_fps
                && w.from <= ex_end
                && w_end >= existing.from
        });
        if let Some(existing) = merged {
            let new_from = existing.from.min(w.from);
            let new_end = existing
                .from
                .saturating_add(existing.duration)
                .max(w.from.saturating_add(w.duration));
            if w.from < existing.from {
                existing.source_start = w.source_start;
            }
            existing.from = new_from;
            existing.duration = new_end.saturating_sub(new_from);
        } else {
            windows.push(w);
        }
    }

    struct Placed {
        start: f64,
        end: f64,
        window: usize,
        word: usize,
    }
    let words = transcript.words();
    let mut seen: HashSet<(usize, i64, i64)> = HashSet::new();
    let mut placed = Vec::new();
    for (wi, w) in windows.iter().enumerate() {
        let (lo, hi) = (w.source_start, w.source_end());
        let window_end = (w.from + w.duration) as f64 / proj_fps;
        for (i, word) in words.iter().enumerate() {
            let mid = 0.5 * (word.start + word.end);
            if mid < lo || mid >= hi {
                continue;
            }
            let start = w.record_seconds(word.start.max(lo));
            let end = w
                .record_seconds(word.end.min(hi))
                .min(window_end)
                .max(start);
            let start_frame = (start * proj_fps).round() as i64;
            let end_frame = (end * proj_fps).round() as i64;
            if seen.insert((i, start_frame, end_frame)) {
                placed.push(Placed {
                    start,
                    end,
                    window: wi,
                    word: i,
                });
            }
        }
    }
    placed.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.word.cmp(&b.word)));

    let mut cues: Vec<SubtitleCue> = Vec::new();
    let mut prev: Option<&Placed> = None;
    for p in &placed {
        let text = words[p.word].text.trim();
        if text.is_empty() {
            continue;
        }
        let sep = match (prev, cues.last()) {
            (Some(_), Some(cue)) => usize::from(needs_word_separator(&cue.text, text)),
            _ => 0,
        };
        let extend = match (prev, cues.last()) {
            (Some(q), Some(cue)) => {
                q.window == p.window
                    && !ends_sentence(&words[q.word].text)
                    && cue.text.chars().count() + sep + text.chars().count() <= options.max_chars
                    && p.end - cue.start_seconds <= options.max_seconds
            }
            _ => false,
        };
        match cues.last_mut() {
            Some(cue) if extend => {
                if sep > 0 {
                    cue.text.push(' ');
                }
                cue.text.push_str(text);
                cue.end_seconds = cue.end_seconds.max(p.end);
            }
            _ => cues.push(SubtitleCue {
                id: None,
                start_seconds: p.start,
                end_seconds: p.end,
                text: text.to_owned(),
            }),
        }
        prev = Some(p);
    }
    cues
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn word(text: &str, start: f64, end: f64) -> TranscriptWord {
        TranscriptWord {
            text: text.into(),
            start,
            end,
            confidence: None,
        }
    }

    #[test]
    fn parses_the_editor_transcript_json_and_splits_sentences_and_pauses() {
        let t: Transcript = serde_json::from_str(
            r#"{ "id": "t1", "mediaId": "m", "model": "whisper-base", "quantization": "fp32",
                 "text": "Hi there. Go!", "createdAt": 0, "updatedAt": 0, "language": "en",
                 "segments": [
                   { "text": "Hi there.", "start": 0.5, "end": 1.2, "words": [
                       { "text": " Hi", "start": 0.5, "end": 0.8 },
                       { "text": " there.", "start": 0.8, "end": 1.2, "confidence": 0.9 } ] },
                   { "text": " Go!", "start": 2.0, "end": 2.4 } ] }"#,
        )
        .unwrap();
        assert_eq!(t.language.as_deref(), Some("en"));
        assert_eq!(t.words().len(), 3);
        assert_eq!(t.sentences(), vec![0..2, 2..3]);
        assert_eq!(
            t.pauses(
                0.5,
                Some(SourceRange {
                    start: 0.0,
                    end: 3.0
                })
            ),
            vec![
                SourceRange {
                    start: 0.0,
                    end: 0.5
                },
                SourceRange {
                    start: 1.2,
                    end: 2.0
                },
                SourceRange {
                    start: 2.4,
                    end: 3.0
                },
            ]
        );
        assert_eq!(
            t.word_span_to_source_range(0, 1),
            Some(SourceRange {
                start: 0.5,
                end: 1.2
            })
        );
        assert_eq!(t.word_span_to_source_range(2, 1), None);
    }

    #[test]
    fn sentence_marks_survive_closing_quotes() {
        let t = Transcript {
            language: None,
            segments: vec![TranscriptSegment {
                text: String::new(),
                start: 0.0,
                end: 2.0,
                words: vec![
                    word("\"Stop.\"", 0.0, 0.5),
                    word("Wait…", 0.5, 1.0),
                    word("ok", 1.0, 2.0),
                ],
            }],
            silences: None,
        };
        assert_eq!(t.sentences(), vec![0..1, 1..2, 2..3]);
    }

    #[test]
    fn measured_silences_keep_a_gap_in_missed_speech() {
        // The decoder heard words at 0-1 s and 9-10 s only; the audio is quiet just at 1.2-1.9 s and 8.0-8.8 s.
        let mut t = Transcript {
            language: None,
            segments: vec![TranscriptSegment {
                text: String::new(),
                start: 0.0,
                end: 10.0,
                words: vec![word("One.", 0.0, 1.0), word("Two.", 9.0, 10.0)],
            }],
            silences: None,
        };
        let gap = SourceRange {
            start: 1.0,
            end: 9.0,
        };
        assert_eq!(t.pauses(0.5, None), vec![gap]);
        t.silences = Some(vec![
            SourceRange {
                start: 1.2,
                end: 1.9,
            },
            SourceRange {
                start: 4.0,
                end: 4.3,
            },
            SourceRange {
                start: 8.0,
                end: 8.8,
            },
            SourceRange {
                start: 9.5,
                end: 9.9,
            },
        ]);
        assert_eq!(
            t.pauses(0.5, None),
            vec![
                SourceRange {
                    start: 1.2,
                    end: 1.9
                },
                SourceRange {
                    start: 8.0,
                    end: 8.8
                }
            ]
        );
        t.silences = Some(Vec::new());
        assert!(
            t.pauses(0.5, None).is_empty(),
            "measured: no quiet audio, no pause"
        );
    }

    #[test]
    fn record_frames_round_out_and_clip_to_the_item() {
        let w = SourceWindow {
            from: 100,
            duration: 300,
            source_start: 2.0,
            speed: 1.0,
            fps: 30.0,
        };
        let r = |start, end| w.record_frames(SourceRange { start, end });
        assert_eq!(r(3.0, 4.0), Some((130, 160)));
        assert_eq!(r(3.01, 3.99), Some((130, 160)));
        assert_eq!(r(0.0, 2.5), Some((100, 115)));
        assert_eq!(r(11.0, 20.0), Some((370, 400)));
        assert_eq!(r(20.0, 21.0), None);
        let fast = SourceWindow { speed: 2.0, ..w };
        assert_eq!(
            fast.record_frames(SourceRange {
                start: 4.0,
                end: 6.0
            }),
            Some((130, 160))
        );
    }

    #[test]
    fn cjk_sentences_split_on_fullwidth_punctuation_and_join_without_spaces() {
        let t = Transcript {
            language: Some("zh".into()),
            segments: vec![TranscriptSegment {
                text: "你好世界。今天天气很好！真的吗？".into(),
                start: 0.0,
                end: 3.0,
                words: vec![
                    word("你", 0.0, 0.2),
                    word("好", 0.2, 0.4),
                    word("世", 0.4, 0.6),
                    word("界。", 0.6, 0.9),
                    word("今", 1.0, 1.2),
                    word("天", 1.2, 1.4),
                    word("很", 1.4, 1.6),
                    word("好！", 1.6, 1.9),
                    word("真", 2.0, 2.3),
                    word("的", 2.3, 2.6),
                    word("吗？", 2.6, 3.0),
                ],
            }],
            silences: None,
        };
        assert_eq!(t.sentences(), vec![0..4, 4..8, 8..11]);

        let project = crate::project::Project::parse(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 120, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 0, "sourceFps": 30 }
                ]
            }
        }"#,
        )
        .unwrap();
        let cues = timeline_cues(&project.timeline, 30.0, "m", &t, &CueOptions::default());
        assert_eq!(
            cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            vec!["你好世界。", "今天很好！", "真的吗？"]
        );
    }

    #[test]
    fn timeline_cues_preserves_l_cut_j_cut_muted_video_and_audio_only_clips() {
        let t = Transcript {
            language: Some("en".into()),
            segments: vec![TranscriptSegment {
                text: "One two three four.".into(),
                start: 0.0,
                end: 4.0,
                words: vec![
                    word("One", 0.1, 0.9),
                    word("two", 1.1, 1.9),
                    word("three", 2.1, 2.9),
                    word("four.", 3.1, 3.9),
                ],
            }],
            silences: None,
        };

        // L-cut: video plays [0..60) (0..2s) while synced audio continues [0..120) (0..4s).
        let lcut = crate::project::Project::parse(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "lcut",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 60, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 0, "sourceFps": 30 },
                    { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 120, "type": "audio",
                      "mediaId": "m", "sourceStart": 0, "sourceFps": 30 }
                ]
            }
        }"#,
        )
        .unwrap();
        let cues = timeline_cues(&lcut.timeline, 30.0, "m", &t, &CueOptions::default());
        assert_eq!(
            cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            vec!["One two three four."],
            "L-cut must keep all four words in one continuous cue without dropping audio tail"
        );

        // Muted video + unmuted audio + standalone later audio clip of same mediaId.
        let muted_and_extra = crate::project::Project::parse(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "muted",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 60, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 0, "sourceFps": 30, "muted": true },
                    { "id": "snd1", "trackId": "a0", "from": 0, "durationInFrames": 120, "type": "audio",
                      "mediaId": "m", "sourceStart": 0, "sourceFps": 30 },
                    { "id": "snd2", "trackId": "a0", "from": 150, "durationInFrames": 60, "type": "audio",
                      "mediaId": "m", "sourceStart": 60, "sourceFps": 30 }
                ]
            }
        }"#,
        )
        .unwrap();
        let cues2 = timeline_cues(
            &muted_and_extra.timeline,
            30.0,
            "m",
            &t,
            &CueOptions::default(),
        );
        assert_eq!(
            cues2.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            vec!["One two three four.", "three four."]
        );
    }

    #[test]
    fn arabic_and_persian_punctuation_splits_sentences_without_leading_space() {
        let t = Transcript {
            language: Some("ar".into()),
            segments: vec![TranscriptSegment {
                text: "مرحبا، كيف حالك؟ بخير۔ شكرا؛".into(),
                start: 0.0,
                end: 4.0,
                words: vec![
                    word("مرحبا", 0.0, 0.4),
                    word("،", 0.4, 0.5),
                    word("كيف", 0.6, 1.0),
                    word("حالك", 1.0, 1.4),
                    word("؟", 1.4, 1.5),
                    word("بخير", 1.8, 2.3),
                    word("۔", 2.3, 2.4),
                    word("شكرا", 2.6, 3.2),
                    word("؛", 3.2, 3.3),
                ],
            }],
            silences: None,
        };
        assert_eq!(t.sentences(), vec![0..5, 5..7, 7..9]);
        let project = crate::project::Project::parse(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "ar",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 120, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 0, "sourceFps": 30 }
                ]
            }
        }"#,
        )
        .unwrap();
        let cues = timeline_cues(&project.timeline, 30.0, "m", &t, &CueOptions::default());
        assert_eq!(
            cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            vec!["مرحبا، كيف حالك؟", "بخير۔", "شكرا؛"]
        );
    }
}
