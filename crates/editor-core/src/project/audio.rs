use super::{
    ProjectError,
    parse::{number, string, warn_unknown_keys, whole_frames},
    refuse,
    types::{AudioItem, Composition, Content, Project, Timeline, Track},
};
use crate::audio::{AudioClip, AudioPlan, AudioTransition, Fade, project_length};
use crate::audio_dsp::{AudioDuckingSettings, AudioEqSettings};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

const AUDIO_ITEM_KEYS: &[&str] = &[
    "id",
    "type",
    "trackId",
    "label",
    "from",
    "durationInFrames",
    "mediaId",
    "src",
    "waveformData",
    "offset",
    "trimStart",
    "trimEnd",
    "sourceStart",
    "sourceEnd",
    "sourceDuration",
    "sourceFps",
    "speed",
    "isReversed",
    "volume",
    "audioFadeIn",
    "audioFadeOut",
    "audioFadeInCurve",
    "audioFadeOutCurve",
    "audioFadeInCurveX",
    "audioFadeOutCurveX",
    "audioPitchSemitones",
    "audioPitchCents",
    "audioDucking",
    "originId",
    "linkedGroupId",
    "compositionId",
    "metadata",
];

pub(super) fn audio_item(
    map: &Map<String, Value>,
    id: String,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<AudioItem, ProjectError> {
    for key in ["speedCurve", "sourceFrameOffset"] {
        if map.get(key).is_some_and(|v| !v.is_null()) {
            return Err(refuse(format!(
                "{what} has `{key}`, which v2 does not mix yet"
            )));
        }
    }
    let filtered: Map<String, Value> = map
        .iter()
        .filter(|(k, _)| !k.starts_with("audioEq"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    warn_unknown_keys(&filtered, AUDIO_ITEM_KEYS, what, warnings);

    let speed = match number(map, "speed", what)? {
        Some(v) if !(v.is_finite() && v > 0.0) => {
            return Err(refuse(format!("{what} has invalid `speed: {v}`")));
        }
        Some(v) => v.clamp(0.1, 16.0),
        None => 1.0,
    };
    let is_reversed = super::parse::flag(map, "isReversed", what)?.unwrap_or(false);
    let pitch_semitones = number(map, "audioPitchSemitones", what)?.unwrap_or(0.0)
        + number(map, "audioPitchCents", what)?.unwrap_or(0.0) / 100.0;
    let eq = AudioEqSettings::from_item_map(map);
    let ducking = map
        .get("audioDucking")
        .filter(|v| !v.is_null())
        .and_then(AudioDuckingSettings::from_value);

    let start = match number(map, "sourceStart", what)? {
        Some(v) => v,
        None => number(map, "trimStart", what)?.unwrap_or(0.0),
    };
    if !start.is_finite() || start < 0.0 {
        return Err(refuse(format!(
            "{what} starts at negative source frame {start}"
        )));
    }
    let fade = |side: &str| -> Result<(f64, f64, f64), ProjectError> {
        Ok((
            number(map, &format!("audioFade{side}"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}Curve"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}CurveX"), what)?.unwrap_or(0.52),
        ))
    };
    let composition_id = map
        .get("compositionId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let media_id = if composition_id.is_some() {
        map.get("mediaId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    } else {
        string(map, "mediaId", what)?.to_string()
    };
    Ok(AudioItem {
        track_id: string(map, "trackId", what)?.to_string(),
        media_id,
        composition_id,
        from: whole_frames(map, "from", what)?,
        duration_in_frames: whole_frames(map, "durationInFrames", what)?,
        source_start: start.floor() as i64,
        source_start_exact: start,
        source_fps: number(map, "sourceFps", what)?,
        volume: number(map, "volume", what)?.unwrap_or(0.0),
        fade_in: fade("In")?,
        fade_out: fade("Out")?,
        speed,
        is_reversed,
        pitch_semitones,
        eq,
        ducking,
        metadata: map.get("metadata").filter(|v| !v.is_null()).cloned(),
        id,
    })
}

#[derive(Clone, Copy)]
struct SubcompContext<'a> {
    compositions: &'a HashMap<String, Composition>,
    media: &'a HashMap<String, String>,
    project_fps: f64,
}

#[derive(Clone, Copy)]
struct WalkScope<'a> {
    timeline: &'a Timeline,
    timeline_fps: f64,
    parent_offset_frames: i64,
    parent_speed: f64,
    parent_muted: bool,
    depth: u8,
}

fn collect_timeline_audio(
    ctx: SubcompContext<'_>,
    scope: WalkScope<'_>,
    clips: &mut Vec<AudioClip>,
    transitions: &mut Vec<AudioTransition>,
) {
    let WalkScope {
        timeline,
        timeline_fps,
        parent_offset_frames,
        parent_speed,
        parent_muted,
        depth,
    } = scope;
    if depth > 8 {
        return;
    }
    let root_rate = crate::time::to_rate(ctx.project_fps);
    let timeline_rate = crate::time::to_rate(timeline_fps);
    let any_solo = timeline.tracks.iter().any(|t| t.solo);
    let mut tracks: Vec<&Track> = timeline.tracks.iter().collect();
    tracks.sort_by(|a, b| b.order.total_cmp(&a.order));

    for track in tracks {
        let track_muted = parent_muted || track.muted || (any_solo && !track.solo);

        for a in timeline.audio.iter().filter(|a| a.track_id == track.id) {
            if let Some(comp_id) = &a.composition_id {
                if let Some(comp) = ctx.compositions.get(comp_id) {
                    let mapped_from = parent_offset_frames
                        + ((a.from as f64) * ctx.project_fps / timeline_fps).round() as i64;
                    collect_timeline_audio(
                        ctx,
                        WalkScope {
                            timeline: &comp.timeline,
                            timeline_fps: comp.fps,
                            parent_offset_frames: mapped_from,
                            parent_speed: parent_speed * a.speed,
                            parent_muted: track_muted,
                            depth: depth + 1,
                        },
                        clips,
                        transitions,
                    );
                }
                continue;
            }
            let lane = timeline
                .keyframes
                .get(&a.id)
                .map(|k| k.lane(crate::keyframes::Property::Volume).to_vec())
                .unwrap_or_default();
            let mapped_from = if depth == 0 {
                a.from
            } else {
                parent_offset_frames
                    + ((a.from as f64) * ctx.project_fps / timeline_fps / parent_speed).round()
                        as i64
            };
            let mapped_dur = if depth == 0 {
                a.duration_in_frames
            } else {
                ((a.duration_in_frames as f64) * ctx.project_fps / timeline_fps / parent_speed)
                    .round()
                    .max(1.0) as i64
            };
            clips.push(AudioClip {
                id: a.id.clone(),
                track_id: a.track_id.clone(),
                media_id: a.media_id.clone(),
                from: mapped_from,
                duration_in_frames: mapped_dur,
                source_start: a.source_start,
                source_start_exact: a.source_start_exact,
                source_rate: crate::time::to_rate(a.source_fps.unwrap_or(timeline_fps)),
                volume_db: a.volume + track.volume,
                volume_keyframes: lane,
                fade_in: Fade::new(a.fade_in.0, a.fade_in.1, a.fade_in.2, root_rate),
                fade_out: Fade::new(a.fade_out.0, a.fade_out.1, a.fade_out.2, root_rate),
                muted: track_muted,
                speed: a.speed * parent_speed,
                is_reversed: a.is_reversed,
                pitch_semitones: a.pitch_semitones,
                eq: a.eq.clone(),
                ducking: a.ducking.clone(),
            });
        }

        for layer in timeline.layers.iter().filter(|l| l.track_id == track.id) {
            match &layer.content {
                Content::Video {
                    media_id,
                    embedded_audio,
                    ..
                } => {
                    let lane = timeline
                        .keyframes
                        .get(&layer.id)
                        .map(|k| k.lane(crate::keyframes::Property::Volume).to_vec())
                        .unwrap_or_default();
                    let audible_level =
                        embedded_audio.volume + track.volume > -59.9 || !lane.is_empty();
                    let speaks = !embedded_audio.muted
                        && audible_level
                        && (embedded_audio.has_src || ctx.media.contains_key(media_id));
                    if !speaks {
                        continue;
                    }
                    let mapped_from = if depth == 0 {
                        layer.from
                    } else {
                        parent_offset_frames
                            + ((layer.from as f64) * ctx.project_fps / timeline_fps / parent_speed)
                                .round() as i64
                    };
                    let mapped_dur = if depth == 0 {
                        layer.duration_in_frames
                    } else {
                        ((layer.duration_in_frames as f64) * ctx.project_fps
                            / timeline_fps
                            / parent_speed)
                            .round()
                            .max(1.0) as i64
                    };
                    clips.push(AudioClip {
                        id: layer.id.clone(),
                        track_id: layer.track_id.clone(),
                        media_id: media_id.clone(),
                        from: mapped_from,
                        duration_in_frames: mapped_dur,
                        source_start: embedded_audio.source_start_exact.floor() as i64,
                        source_start_exact: embedded_audio.source_start_exact,
                        source_rate: crate::time::to_rate(
                            embedded_audio.source_fps.unwrap_or(timeline_fps),
                        ),
                        volume_db: embedded_audio.volume + track.volume,
                        volume_keyframes: lane,
                        fade_in: Fade::new(
                            embedded_audio.fade_in.0,
                            embedded_audio.fade_in.1,
                            embedded_audio.fade_in.2,
                            root_rate,
                        ),
                        fade_out: Fade::new(
                            embedded_audio.fade_out.0,
                            embedded_audio.fade_out.1,
                            embedded_audio.fade_out.2,
                            root_rate,
                        ),
                        muted: track_muted,
                        speed: embedded_audio.speed * parent_speed,
                        is_reversed: embedded_audio.is_reversed,
                        pitch_semitones: embedded_audio.pitch_semitones,
                        eq: embedded_audio.eq.clone(),
                        ducking: embedded_audio.ducking.clone(),
                    });
                }
                Content::Composition { id, speed, .. } => {
                    if let Some(comp) = ctx.compositions.get(id) {
                        let mapped_from = parent_offset_frames
                            + ((layer.from as f64) * ctx.project_fps / timeline_fps).round() as i64;
                        collect_timeline_audio(
                            ctx,
                            WalkScope {
                                timeline: &comp.timeline,
                                timeline_fps: comp.fps,
                                parent_offset_frames: mapped_from,
                                parent_speed: parent_speed * *speed,
                                parent_muted: track_muted,
                                depth: depth + 1,
                            },
                            clips,
                            transitions,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    let _ = timeline_rate;
    let present_ids: HashSet<&str> = clips.iter().map(|c| c.id.as_str()).collect();
    for w in &timeline.windows {
        let t = &timeline.transitions[w.transition];
        if present_ids.contains(t.left_clip_id.as_str())
            && present_ids.contains(t.right_clip_id.as_str())
        {
            let mapped_start = if depth == 0 {
                w.start_frame
            } else {
                parent_offset_frames as f64
                    + (w.start_frame * ctx.project_fps / timeline_fps / parent_speed)
            };
            let mapped_dur = if depth == 0 {
                w.duration_in_frames
            } else {
                w.duration_in_frames * ctx.project_fps / timeline_fps / parent_speed
            };
            transitions.push(AudioTransition {
                id: t.id.clone(),
                left_clip_id: t.left_clip_id.clone(),
                right_clip_id: t.right_clip_id.clone(),
                start_frame: mapped_start,
                duration_frames: mapped_dur.max(1.0),
            });
        }
    }
}

impl Project {
    /// The project's audio mix plan (M9 adds video-embedded audio, solo, DSP/EQ/ducking/pitch/speed/reverse,
    /// sub-compositions, and audio transitions).
    pub fn audio(&self) -> Result<AudioPlan, ProjectError> {
        let rate = crate::time::to_rate(self.fps);
        let mut clips = Vec::new();
        let mut transitions = Vec::new();
        collect_timeline_audio(
            SubcompContext {
                compositions: &self.compositions,
                media: &self.media,
                project_fps: self.fps,
            },
            WalkScope {
                timeline: &self.timeline,
                timeline_fps: self.fps,
                parent_offset_frames: 0,
                parent_speed: 1.0,
                parent_muted: false,
                depth: 0,
            },
            &mut clips,
            &mut transitions,
        );
        let sounds = clips.iter().any(|c| !c.muted);
        let duration_in_frames = match project_length(self.timeline.last_end, self.fps) {
            Some(length) => length,
            None if !sounds => 0,
            None => {
                return Err(refuse(format!(
                    "the project is shorter than a second at {} frames a second: 0.1.11 cannot mix it (its length is not a whole number of frames)",
                    self.fps
                )));
            }
        };
        Ok(AudioPlan {
            fps: self.fps,
            rate,
            duration_in_frames,
            master_db: self.master_bus_db,
            bus_audio_eq: self.bus_audio_eq.clone(),
            clips,
            transitions,
        })
    }
}
