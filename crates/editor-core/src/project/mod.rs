//! Project JSON reader (`SCHEMA_VERSION` 15).
//!
//! Parses project metadata, tracks, items, compositions, transitions, masks, and keyframes into
//! [`Project`]. Unknown extra UI fields emit non-fatal warnings in [`Project::warnings`] instead
//! of breaking parsing (D24), while genuinely unimplemented product features still fail clearly.

mod audio;
mod items;
mod parse;
mod shape;
#[cfg(test)]
mod tests;
mod text;
mod timeline;
mod types;

pub use types::{
    AdjustmentLayer, ClipLook, Composition, Content, Controller, Draw, Layer, MaskLayer,
    MaskShapeKind, MaskVertex, MotionBlurSpec, Project, ReadMemo, ShadowPiece, ShadowRange,
    StabilizationSettings, Timeline, TransitionDraw, TriangleDirection,
};

/// Next upcoming video clip metadata used to pre-open decoders before cut boundaries.
#[derive(Clone, Debug, PartialEq)]
pub struct UpcomingVideoClip {
    pub layer_id: String,
    pub media_id: String,
    pub from_frame: i64,
    pub start_seconds: f64,
}

use parse::{
    METADATA_KEYS, TIMELINE_KEYS, hex_colour, number, object, required_number, warn_unknown_keys,
};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use timeline::{composition, timeline_body};

/// The project schema this reader reads.
pub const SCHEMA_VERSION: u64 = 15;

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectError(pub String);

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProjectError {}

pub(super) fn refuse(message: impl Into<String>) -> ProjectError {
    ProjectError(message.into())
}

impl Project {
    /// Reads a project file's JSON.
    pub fn parse(json: &str) -> Result<Self, ProjectError> {
        let root: Value =
            serde_json::from_str(json).map_err(|e| refuse(format!("not JSON: {e}")))?;
        Self::from_value(&root)
    }

    /// A project file already read as JSON (`crate::document` keeps one and patches it).
    pub fn from_value(root: &Value) -> Result<Self, ProjectError> {
        Self::read(root, None)
    }

    /// Keeps each root item and keyframe record read in `memo` and re-reads only changed records.
    pub fn from_value_memo(root: &Value, memo: &mut ReadMemo) -> Result<Self, ProjectError> {
        Self::read(root, Some(memo))
    }

    fn read(root: &Value, memo: Option<&mut ReadMemo>) -> Result<Self, ProjectError> {
        let mut warnings = Vec::new();
        let root = object(root, "the project")?;
        let schema = root
            .get("schemaVersion")
            .and_then(Value::as_u64)
            .ok_or_else(|| refuse("the project has no schemaVersion"))?;
        if schema != SCHEMA_VERSION {
            return Err(refuse(format!(
                "the project is at schema {schema}; v2 reads {SCHEMA_VERSION} (older files must be migrated first)"
            )));
        }
        let metadata = object(
            root.get("metadata")
                .ok_or_else(|| refuse("the project has no metadata"))?,
            "the metadata",
        )?;
        warn_unknown_keys(metadata, METADATA_KEYS, "the metadata", &mut warnings);
        let size = |key: &str| -> Result<u32, ProjectError> {
            let v = required_number(metadata, key, "the metadata")?;
            if v.fract() != 0.0 || v < 1.0 || v > 16384.0 {
                return Err(refuse(format!(
                    "the metadata's `{key}` is not a canvas size"
                )));
            }
            Ok(v as u32)
        };
        let background = match metadata.get("backgroundColor") {
            None | Some(Value::Null) => [0, 0, 0],
            Some(v) => v.as_str().and_then(hex_colour).ok_or_else(|| {
                refuse(format!(
                    "the background colour {v} is not #rrggbb, which v2 does not read yet"
                ))
            })?,
        };
        let timeline = object(
            root.get("timeline")
                .ok_or_else(|| refuse("the project has no timeline"))?,
            "the timeline",
        )?;
        let bus_audio_eq = timeline
            .get("busAudioEq")
            .filter(|v| !v.is_null())
            .and_then(crate::audio_dsp::AudioEqSettings::from_value);
        warn_unknown_keys(timeline, TIMELINE_KEYS, "the timeline", &mut warnings);
        let body = timeline_body(timeline, "the timeline", false, memo, &mut warnings)?;
        let mut compositions = HashMap::new();
        if let Some(list) = timeline.get("compositions").filter(|v| !v.is_null()) {
            for value in list
                .as_array()
                .ok_or_else(|| refuse("the timeline's `compositions` is not a list"))?
            {
                let (id, c) = composition(value, &mut warnings)?;
                compositions.insert(id, c);
            }
        }
        let media = parse_native_media_map(root);
        let project = Self {
            width: size("width")?,
            height: size("height")?,
            fps: required_number(metadata, "fps", "the metadata")?,
            master_bus_db: number(timeline, "masterBusDb", "the timeline")?.unwrap_or(0.0),
            bus_audio_eq,
            background,
            timeline: body,
            compositions,
            media,
            warnings,
        };
        project.refuse_cycles()?;
        Ok(project)
    }

