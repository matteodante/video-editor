//! OpenTimelineIO (`.otio`) typed serde reader and writer keyed on `OTIO_SCHEMA`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::project::types::{Content, Project};
use crate::transitions::portions;

use super::{
    DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_WIDTH, ImportedProject, InterchangeError,
    InterchangeFormat, InterchangeOptions, InterchangeResult, InterchangeWarning, ProjectBuilder,
    TimelineMarker, basename_of, clamp_speed_with_warning, file_url_to_path,
    map_transition_presentation, partition_project_tracks, path_to_file_url, rational_to_frames,
    sanitize_fps, warn_unrepresented_project_features,
};

pub const SCHEMA_TIMELINE: &str = "Timeline.1";
pub const SCHEMA_STACK: &str = "Stack.1";
pub const SCHEMA_TRACK: &str = "Track.1";
pub const SCHEMA_CLIP: &str = "Clip.2";
pub const SCHEMA_GAP: &str = "Gap.1";
pub const SCHEMA_TRANSITION: &str = "Transition.1";
pub const SCHEMA_MARKER: &str = "Marker.2";
pub const SCHEMA_EXTERNAL_REF: &str = "ExternalReference.1";
pub const SCHEMA_MISSING_REF: &str = "MissingReference.1";
pub const SCHEMA_LINEAR_TIME_WARP: &str = "LinearTimeWarp.1";
pub const SCHEMA_RATIONAL_TIME: &str = "RationalTime.1";
pub const SCHEMA_TIME_RANGE: &str = "TimeRange.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioRationalTime {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    pub value: f64,
    pub rate: f64,
}