    fn refuse_cycles(&self) -> Result<(), ProjectError> {
        fn visit<'a>(
            project: &'a Project,
            id: &'a str,
            path: &mut Vec<&'a str>,
        ) -> Result<(), ProjectError> {
            if path.contains(&id) {
                return Err(refuse(format!(
                    "the composition `{id}` plays itself ({} -> {id})",
                    path.join(" -> ")
                )));
            }
            let Some(c) = project.compositions.get(id) else {
                return Ok(());
            };
            path.push(id);
            for layer in &c.timeline.layers {
                if let Content::Composition { id: inner, .. } = &layer.content {
                    visit(project, inner, path)?;
                }
            }
            path.pop();
            Ok(())
        }
        for id in self.compositions.keys() {
            visit(self, id, &mut Vec::new())?;
        }
        Ok(())
    }

    /// Stabilized video `(media_id, source_fps, settings)` tuples sorted by timeline order across the root timeline and sub-compositions.
    pub fn stabilized_clips(&self) -> Vec<(String, f64, StabilizationSettings)> {
        self.stabilized_clips_from(0)
    }

    /// Stabilized video `(media_id, source_fps, settings)` tuples prioritized from `playhead`
    /// (active/upcoming root layers first in ascending `from` order, passed root layers afterwards,
    /// then sub-compositions).
    pub fn stabilized_clips_from(
        &self,
        playhead: i64,
    ) -> Vec<(String, f64, StabilizationSettings)> {
        let collect = |timeline: &Timeline,
                       default_fps: f64|
         -> Vec<(i64, i64, String, f64, StabilizationSettings)> {
            let mut items = Vec::new();
            for layer in &timeline.layers {
                if let Content::Video {
                    media_id,
                    clip,
                    stabilization: Some(stab),
                    ..
                } = &layer.content
                    && stab.enabled
                {
                    let fps = clip.source_fps.unwrap_or(default_fps).max(1.0);
                    items.push((
                        layer.from,
                        layer.from.saturating_add(layer.duration_in_frames),
                        media_id.clone(),
                        fps,
                        (**stab).clone(),
                    ));
                }
            }
            items.sort_by_key(|(from, ..)| *from);
            items
        };

        let root_items = collect(&self.timeline, self.fps);
        let mut upcoming = Vec::new();
        let mut passed = Vec::new();
        for (from, end, media_id, fps, settings) in root_items {
            if end > playhead {
                upcoming.push((media_id, fps, settings));
            } else {
                passed.push((media_id, fps, settings));
            }
            let _ = from;
        }
        upcoming.extend(passed);

        let mut comp_entries: Vec<(&String, &Composition)> = self.compositions.iter().collect();
        comp_entries.sort_by(|a, b| a.0.cmp(b.0));
        for (_, comp) in comp_entries {
            upcoming.extend(
                collect(&comp.timeline, comp.fps)
                    .into_iter()
                    .map(|(_, _, media_id, fps, settings)| (media_id, fps, settings)),
            );
        }
        upcoming
    }

    /// Upcoming visible root video clips starting in `(frame, frame + lookahead_frames]`, sorted by timeline start.
    pub fn upcoming_video_clips(
        &self,
        frame: i64,
        lookahead_frames: i64,
        limit: usize,
    ) -> Vec<UpcomingVideoClip> {
        if limit == 0 || lookahead_frames <= 0 {
            return Vec::new();
        }
        let max_from = frame.saturating_add(lookahead_frames);
        let visible_tracks: HashSet<&str> = self
            .timeline
            .tracks
            .iter()
            .filter(|t| t.visible)
            .map(|t| t.id.as_str())
            .collect();
        let mut candidates: Vec<&Layer> = self
            .timeline
            .layers
            .iter()
            .filter(|l| {
                visible_tracks.contains(l.track_id.as_str())
                    && l.from > frame
                    && l.from <= max_from
                    && matches!(l.content, Content::Video { .. })
            })
            .collect();
        candidates.sort_by_key(|l| l.from);
        candidates.truncate(limit);
        candidates
            .into_iter()
            .filter_map(|layer| {
                let Content::Video {
                    media_id,
                    clip,
                    motion_blur,
                    ..
                } = &layer.content
                else {
                    return None;
                };
                let src_idx = crate::timeline::video::source_frame(clip, layer.from, self.fps);
                // Motion blur samples `source_frame - 1` on the clip's first frame; seek 1 frame earlier
                // so the forward decoder never re-seeks backwards at the cut.
                let first_idx = if motion_blur
                    .as_ref()
                    .is_some_and(|mb| mb.shutter_degrees > 0.0)
                {
                    src_idx.saturating_sub(1)
                } else {
                    src_idx
                };
                let source_rate = crate::time::to_rate(clip.source_fps.unwrap_or(self.fps));
                let start_seconds = crate::timeline::video::frame_seconds(source_rate, first_idx);
                Some(UpcomingVideoClip {
                    layer_id: layer.id.clone(),
                    media_id: media_id.clone(),
                    from_frame: layer.from,
                    start_seconds,
                })
            })
            .collect()
    }

    /// Computes a deterministic visual fingerprint for each frame `0..length_in_frames()`.
    ///
    /// Ignores audio-only state (`timeline.audio`, `master_bus_db`, `bus_audio_eq`, `EmbeddedAudio`)
    /// so audio changes never invalidate cached preview frames, while edits to one clip only alter
    /// the frames overlapping that clip's range (plus any transition windows, parented dependents,
    /// or sub-compositions covering it). `effective_media` carries the active per-media paths
    /// (proxies overriding host/relocated files overriding embedded `self.media`).
    pub fn visual_frame_hashes(
        &self,
        render_size: (u32, u32),
        effective_media: &HashMap<String, PathBuf>,
    ) -> Vec<u64> {
        let len = self.length_in_frames();
        if len <= 0 {
            return Vec::new();
        }
        let total_frames = len as usize;
        let len_i64 = len;

        let hash_of = |build: &dyn Fn(&mut DefaultHasher)| -> u64 {
            let mut h = DefaultHasher::new();
            build(&mut h);
            h.finish()
        };

        let resolved_media = |media_id: &str| -> String {
            effective_media
                .get(media_id)
                .map(|p| format!("file:{}", p.display()))
                .or_else(|| self.media.get(media_id).map(|p| format!("orig:{p}")))
                .unwrap_or_else(|| format!("id:{media_id}"))
        };

        let hash_layer = |layer: &Layer, timeline: &Timeline, hasher: &mut DefaultHasher| {
            let kf = timeline.keyframes.get(&layer.id);
            "layer".hash(hasher);
            layer.id.hash(hasher);
            layer.track_id.hash(hasher);
            layer.from.hash(hasher);
            layer.duration_in_frames.hash(hasher);
            format!("{:?}", layer.source_size).hash(hasher);
            format!("{:?}", layer.transform).hash(hasher);
            format!("{:?}", layer.crop).hash(hasher);
            layer.blend_mode.hash(hasher);
            format!("{:?}", layer.effects).hash(hasher);
            format!("{:?}", layer.parent).hash(hasher);
            format!("{:?}", layer.motion_layers).hash(hasher);
            format!("{:?}", layer.motion_modifiers).hash(hasher);
            format!("{:?}", layer.pin).hash(hasher);
            format!("{:?}", layer.live).hash(hasher);
            format!("{:?}", layer.live_effects).hash(hasher);
            format!("{:?}", kf).hash(hasher);
            match &layer.content {
                Content::Video {
                    media_id,
                    clip,
                    input_color,
                    look,
                    stabilization,
                    motion_blur,
                    shadow_pieces,
                    shadow_ranges,
                    ..
                } => {
                    resolved_media(media_id).hash(hasher);
                    format!(
                        "{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
                        clip,
                        input_color,
                        look,
                        stabilization,
                        motion_blur,
                        shadow_pieces,
                        shadow_ranges
                    )
                    .hash(hasher);
                }
                Content::Image { media_id } | Content::Lottie { media_id, .. } => {
                    resolved_media(media_id).hash(hasher);
                    format!("{:?}", layer.content).hash(hasher);
                }
                _ => format!("{:?}", layer.content).hash(hasher),
            }
        };

        let comps_hash = {
            let mut comp_entries: Vec<(&String, &Composition)> = self.compositions.iter().collect();
            comp_entries.sort_by(|a, b| a.0.cmp(b.0));
            hash_of(&|h| {
                for (id, comp) in &comp_entries {
                    id.hash(h);
                    comp.fps.to_bits().hash(h);
                    comp.duration_in_frames.hash(h);
                    comp.width.to_bits().hash(h);
                    comp.height.to_bits().hash(h);
                    format!("{:?}", comp.timeline.tracks).hash(h);
                    format!("{:?}", comp.timeline.controllers).hash(h);
                    format!("{:?}", comp.timeline.adjustments).hash(h);
                    format!("{:?}", comp.timeline.masks).hash(h);
                    format!("{:?}", comp.timeline.transitions).hash(h);
                    format!("{:?}", comp.timeline.windows).hash(h);
                    let mut kf_keys: Vec<&String> = comp.timeline.keyframes.keys().collect();
                    kf_keys.sort();
                    for k in kf_keys {
                        k.hash(h);
                        format!("{:?}", comp.timeline.keyframes.get(k)).hash(h);
                    }
                    for layer in &comp.timeline.layers {
                        hash_layer(layer, &comp.timeline, h);
                    }
                }
            })
        };

        // Collect item IDs referenced as transform parents so edits to a parent invalidate dependents.
        let mut referenced_parents: HashSet<String> = HashSet::new();
        for b in self
            .timeline
            .layers
            .iter()
            .filter_map(|l| l.parent.as_ref())
            .chain(self.timeline.masks.iter().filter_map(|m| m.parent.as_ref()))
            .chain(
                self.timeline
                    .controllers
                    .iter()
                    .filter_map(|c| c.parent.as_ref()),
            )
        {
            if let Some(pid) = &b.parent {
                referenced_parents.insert(pid.clone());
            }
        }

        let tracks_hash = hash_of(&|h| {
            for t in &self.timeline.tracks {
                t.id.hash(h);
                t.order.to_bits().hash(h);
                t.visible.hash(h);
                t.solo.hash(h);
            }
            for c in &self.timeline.controllers {
                let kf = self.timeline.keyframes.get(&c.id);
                format!("{c:?}{kf:?}").hash(h);
            }
            for layer in &self.timeline.layers {
                if referenced_parents.contains(&layer.id) {
                    hash_layer(layer, &self.timeline, h);
                }
            }
        });

        let base_hash = hash_of(&|h| {
            render_size.hash(h);
            self.width.hash(h);
            self.height.hash(h);
            self.fps.to_bits().hash(h);
            self.background.hash(h);
            comps_hash.hash(h);
            tracks_hash.hash(h);
        });

        struct SpanHash {
            start: i64,
            end: i64,
            hash: u64,
        }

        let mut spans: Vec<SpanHash> = Vec::new();
        let mut boundaries: BTreeSet<i64> = BTreeSet::new();
        boundaries.insert(0);
        boundaries.insert(len_i64);

        let mut push_span = |from: i64, dur: i64, hash: u64| {
            let start = from.clamp(0, len_i64);
            let end = (from.saturating_add(dur.max(0))).clamp(0, len_i64);
            if end > start {
                boundaries.insert(start);
                boundaries.insert(end);
                spans.push(SpanHash { start, end, hash });
            }
        };

        // Expand layer spans to include any transition window referencing them as left/right clip.
        let mut transition_extents: HashMap<String, (i64, i64)> = HashMap::new();
        for win in &self.timeline.windows {
            if let Some(tr) = self.timeline.transitions.get(win.transition) {
                let tr_start = win.start_frame.floor() as i64;
                let tr_end = win.end_frame.ceil() as i64;
                for clip_id in [&tr.left_clip_id, &tr.right_clip_id] {
                    transition_extents
                        .entry(clip_id.clone())
                        .and_modify(|(s, e)| {
                            *s = (*s).min(tr_start);
                            *e = (*e).max(tr_end);
                        })
                        .or_insert((tr_start, tr_end));
                }
            }
        }

        for layer in &self.timeline.layers {
            let h = hash_of(&|hasher| hash_layer(layer, &self.timeline, hasher));
            let mut start = layer.from;
            let mut end = layer.from.saturating_add(layer.duration_in_frames.max(0));
            if let Some(&(tr_s, tr_e)) = transition_extents.get(&layer.id) {
                start = start.min(tr_s);
                end = end.max(tr_e);
            }
            push_span(start, (end - start).max(0), h);
        }

        for mask in &self.timeline.masks {
            let kf = self.timeline.keyframes.get(&mask.id);
            let h = hash_of(&|hasher| {
                "mask".hash(hasher);
                format!("{mask:?}{kf:?}").hash(hasher);
            });
            push_span(mask.from, mask.duration_in_frames, h);
        }

        for adj in &self.timeline.adjustments {
            let kf = self.timeline.keyframes.get(&adj.id);
            let h = hash_of(&|hasher| {
                "adj".hash(hasher);
                format!("{adj:?}{kf:?}").hash(hasher);
            });
            push_span(adj.from, adj.duration_in_frames, h);
        }

        for win in &self.timeline.windows {
            let tr = self.timeline.transitions.get(win.transition);
            let h = hash_of(&|hasher| {
                "tr".hash(hasher);
                format!("{win:?}{tr:?}").hash(hasher);
            });
            let tr_start = win.start_frame.floor() as i64;
            let tr_end = win.end_frame.ceil() as i64;
            push_span(tr_start, (tr_end - tr_start).max(0), h);
        }

        let mut out = vec![base_hash; total_frames];
        let bounds: Vec<i64> = boundaries.into_iter().collect();
        for pair in bounds.windows(2) {
            let start = pair[0];
            let end = pair[1];
            if end <= start {
                continue;
            }
            let seg_hash = hash_of(&|hasher| {
                base_hash.hash(hasher);
                for s in &spans {
                    if s.start <= start && s.end >= end {
                        s.hash.hash(hasher);
                    }
                }
            });
            let s_idx = (start as usize).min(total_frames);
            let e_idx = (end as usize).min(total_frames);
            out[s_idx..e_idx].fill(seg_hash);
        }
        out
    }
}

fn parse_native_media_map(root: &serde_json::Map<String, Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = root.get("media") else {
        return out;
    };
    for (id, entry) in map {
        let candidate = match entry {
            Value::String(s) => Some(s.as_str()),
            Value::Object(obj) => obj
                .get("path")
                .or_else(|| obj.get("filePath"))
                .and_then(Value::as_str),
            _ => None,
        };
        if let Some(p) = candidate {
            let trimmed = p.trim();
            if !trimmed.is_empty()
                && !trimmed.starts_with("blob:")
                && !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
                && !trimmed.starts_with("data:")
            {
                out.insert(id.clone(), trimmed.to_owned());
            }
        }
    }
    out
}