impl OtioRationalTime {
    pub fn new(value: f64, rate: f64) -> Self {
        Self {
            schema: SCHEMA_RATIONAL_TIME.to_owned(),
            value,
            rate,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioTimeRange {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    pub start_time: OtioRationalTime,
    pub duration: OtioRationalTime,
}

impl OtioTimeRange {
    pub fn new(start_time: OtioRationalTime, duration: OtioRationalTime) -> Self {
        Self {
            schema: SCHEMA_TIME_RANGE.to_owned(),
            start_time,
            duration,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioMarker {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    pub marked_range: OtioTimeRange,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioLinearTimeWarp {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub effect_name: String,
    pub time_scalar: f64,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioExternalReference {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub target_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_range: Option<OtioTimeRange>,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioClip {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_range: Option<OtioTimeRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_reference: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_references: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_media_reference_key: Option<String>,
    #[serde(default)]
    pub effects: Vec<Value>,
    #[serde(default)]
    pub markers: Vec<OtioMarker>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioGap {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    pub source_range: OtioTimeRange,
    #[serde(default)]
    pub effects: Vec<Value>,
    #[serde(default)]
    pub markers: Vec<OtioMarker>,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioTransition {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub transition_type: String,
    pub in_offset: OtioRationalTime,
    pub out_offset: OtioRationalTime,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioTrack {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub children: Vec<Value>,
    #[serde(default)]
    pub markers: Vec<OtioMarker>,
    #[serde(default)]
    pub effects: Vec<Value>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioStack {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub children: Vec<OtioTrack>,
    #[serde(default)]
    pub markers: Vec<OtioMarker>,
    #[serde(default)]
    pub effects: Vec<Value>,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OtioTimeline {
    #[serde(rename = "OTIO_SCHEMA")]
    pub schema: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_start_time: Option<OtioRationalTime>,
    pub tracks: OtioStack,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
}

fn default_enabled() -> bool {
    true
}

fn otio_color_from_hex(color: &str) -> String {
    let lower = color.trim().to_ascii_lowercase();
    match lower.as_str() {
        "red" | "pink" | "orange" | "yellow" | "green" | "cyan" | "blue" | "purple" | "magenta"
        | "black" | "white" => lower.to_ascii_uppercase(),
        "#ef4444" | "#ff0000" => "RED".to_owned(),
        "#f97316" => "ORANGE".to_owned(),
        "#eab308" | "#ffff00" => "YELLOW".to_owned(),
        "#22c55e" | "#00ff00" => "GREEN".to_owned(),
        "#06b6d4" | "#00ffff" => "CYAN".to_owned(),
        "#3b82f6" | "#0000ff" => "BLUE".to_owned(),
        "#a855f7" => "PURPLE".to_owned(),
        "#ec4899" => "PINK".to_owned(),
        _ => "BLUE".to_owned(),
    }
}

fn hex_from_otio_color(color: &str) -> String {
    match color.trim().to_ascii_uppercase().as_str() {
        "RED" => "#ef4444".to_owned(),
        "ORANGE" => "#f97316".to_owned(),
        "YELLOW" => "#eab308".to_owned(),
        "GREEN" => "#22c55e".to_owned(),
        "CYAN" => "#06b6d4".to_owned(),
        "PURPLE" => "#a855f7".to_owned(),
        "PINK" | "MAGENTA" => "#ec4899".to_owned(),
        "WHITE" => "#ffffff".to_owned(),
        "BLACK" => "#000000".to_owned(),
        other if other.starts_with('#') => other.to_ascii_lowercase(),
        _ => "#3b82f6".to_owned(),
    }
}

fn media_ref_value(
    project: &Project,
    media_id: &str,
    source_fps: f64,
    source_dur: Option<f64>,
) -> Value {
    let path = project.media.get(media_id);
    match path {
        Some(p) if !p.trim().is_empty() => {
            let available_range = source_dur.filter(|d| d.is_finite() && *d > 0.0).map(|d| {
                OtioTimeRange::new(
                    OtioRationalTime::new(0.0, source_fps),
                    OtioRationalTime::new(d, source_fps),
                )
            });
            let mut metadata = BTreeMap::new();
            metadata.insert("mediaId".to_owned(), Value::String(media_id.to_owned()));
            let ext = OtioExternalReference {
                schema: SCHEMA_EXTERNAL_REF.to_owned(),
                name: basename_of(p),
                target_url: path_to_file_url(p),
                available_range,
                metadata,
            };
            serde_json::to_value(ext).unwrap_or(Value::Null)
        }
        _ => json!({
            "OTIO_SCHEMA": SCHEMA_MISSING_REF,
            "name": media_id,
            "metadata": { "mediaId": media_id }
        }),
    }
}

/// Exports a [`Project`] to an OpenTimelineIO JSON string (`.otio`).
pub fn export_otio(
    project: &Project,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<String>, InterchangeError> {
    let mut warnings = Vec::new();
    warn_unrepresented_project_features(project, InterchangeFormat::Otio, &mut warnings);

    let fps = sanitize_fps(project.fps);
    let seq_name = options
        .name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Timeline".to_owned());

    let (video_tracks, audio_tracks) = partition_project_tracks(project);
    let mut otio_tracks = Vec::with_capacity(video_tracks.len() + audio_tracks.len());

    // Build Video tracks
    for track in video_tracks {
        let mut layers: Vec<_> = project
            .timeline
            .layers
            .iter()
            .filter(|l| {
                l.track_id == track.id
                    && matches!(l.content, Content::Video { .. } | Content::Image { .. })
            })
            .collect();
        layers.sort_by_key(|l| l.from);

        let mut children: Vec<Value> = Vec::new();
        let mut cursor = 0i64;
        let mut prev_clip_id: Option<&str> = None;

        for layer in layers {
            let start = layer.from.max(0);
            if start > cursor {
                let gap = OtioGap {
                    schema: SCHEMA_GAP.to_owned(),
                    name: "Gap".to_owned(),
                    source_range: OtioTimeRange::new(
                        OtioRationalTime::new(0.0, fps),
                        OtioRationalTime::new((start - cursor) as f64, fps),
                    ),
                    effects: Vec::new(),
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                };
                children.push(serde_json::to_value(gap).map_err(|e| {
                    InterchangeError::new(InterchangeFormat::Otio, format!("serialize gap: {e}"))
                })?);
            } else if start < cursor {
                warnings.push(InterchangeWarning::warning(
                    "overlapping_clips",
                    Some(track.id.clone()),
                    Some(layer.id.clone()),
                    format!(
                        "clip `{}` starts at frame {start} before previous clip end {cursor}; clamped in OTIO track",
                        layer.id
                    ),
                ));
            }

            if let Some(prev_id) = prev_clip_id
                && let Some(tr) = project.timeline.transitions.iter().find(|t| {
                    t.track_id == track.id
                        && t.left_clip_id == prev_id
                        && t.right_clip_id == layer.id
                })
            {
                let (lp, rp) = portions(tr.duration_in_frames, tr.alignment);
                let mut tr_meta = BTreeMap::new();
                tr_meta.insert(
                    "presentation".to_owned(),
                    Value::String(tr.presentation.clone()),
                );
                let transition_type = if tr.presentation == "dissolve" {
                    "SMPTE_Dissolve".to_owned()
                } else {
                    tr.presentation.clone()
                };
                let otio_tr = OtioTransition {
                    schema: SCHEMA_TRANSITION.to_owned(),
                    name: tr.id.clone(),
                    transition_type,
                    in_offset: OtioRationalTime::new(lp, fps),
                    out_offset: OtioRationalTime::new(rp, fps),
                    metadata: tr_meta,
                };
                children.push(serde_json::to_value(otio_tr).map_err(|e| {
                    InterchangeError::new(
                        InterchangeFormat::Otio,
                        format!("serialize transition: {e}"),
                    )
                })?);
            }

            let dur = layer.duration_in_frames.max(1);
            let mut effects = Vec::new();
            let mut clip_meta = BTreeMap::new();
            clip_meta.insert("clipId".to_owned(), Value::String(layer.id.clone()));

            let (media_ref, source_range) = match &layer.content {
                Content::Video {
                    media_id,
                    clip,
                    embedded_audio,
                    ..
                } => {
                    let src_fps = sanitize_fps(clip.source_fps.unwrap_or(fps));
                    let speed = clip.timing.speed.unwrap_or(1.0);
                    let src_start = clip.span_source_start.max(0.0);
                    let src_dur = (dur as f64) * speed * (src_fps / fps);
                    if (speed - 1.0).abs() > 1e-6 {
                        let warp = OtioLinearTimeWarp {
                            schema: SCHEMA_LINEAR_TIME_WARP.to_owned(),
                            name: "LinearTimeWarp".to_owned(),
                            effect_name: "LinearTimeWarp".to_owned(),
                            time_scalar: speed,
                            metadata: BTreeMap::new(),
                        };
                        effects.push(serde_json::to_value(warp).map_err(|e| {
                            InterchangeError::new(
                                InterchangeFormat::Otio,
                                format!("serialize time warp: {e}"),
                            )
                        })?);
                    }
                    if clip.timing.speed_curve.is_some() {
                        warnings.push(InterchangeWarning::warning(
                            "speed_ramp_approximated",
                            Some(track.id.clone()),
                            Some(layer.id.clone()),
                            format!(
                                "clip `{}` uses a variable speed curve; exported as linear time warp",
                                layer.id
                            ),
                        ));
                    }
                    if !project.media.contains_key(media_id) {
                        warnings.push(InterchangeWarning::warning(
                            "missing_media_reference",
                            Some(track.id.clone()),
                            Some(layer.id.clone()),
                            format!("media `{media_id}` has no resolved file path"),
                        ));
                    }
                    let mut audio_meta = Map::new();
                    audio_meta.insert("volumeDb".into(), json!(embedded_audio.volume));
                    audio_meta.insert("muted".into(), Value::Bool(embedded_audio.muted));
                    audio_meta.insert("fadeInSec".into(), json!(embedded_audio.fade_in.0));
                    audio_meta.insert("fadeOutSec".into(), json!(embedded_audio.fade_out.0));
                    clip_meta.insert("audio".to_owned(), Value::Object(audio_meta));

                    (
                        media_ref_value(project, media_id, src_fps, clip.source_duration),
                        OtioTimeRange::new(
                            OtioRationalTime::new(src_start, src_fps),
                            OtioRationalTime::new(src_dur, src_fps),
                        ),
                    )
                }
                Content::Image { media_id, .. } => {
                    if !project.media.contains_key(media_id) {
                        warnings.push(InterchangeWarning::warning(
                            "missing_media_reference",
                            Some(track.id.clone()),
                            Some(layer.id.clone()),
                            format!("media `{media_id}` has no resolved file path"),
                        ));
                    }
                    (
                        media_ref_value(project, media_id, fps, Some(dur as f64)),
                        OtioTimeRange::new(
                            OtioRationalTime::new(0.0, fps),
                            OtioRationalTime::new(dur as f64, fps),
                        ),
                    )
                }
                _ => continue,
            };

            let otio_clip = OtioClip {
                schema: SCHEMA_CLIP.to_owned(),
                name: layer.id.clone(),
                source_range: Some(source_range),
                media_reference: Some(media_ref),
                media_references: None,
                active_media_reference_key: None,
                effects,
                markers: Vec::new(),
                enabled: true,
                metadata: clip_meta,
            };
            children.push(serde_json::to_value(otio_clip).map_err(|e| {
                InterchangeError::new(InterchangeFormat::Otio, format!("serialize clip: {e}"))
            })?);

            cursor = cursor.max(start).saturating_add(dur);
            prev_clip_id = Some(layer.id.as_str());
        }

        let mut track_meta = BTreeMap::new();
        track_meta.insert("trackId".to_owned(), Value::String(track.id.clone()));
        track_meta.insert("order".to_owned(), json!(track.order));
        otio_tracks.push(OtioTrack {
            schema: SCHEMA_TRACK.to_owned(),
            name: track.id.clone(),
            kind: "Video".to_owned(),
            children,
            markers: Vec::new(),
            effects: Vec::new(),
            enabled: track.visible,
            metadata: track_meta,
        });
    }

    // Build Audio tracks
    for track in audio_tracks {
        let mut items: Vec<_> = project
            .timeline
            .audio
            .iter()
            .filter(|a| a.track_id == track.id)
            .collect();
        items.sort_by_key(|a| a.from);

        let mut children: Vec<Value> = Vec::new();
        let mut cursor = 0i64;
        let mut prev_clip_id: Option<&str> = None;

        for item in items {
            let start = item.from.max(0);
            if start > cursor {
                let gap = OtioGap {
                    schema: SCHEMA_GAP.to_owned(),
                    name: "Gap".to_owned(),
                    source_range: OtioTimeRange::new(
                        OtioRationalTime::new(0.0, fps),
                        OtioRationalTime::new((start - cursor) as f64, fps),
                    ),
                    effects: Vec::new(),
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                };
                children.push(serde_json::to_value(gap).map_err(|e| {
                    InterchangeError::new(InterchangeFormat::Otio, format!("serialize gap: {e}"))
                })?);
            } else if start < cursor {
                warnings.push(InterchangeWarning::warning(
                    "overlapping_clips",
                    Some(track.id.clone()),
                    Some(item.id.clone()),
                    format!(
                        "audio clip `{}` starts at frame {start} before previous clip end {cursor}; clamped in OTIO track",
                        item.id
                    ),
                ));
            }

            if let Some(prev_id) = prev_clip_id
                && let Some(tr) = project.timeline.transitions.iter().find(|t| {
                    t.track_id == track.id
                        && t.left_clip_id == prev_id
                        && t.right_clip_id == item.id
                })
            {
                let (lp, rp) = portions(tr.duration_in_frames, tr.alignment);
                let otio_tr = OtioTransition {
                    schema: SCHEMA_TRANSITION.to_owned(),
                    name: tr.id.clone(),
                    transition_type: "SMPTE_Dissolve".to_owned(),
                    in_offset: OtioRationalTime::new(lp, fps),
                    out_offset: OtioRationalTime::new(rp, fps),
                    metadata: BTreeMap::new(),
                };
                children.push(serde_json::to_value(otio_tr).map_err(|e| {
                    InterchangeError::new(
                        InterchangeFormat::Otio,
                        format!("serialize audio transition: {e}"),
                    )
                })?);
            }

            let dur = item.duration_in_frames.max(1);
            let src_fps = sanitize_fps(item.source_fps.unwrap_or(fps));
            let speed = if item.speed.is_finite() && item.speed > 0.0 {
                item.speed
            } else {
                1.0
            };
            let src_dur = (dur as f64) * speed * (src_fps / fps);

            let mut effects = Vec::new();
            if (speed - 1.0).abs() > 1e-6 {
                let warp = OtioLinearTimeWarp {
                    schema: SCHEMA_LINEAR_TIME_WARP.to_owned(),
                    name: "LinearTimeWarp".to_owned(),
                    effect_name: "LinearTimeWarp".to_owned(),
                    time_scalar: speed,
                    metadata: BTreeMap::new(),
                };
                effects.push(serde_json::to_value(warp).map_err(|e| {
                    InterchangeError::new(
                        InterchangeFormat::Otio,
                        format!("serialize audio time warp: {e}"),
                    )
                })?);
            }
            if !project.media.contains_key(&item.media_id) {
                warnings.push(InterchangeWarning::warning(
                    "missing_media_reference",
                    Some(track.id.clone()),
                    Some(item.id.clone()),
                    format!("audio media `{}` has no resolved file path", item.media_id),
                ));
            }

            let mut clip_meta = BTreeMap::new();
            clip_meta.insert("clipId".to_owned(), Value::String(item.id.clone()));
            clip_meta.insert(
                "audio".to_owned(),
                json!({
                    "volumeDb": item.volume,
                    "fadeInSec": item.fade_in.0,
                    "fadeOutSec": item.fade_out.0,
                }),
            );

            let otio_clip = OtioClip {
                schema: SCHEMA_CLIP.to_owned(),
                name: item.id.clone(),
                source_range: Some(OtioTimeRange::new(
                    OtioRationalTime::new(item.source_start_exact.max(0.0), src_fps),
                    OtioRationalTime::new(src_dur, src_fps),
                )),
                media_reference: Some(media_ref_value(project, &item.media_id, src_fps, None)),
                media_references: None,
                active_media_reference_key: None,
                effects,
                markers: Vec::new(),
                enabled: true,
                metadata: clip_meta,
            };
            children.push(serde_json::to_value(otio_clip).map_err(|e| {
                InterchangeError::new(
                    InterchangeFormat::Otio,
                    format!("serialize audio clip: {e}"),
                )
            })?);

            cursor = cursor.max(start).saturating_add(dur);
            prev_clip_id = Some(item.id.as_str());
        }

        let mut track_meta = BTreeMap::new();
        track_meta.insert("trackId".to_owned(), Value::String(track.id.clone()));
        track_meta.insert("order".to_owned(), json!(track.order));
        track_meta.insert("volumeDb".to_owned(), json!(track.volume));
        track_meta.insert("muted".to_owned(), Value::Bool(track.muted));
        otio_tracks.push(OtioTrack {
            schema: SCHEMA_TRACK.to_owned(),
            name: track.id.clone(),
            kind: "Audio".to_owned(),
            children,
            markers: Vec::new(),
            effects: Vec::new(),
            enabled: !track.muted,
            metadata: track_meta,
        });
    }

    let markers: Vec<OtioMarker> = options
        .markers
        .iter()
        .map(|m| {
            let mut meta = BTreeMap::new();
            meta.insert("id".to_owned(), Value::String(m.id.clone()));
            OtioMarker {
                schema: SCHEMA_MARKER.to_owned(),
                name: m.label.clone(),
                marked_range: OtioTimeRange::new(
                    OtioRationalTime::new(m.frame as f64, fps),
                    OtioRationalTime::new(m.duration.max(0) as f64, fps),
                ),
                color: otio_color_from_hex(&m.color),
                comment: m.comment.clone(),
                metadata: meta,
            }
        })
        .collect();

    let mut tl_meta = BTreeMap::new();
    tl_meta.insert(
        "canvas".to_owned(),
        json!({
            "width": project.width,
            "height": project.height,
            "fps": fps,
        }),
    );

    let timeline = OtioTimeline {
        schema: SCHEMA_TIMELINE.to_owned(),
        name: seq_name,
        global_start_time: Some(OtioRationalTime::new(0.0, fps)),
        tracks: OtioStack {
            schema: SCHEMA_STACK.to_owned(),
            name: "tracks".to_owned(),
            children: otio_tracks,
            markers,
            effects: Vec::new(),
            metadata: BTreeMap::new(),
        },
        metadata: tl_meta,
    };

    let json_text = serde_json::to_string_pretty(&timeline).map_err(|e| {
        InterchangeError::new(InterchangeFormat::Otio, format!("encode OTIO JSON: {e}"))
    })?;
    Ok(InterchangeResult::new(json_text, warnings))
}

fn schema_of(v: &Value) -> &str {
    v.get("OTIO_SCHEMA")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn parse_otio_effects(
    effects: &[Value],
    track_id: &str,
    clip_id: &str,
    warnings: &mut Vec<InterchangeWarning>,
) -> f64 {
    let mut speed = 1.0f64;
    for eff in effects {
        let schema = schema_of(eff);
        if schema == SCHEMA_LINEAR_TIME_WARP || schema.starts_with("LinearTimeWarp.") {
            if let Some(scalar) = eff.get("time_scalar").and_then(Value::as_f64) {
                speed = clamp_speed_with_warning(scalar, Some(track_id), Some(clip_id), warnings);
            } else {
                warnings.push(InterchangeWarning::warning(
                    "invalid_time_warp",
                    Some(track_id.to_owned()),
                    Some(clip_id.to_owned()),
                    format!("LinearTimeWarp on clip `{clip_id}` is missing `time_scalar`"),
                ));
            }
        } else {
            let eff_name = eff
                .get("effect_name")
                .or_else(|| eff.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(schema);
            warnings.push(InterchangeWarning::warning(
                "unsupported_effect",
                Some(track_id.to_owned()),
                Some(clip_id.to_owned()),
                format!(
                    "unsupported OTIO effect `{eff_name}` ({schema}) on clip `{clip_id}` was ignored"
                ),
            ));
        }
    }
    speed
}

fn resolve_media_ref(
    clip: &OtioClip,
    track_id: &str,
    clip_id: &str,
    warnings: &mut Vec<InterchangeWarning>,
) -> (Option<String>, Option<String>, Option<f64>, Option<f64>) {
    let active_ref = clip.media_reference.as_ref().or_else(|| {
        let map = clip.media_references.as_ref()?;
        let key = clip
            .active_media_reference_key
            .as_deref()
            .unwrap_or("DEFAULT_MEDIA");
        map.get(key).or_else(|| map.values().next())
    });
    let Some(mref) = active_ref else {
        warnings.push(InterchangeWarning::warning(
            "missing_media_reference",
            Some(track_id.to_owned()),
            Some(clip_id.to_owned()),
            format!("clip `{clip_id}` has no media reference"),
        ));
        return (None, None, None, None);
    };
    let schema = schema_of(mref);
    let preferred_id = mref
        .get("metadata")
        .and_then(|m| m.get("mediaId"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    if schema == SCHEMA_EXTERNAL_REF || schema.starts_with("ExternalReference.") {
        let url = mref
            .get("target_url")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let avail_fps = mref
            .get("available_range")
            .and_then(|r| r.get("duration"))
            .and_then(|d| d.get("rate"))
            .and_then(Value::as_f64);
        let avail_dur = mref
            .get("available_range")
            .and_then(|r| r.get("duration"))
            .and_then(|d| d.get("value"))
            .and_then(Value::as_f64);
        if url.trim().is_empty() {
            warnings.push(InterchangeWarning::warning(
                "missing_media_reference",
                Some(track_id.to_owned()),
                Some(clip_id.to_owned()),
                format!("clip `{clip_id}` ExternalReference has empty target_url"),
            ));
            return (None, preferred_id, avail_fps, avail_dur);
        }
        (
            Some(file_url_to_path(url)),
            preferred_id,
            avail_fps,
            avail_dur,
        )
    } else if schema == SCHEMA_MISSING_REF || schema.starts_with("MissingReference.") {
        warnings.push(InterchangeWarning::warning(
            "missing_media_reference",
            Some(track_id.to_owned()),
            Some(clip_id.to_owned()),
            format!("clip `{clip_id}` uses an OTIO MissingReference"),
        ));
        (None, preferred_id, None, None)
    } else {
        warnings.push(InterchangeWarning::warning(
            "unsupported_media_reference",
            Some(track_id.to_owned()),
            Some(clip_id.to_owned()),
            format!("unsupported OTIO media reference schema `{schema}` on clip `{clip_id}`"),
        ));
        (None, preferred_id, None, None)
    }
}

fn infer_otio_fps(timeline: &OtioTimeline, options: &InterchangeOptions) -> f64 {
    if let Some(fps) = timeline
        .metadata
        .get("canvas")
        .and_then(|c| c.get("fps"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 1.0 && *v <= 240.0)
    {
        return fps;
    }
    if let Some(gst) = &timeline.global_start_time
        && gst.rate.is_finite()
        && gst.rate >= 1.0
        && gst.rate <= 240.0
    {
        return gst.rate;
    }
    for track in &timeline.tracks.children {
        for child in &track.children {
            if let Some(rate) = child
                .get("source_range")
                .and_then(|r| r.get("duration"))
                .and_then(|d| d.get("rate"))
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 1.0 && *v <= 240.0)
            {
                return rate;
            }
        }
    }
    sanitize_fps(options.default_fps.unwrap_or(DEFAULT_FPS))
}

/// Imports an OpenTimelineIO JSON string (`.otio`) into an [`ImportedProject`].
pub fn import_otio(
    text: &str,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<ImportedProject>, InterchangeError> {
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(InterchangeError::new(
            InterchangeFormat::Otio,
            "empty OTIO input",
        ));
    }

    let timeline: OtioTimeline = serde_json::from_str(trimmed).map_err(|e| {
        InterchangeError::new(InterchangeFormat::Otio, format!("invalid OTIO JSON: {e}"))
    })?;

    if !timeline.schema.starts_with("Timeline.") {
        return Err(InterchangeError::new(
            InterchangeFormat::Otio,
            format!(
                "expected OTIO_SCHEMA `Timeline.1`, found `{}`",
                timeline.schema
            ),
        ));
    }
    if !timeline.tracks.schema.starts_with("Stack.") {
        return Err(InterchangeError::new(
            InterchangeFormat::Otio,
            format!(
                "expected tracks OTIO_SCHEMA `Stack.1`, found `{}`",
                timeline.tracks.schema
            ),
        ));
    }

    let mut warnings = Vec::new();
    let fps = infer_otio_fps(&timeline, options);
    let width = timeline
        .metadata
        .get("canvas")
        .and_then(|c| c.get("width"))
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .or(options.default_width)
        .unwrap_or(DEFAULT_WIDTH);
    let height = timeline
        .metadata
        .get("canvas")
        .and_then(|c| c.get("height"))
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .or(options.default_height)
        .unwrap_or(DEFAULT_HEIGHT);
    let name = if !timeline.name.trim().is_empty() {
        timeline.name.clone()
    } else {
        options
            .name
            .clone()
            .unwrap_or_else(|| "Imported OTIO".to_owned())
    };

    let mut builder = ProjectBuilder::new(name, width, height, fps);

    // Warn on unsupported stack-level effects
    for eff in &timeline.tracks.effects {
        let schema = schema_of(eff);
        warnings.push(InterchangeWarning::warning(
            "unsupported_effect",
            None,
            None,
            format!("unsupported stack-level OTIO effect `{schema}` ignored"),
        ));
    }

    // Stack-level markers
    for (idx, m) in timeline.tracks.markers.iter().enumerate() {
        let frame = rational_to_frames(
            m.marked_range.start_time.value,
            m.marked_range.start_time.rate,
            fps,
        )
        .max(0);
        let duration = rational_to_frames(
            m.marked_range.duration.value,
            m.marked_range.duration.rate,
            fps,
        )
        .max(0);
        let id = m
            .metadata
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("marker-{}", idx + 1));
        builder.markers.push(TimelineMarker {
            id,
            frame,
            duration,
            label: m.name.clone(),
            color: hex_from_otio_color(&m.color),
            comment: m.comment.clone(),
        });
    }

    let mut marker_seq = builder.markers.len() + 1;

    for (track_idx, track) in timeline.tracks.children.iter().enumerate() {
        if !track.schema.starts_with("Track.") {
            warnings.push(InterchangeWarning::warning(
                "unsupported_otio_item",
                None,
                None,
                format!(
                    "expected Track.1 inside Stack.1, skipping `{}`",
                    track.schema
                ),
            ));
            continue;
        }
        let is_audio = track.kind.eq_ignore_ascii_case("audio");
        let track_id = track
            .metadata
            .get("trackId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                let n = track.name.trim();
                (!n.is_empty()).then(|| n.to_owned())
            })
            .unwrap_or_else(|| {
                if is_audio {
                    format!("track-a{}", track_idx + 1)
                } else {
                    format!("track-v{}", track_idx + 1)
                }
            });
        let order = track
            .metadata
            .get("order")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(track_idx as f64);
        builder.ensure_track(&track_id, order);

        if let Some(t) = builder.tracks.iter_mut().find(|t| t.id == track_id) {
            if is_audio {
                t.muted = track
                    .metadata
                    .get("muted")
                    .and_then(Value::as_bool)
                    .unwrap_or(!track.enabled);
                if let Some(vol) = track
                    .metadata
                    .get("volumeDb")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                {
                    t.volume = vol.clamp(-60.0, 12.0);
                }
            } else {
                t.visible = track.enabled;
            }
        }

        for eff in &track.effects {
            let schema = schema_of(eff);
            warnings.push(InterchangeWarning::warning(
                "unsupported_effect",
                Some(track_id.clone()),
                None,
                format!("unsupported track-level OTIO effect `{schema}` on `{track_id}` ignored"),
            ));
        }

        for m in &track.markers {
            let frame = rational_to_frames(
                m.marked_range.start_time.value,
                m.marked_range.start_time.rate,
                fps,
            )
            .max(0);
            let duration = rational_to_frames(
                m.marked_range.duration.value,
                m.marked_range.duration.rate,
                fps,
            )
            .max(0);
            builder.markers.push(TimelineMarker {
                id: format!("marker-{marker_seq}"),
                frame,
                duration,
                label: m.name.clone(),
                color: hex_from_otio_color(&m.color),
                comment: m.comment.clone(),
            });
            marker_seq += 1;
        }

        struct PendingTransition {
            presentation: String,
            left_clip_id: String,
            duration: f64,
            alignment: Option<f64>,
        }

        let mut cursor = 0i64;
        let mut last_clip_id: Option<String> = None;
        let mut pending_tr: Option<PendingTransition> = None;

        for child in &track.children {
            let schema = schema_of(child);
            if schema == SCHEMA_GAP || schema.starts_with("Gap.") {
                let gap: OtioGap = serde_json::from_value(child.clone()).map_err(|e| {
                    InterchangeError::new(InterchangeFormat::Otio, format!("invalid Gap.1: {e}"))
                })?;
                let dur = rational_to_frames(
                    gap.source_range.duration.value,
                    gap.source_range.duration.rate,
                    fps,
                )
                .max(0);
                cursor = cursor.saturating_add(dur);
                pending_tr = None;
                last_clip_id = None;
                continue;
            }

            if schema == SCHEMA_TRANSITION || schema.starts_with("Transition.") {
                let tr: OtioTransition = serde_json::from_value(child.clone()).map_err(|e| {
                    InterchangeError::new(
                        InterchangeFormat::Otio,
                        format!("invalid Transition.1: {e}"),
                    )
                })?;
                let in_f = rational_to_frames(tr.in_offset.value, tr.in_offset.rate, fps).max(0);
                let out_f = rational_to_frames(tr.out_offset.value, tr.out_offset.rate, fps).max(0);
                let total = (in_f + out_f).max(1);
                let alignment = Some((in_f as f64 / total as f64).clamp(0.0, 1.0));
                let raw_pres = tr
                    .metadata
                    .get("presentation")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&tr.transition_type);
                let presentation =
                    map_transition_presentation(raw_pres, Some(&track_id), &mut warnings);
                if let Some(left_id) = last_clip_id.clone() {
                    pending_tr = Some(PendingTransition {
                        presentation,
                        left_clip_id: left_id,
                        duration: total as f64,
                        alignment,
                    });
                } else {
                    warnings.push(InterchangeWarning::warning(
                        "orphan_transition",
                        Some(track_id.clone()),
                        None,
                        format!(
                            "transition `{}` has no preceding clip and was ignored",
                            tr.name
                        ),
                    ));
                }
                continue;
            }

            if schema == SCHEMA_CLIP || schema.starts_with("Clip.") {
                let clip: OtioClip = serde_json::from_value(child.clone()).map_err(|e| {
                    InterchangeError::new(InterchangeFormat::Otio, format!("invalid Clip: {e}"))
                })?;
                let preferred_clip_id = clip
                    .metadata
                    .get("clipId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        let n = clip.name.trim();
                        (!n.is_empty()).then_some(n)
                    });
                let clip_id = builder
                    .unique_clip_id(preferred_clip_id, if is_audio { "audio" } else { "video" });

                let speed = parse_otio_effects(&clip.effects, &track_id, &clip_id, &mut warnings);
                let (media_path, preferred_media_id, avail_fps, avail_dur) =
                    resolve_media_ref(&clip, &track_id, &clip_id, &mut warnings);

                let (src_start, src_fps, tl_dur, clip_start_sec, scaled_avail_dur) = match &clip
                    .source_range
                {
                    Some(sr) => {
                        let dur_rate = if sr.duration.rate.is_finite() && sr.duration.rate > 0.0 {
                            sr.duration.rate
                        } else {
                            fps
                        };
                        let start_rate =
                            if sr.start_time.rate.is_finite() && sr.start_time.rate > 0.0 {
                                sr.start_time.rate
                            } else {
                                dur_rate
                            };
                        let stored_src_fps = if (1.0..=240.0).contains(&dur_rate) {
                            dur_rate
                        } else if let Some(af) =
                            avail_fps.filter(|v| v.is_finite() && (1.0..=240.0).contains(v))
                        {
                            af
                        } else {
                            fps
                        };
                        let start_sec = if sr.start_time.value.is_finite() {
                            (sr.start_time.value / start_rate).max(0.0)
                        } else {
                            0.0
                        };
                        let start_frames = if (start_rate - stored_src_fps).abs() <= 1e-9
                            && sr.start_time.value.is_finite()
                        {
                            sr.start_time.value.max(0.0)
                        } else {
                            (start_sec * stored_src_fps).max(0.0)
                        };
                        let tl_frames =
                            rational_to_frames(sr.duration.value / speed, dur_rate, fps).max(1);
                        let scaled_avail =
                            avail_dur.filter(|d| d.is_finite() && *d > 0.0).map(|d| {
                                let ar = avail_fps
                                    .filter(|r| r.is_finite() && *r > 0.0)
                                    .unwrap_or(stored_src_fps);
                                if (ar - stored_src_fps).abs() <= 1e-9 {
                                    d
                                } else {
                                    (d / ar) * stored_src_fps
                                }
                            });
                        (
                            start_frames,
                            stored_src_fps,
                            tl_frames,
                            start_sec,
                            scaled_avail,
                        )
                    }
                    None => {
                        let raw_avail_rate = avail_fps
                            .filter(|r| r.is_finite() && *r > 0.0)
                            .unwrap_or(fps);
                        let stored_src_fps = if (1.0..=240.0).contains(&raw_avail_rate) {
                            raw_avail_rate
                        } else {
                            fps
                        };
                        let fallback_dur = avail_dur
                            .map(|d| rational_to_frames(d / speed, raw_avail_rate, fps).max(1))
                            .unwrap_or_else(|| fps.round().max(1.0) as i64);
                        let scaled_avail =
                            avail_dur.filter(|d| d.is_finite() && *d > 0.0).map(|d| {
                                if (raw_avail_rate - stored_src_fps).abs() <= 1e-9 {
                                    d
                                } else {
                                    (d / raw_avail_rate) * stored_src_fps
                                }
                            });
                        warnings.push(InterchangeWarning::warning(
                                "missing_source_range",
                                Some(track_id.clone()),
                                Some(clip_id.clone()),
                                format!(
                                    "clip `{clip_id}` omitted source_range; defaulted duration to {fallback_dur} frames"
                                ),
                            ));
                        (0.0, stored_src_fps, fallback_dur, 0.0, scaled_avail)
                    }
                };

                let media_id = match media_path {
                    Some(path) => builder.register_media(&path, preferred_media_id.as_deref()),
                    None => preferred_media_id.unwrap_or_else(|| format!("missing-{clip_id}")),
                };

                let audio_meta = clip.metadata.get("audio").and_then(Value::as_object);
                let volume_db = audio_meta
                    .and_then(|a| a.get("volumeDb"))
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
                    .clamp(-60.0, 24.0);
                let fade_in_sec = audio_meta
                    .and_then(|a| a.get("fadeInSec"))
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(0.0);
                let fade_out_sec = audio_meta
                    .and_then(|a| a.get("fadeOutSec"))
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(0.0);
                let embedded_muted = audio_meta
                    .and_then(|a| a.get("muted"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                // Clip-attached markers converted to timeline frames across potentially distinct rates
                for m in &clip.markers {
                    let m_start_rate = if m.marked_range.start_time.rate.is_finite()
                        && m.marked_range.start_time.rate > 0.0
                    {
                        m.marked_range.start_time.rate
                    } else {
                        fps
                    };
                    let m_start_sec = if m.marked_range.start_time.value.is_finite() {
                        m.marked_range.start_time.value / m_start_rate
                    } else {
                        clip_start_sec
                    };
                    let delta_sec = (m_start_sec - clip_start_sec) / speed;
                    let local_tl = rational_to_frames(delta_sec, 1.0, fps);
                    let frame = cursor.saturating_add(local_tl).max(0);
                    let m_dur_rate = if m.marked_range.duration.rate.is_finite()
                        && m.marked_range.duration.rate > 0.0
                    {
                        m.marked_range.duration.rate
                    } else {
                        fps
                    };
                    let duration =
                        rational_to_frames(m.marked_range.duration.value / speed, m_dur_rate, fps)
                            .max(0);
                    builder.markers.push(TimelineMarker {
                        id: format!("marker-{marker_seq}"),
                        frame,
                        duration,
                        label: m.name.clone(),
                        color: hex_from_otio_color(&m.color),
                        comment: m.comment.clone(),
                    });
                    marker_seq += 1;
                }

                if is_audio {
                    builder.push_audio_clip(
                        clip_id.clone(),
                        track_id.clone(),
                        media_id,
                        cursor,
                        tl_dur,
                        src_start,
                        Some(src_fps),
                        speed,
                        volume_db,
                        fade_in_sec,
                        fade_out_sec,
                    );
                } else {
                    builder.push_video_clip(
                        clip_id.clone(),
                        track_id.clone(),
                        media_id,
                        cursor,
                        tl_dur,
                        src_start,
                        Some(src_fps),
                        scaled_avail_dur,
                        speed,
                        volume_db,
                        fade_in_sec,
                        fade_out_sec,
                        embedded_muted,
                    );
                }

                if let Some(tr) = pending_tr.take() {
                    builder.push_transition(
                        tr.presentation,
                        track_id.clone(),
                        tr.left_clip_id,
                        clip_id.clone(),
                        tr.duration,
                        tr.alignment,
                    );
                }

                cursor = cursor.saturating_add(tl_dur);
                last_clip_id = Some(clip_id);
                continue;
            }

            warnings.push(InterchangeWarning::warning(
                "unsupported_otio_item",
                Some(track_id.clone()),
                None,
                format!(
                    "unsupported OTIO composable schema `{schema}` on track `{track_id}` ignored"
                ),
            ));
        }
    }

    Ok(InterchangeResult::new(builder.finish(), warnings))
}
