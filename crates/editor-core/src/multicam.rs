//! Multicam sequence data model, live angle cut recording, roll-edit refinement,
//! and lossless flatten segment planning.
//!
//! Sign convention for `sync_offset_frames`:
//! At multicam sequence local frame `local_frame = timeline_frame - clip_from`,
//! angle `i` samples source frame:
//! `source_frame = angle.source_start_frames + local_frame + angle.sync_offset_frames`.
//!
//! Equivalently, if angle `i` started recording 47 frames *earlier* than the reference
//! angle (so the same acoustic event appears 47 frames *later* in angle `i`'s file),
//! `sync_offset_frames == +47`. If angle `i` started 83 frames *later* than the reference,
//! `sync_offset_frames == -83`.

use crate::project::MetadataValue;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum number of camera angles supported in a multicam sequence (3x3 grid).
pub const MAX_MULTICAM_ANGLES: usize = 9;

/// Metadata object key storing a [`MulticamSequence`] on a composition [`crate::project::Layer`].
pub const MULTICAM_METADATA_KEY: &str = "multicam";

/// Audio routing mode for a multicam sequence and its flattened tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum MulticamAudioMode {
    /// Audio switches along with every video angle cut (respecting each angle's `audio_enabled`).
    #[default]
    FollowVideo,
    /// Continuous audio stays locked to one master camera angle across all video cuts.
    LockedAngle {
        #[serde(rename = "angleIndex")]
        angle_index: usize,
    },
}

/// How camera angle offsets were computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MulticamSyncMethod {
    #[default]
    Audio,
    Timecode,
    Manual,
}

/// A single synchronized camera angle inside a [`MulticamSequence`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamAngle {
    /// Zero-based angle index (`0..9`), mapped to keyboard shortcuts `1..9`.
    pub angle_index: usize,
    /// User-visible camera angle label (e.g. `"Cam A"`, `"Wide"`).
    pub label: String,
    /// Media asset identifier in [`crate::project::Project::media`].
    pub media_id: String,
    /// Signed sync offset in project frames relative to the multicam reference frame.
    #[serde(default)]
    pub sync_offset_frames: i64,
    /// Optional base source in-point in frames before applying `sync_offset_frames`.
    #[serde(default)]
    pub source_start_frames: i64,
    /// Optional total duration of the source media in frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_duration_frames: Option<i64>,
    /// Optional native source frame rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_fps: Option<f64>,
    /// Whether this angle's embedded audio is active when selected.
    #[serde(default = "default_true")]
    pub audio_enabled: bool,
    /// Optional synchronization confidence score in `0.0..=1.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

fn default_true() -> bool {
    true
}

/// A live or edited angle-switch cut point on the parent timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamCut {
    /// Timeline frame where the program switches to `angle_index`.
    pub timeline_frame: i64,
    /// Zero-based target angle index (`0..angles.len()`).
    pub angle_index: usize,
}

/// A resolved contiguous angle segment produced when flattening a multicam clip onto tracks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamSegment {
    /// Segment start frame on the parent timeline.
    pub from: i64,
    /// Segment duration in timeline frames (strictly positive).
    pub duration_in_frames: i64,
    /// Zero-based angle index for this segment.
    pub angle_index: usize,
    /// Frame-exact source in-point in source frames (adjusted by `sync_offset_frames`).
    pub source_start_frames: i64,
    /// Frame-exact source out-point in source frames (`source_start_frames + duration_in_frames`).
    pub source_end_frames: i64,
}

/// Complete definition of a synced multicam sequence and its recorded angle cuts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamSequence {
    pub id: String,
    pub name: String,
    pub angles: Vec<MulticamAngle>,
    #[serde(default)]
    pub cuts: Vec<MulticamCut>,
    #[serde(default)]
    pub audio_mode: MulticamAudioMode,
    #[serde(default)]
    pub sync_method: MulticamSyncMethod,
    /// Default active angle before the first recorded cut.
    #[serde(default)]
    pub active_angle: usize,
}

/// A multicam sequence placed on a parent timeline track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamClip {
    pub item_id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub sequence: MulticamSequence,
}

impl MulticamSequence {
    /// Validates angle bounds, unique indices, audio mode target, and cut indices.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() {
            return Err("multicam sequence id cannot be empty".into());
        }
        if self.angles.is_empty() {
            return Err("multicam sequence requires at least 1 angle".into());
        }
        if self.angles.len() > MAX_MULTICAM_ANGLES {
            return Err(format!(
                "multicam sequence supports at most {MAX_MULTICAM_ANGLES} angles, got {}",
                self.angles.len()
            ));
        }
        for (idx, angle) in self.angles.iter().enumerate() {
            if angle.media_id.trim().is_empty() {
                return Err(format!("multicam angle {idx} has empty mediaId"));
            }
            if angle.angle_index >= MAX_MULTICAM_ANGLES {
                return Err(format!(
                    "multicam angle index {} exceeds maximum {}",
                    angle.angle_index,
                    MAX_MULTICAM_ANGLES - 1
                ));
            }
            if let Some(fps) = angle.source_fps
                && (!fps.is_finite() || fps <= 0.0)
            {
                return Err(format!("multicam angle {idx} has invalid sourceFps"));
            }
            if let Some(conf) = angle.confidence
                && !conf.is_finite()
            {
                return Err(format!("multicam angle {idx} has non-finite confidence"));
            }
        }
        if self.active_angle >= self.angles.len() {
            return Err(format!(
                "multicam activeAngle {} out of range for {} angles",
                self.active_angle,
                self.angles.len()
            ));
        }
        if let MulticamAudioMode::LockedAngle { angle_index } = self.audio_mode
            && angle_index >= self.angles.len()
        {
            return Err(format!(
                "multicam locked audio angle {angle_index} out of range for {} angles",
                self.angles.len()
            ));
        }
        for cut in &self.cuts {
            if cut.angle_index >= self.angles.len() {
                return Err(format!(
                    "multicam cut at frame {} references invalid angle {}",
                    cut.timeline_frame, cut.angle_index
                ));
            }
        }
        Ok(())
    }

    /// Normalizes cut order: sorts by `timeline_frame` ascending and coalesces duplicate frames
    /// (keeping the last entry for a given frame).
    pub fn normalize_cuts(&mut self) {
        if self.cuts.len() <= 1 {
            return;
        }
        // Stable sort preserves insertion order for duplicate timeline frames so the latest cut wins.
        self.cuts.sort_by_key(|c| c.timeline_frame);
        let mut deduped: Vec<MulticamCut> = Vec::with_capacity(self.cuts.len());
        for cut in self.cuts.drain(..) {
            if let Some(last) = deduped.last_mut()
                && last.timeline_frame == cut.timeline_frame
            {
                last.angle_index = cut.angle_index;
            } else {
                deduped.push(cut);
            }
        }
        self.cuts = deduped;
    }

    /// Records a live angle switch at `timeline_frame`.
    ///
    /// Coalesces duplicate cuts on the same `timeline_frame` and maintains strictly ascending order.
    pub fn record_cut(&mut self, timeline_frame: i64, angle_index: usize) -> Result<(), String> {
        if angle_index >= self.angles.len() {
            return Err(format!(
                "angle index {angle_index} out of range (0..{})",
                self.angles.len()
            ));
        }
        match self
            .cuts
            .binary_search_by_key(&timeline_frame, |c| c.timeline_frame)
        {
            Ok(pos) => {
                self.cuts[pos].angle_index = angle_index;
            }
            Err(pos) => {
                self.cuts.insert(
                    pos,
                    MulticamCut {
                        timeline_frame,
                        angle_index,
                    },
                );
            }
        }
        Ok(())
    }

    /// Refines an existing cut point via a roll edit, moving `cuts[cut_index]` to `new_timeline_frame`.
    ///
    /// Refuses moves that cross an adjacent cut or exit `[clip_from, clip_end)`.
    pub fn roll_cut(
        &mut self,
        cut_index: usize,
        new_timeline_frame: i64,
        clip_from: i64,
        clip_end: i64,
    ) -> Result<(), String> {
        if cut_index >= self.cuts.len() {
            return Err(format!(
                "cut index {cut_index} out of range (len {})",
                self.cuts.len()
            ));
        }
        let lower = if cut_index == 0 {
            clip_from
        } else {
            self.cuts[cut_index - 1].timeline_frame.saturating_add(1)
        };
        let upper = if cut_index + 1 < self.cuts.len() {
            self.cuts[cut_index + 1].timeline_frame.saturating_sub(1)
        } else {
            clip_end.saturating_sub(1)
        };
        if lower > upper || new_timeline_frame < lower || new_timeline_frame > upper {
            return Err(format!(
                "roll target frame {new_timeline_frame} outside valid range [{lower}, {upper}]"
            ));
        }
        self.cuts[cut_index].timeline_frame = new_timeline_frame;
        Ok(())
    }

    /// Returns the active angle index at `timeline_frame`.
    pub fn active_angle_at(&self, timeline_frame: i64) -> usize {
        if self.cuts.is_empty() {
            return self.active_angle;
        }
        let idx = self
            .cuts
            .partition_point(|c| c.timeline_frame <= timeline_frame);
        if idx == 0 {
            self.active_angle
        } else {
            self.cuts[idx - 1].angle_index
        }
    }

    /// Computes frame-exact contiguous segments covering `[clip_from, clip_from + clip_duration)`
    /// for lossless flattening onto standard timeline tracks.
    ///
    /// Adjacent segments with the same angle are merged, and every segment carries exact
    /// `source_start_frames` and `source_end_frames` adjusted by its angle's `sync_offset_frames`.
    pub fn segments(
        &self,
        clip_from: i64,
        clip_duration: i64,
    ) -> Result<Vec<MulticamSegment>, String> {
        self.validate()?;
        if clip_duration <= 0 {
            return Err("multicam clip duration must be positive".into());
        }
        let clip_end = clip_from
            .checked_add(clip_duration)
            .ok_or_else(|| "multicam clip frame range overflows i64".to_owned())?;

        // Collect all split boundaries strictly inside (clip_from, clip_end).
        let mut boundaries: Vec<i64> = Vec::with_capacity(self.cuts.len() + 2);
        boundaries.push(clip_from);
        for cut in &self.cuts {
            if cut.timeline_frame > clip_from
                && cut.timeline_frame < clip_end
                && boundaries.last().copied() != Some(cut.timeline_frame)
            {
                boundaries.push(cut.timeline_frame);
            }
        }
        boundaries.push(clip_end);

        let mut out: Vec<MulticamSegment> = Vec::with_capacity(boundaries.len().saturating_sub(1));
        for pair in boundaries.windows(2) {
            let seg_from = pair[0];
            let seg_end = pair[1];
            let seg_dur = seg_end - seg_from;
            if seg_dur <= 0 {
                continue;
            }
            let angle_idx = self.active_angle_at(seg_from);
            let angle = self
                .angles
                .get(angle_idx)
                .ok_or_else(|| format!("missing angle {angle_idx}"))?;
            let local_from = seg_from - clip_from;
            let raw_source_start = angle
                .source_start_frames
                .saturating_add(local_from)
                .saturating_add(angle.sync_offset_frames);
            let source_start = raw_source_start.max(0);
            let source_end = source_start.saturating_add(seg_dur);

            if let Some(prev) = out.last_mut()
                && prev.angle_index == angle_idx
                && prev.from + prev.duration_in_frames == seg_from
                && prev.source_end_frames == source_start
            {
                prev.duration_in_frames = prev.duration_in_frames.saturating_add(seg_dur);
                prev.source_end_frames = source_end;
            } else {
                out.push(MulticamSegment {
                    from: seg_from,
                    duration_in_frames: seg_dur,
                    angle_index: angle_idx,
                    source_start_frames: source_start,
                    source_end_frames: source_end,
                });
            }
        }
        Ok(out)
    }

    /// Encodes this multicam sequence into a [`MetadataValue`] tree suitable for `Layer.metadata`.
    pub fn to_metadata(&self) -> MetadataValue {
        let mut root = BTreeMap::new();
        root.insert("id".into(), MetadataValue::String(self.id.clone()));
        root.insert("name".into(), MetadataValue::String(self.name.clone()));
        root.insert(
            "activeAngle".into(),
            MetadataValue::Number(self.active_angle as f64),
        );
        root.insert(
            "syncMethod".into(),
            MetadataValue::String(match self.sync_method {
                MulticamSyncMethod::Audio => "audio".into(),
                MulticamSyncMethod::Timecode => "timecode".into(),
                MulticamSyncMethod::Manual => "manual".into(),
            }),
        );
        let mut audio_map = BTreeMap::new();
        match self.audio_mode {
            MulticamAudioMode::FollowVideo => {
                audio_map.insert("mode".into(), MetadataValue::String("followVideo".into()));
            }
            MulticamAudioMode::LockedAngle { angle_index } => {
                audio_map.insert("mode".into(), MetadataValue::String("lockedAngle".into()));
                audio_map.insert(
                    "angleIndex".into(),
                    MetadataValue::Number(angle_index as f64),
                );
            }
        }
        root.insert("audioMode".into(), MetadataValue::Object(audio_map));

        let angles = self
            .angles
            .iter()
            .map(|a| {
                let mut m = BTreeMap::new();
                m.insert(
                    "angleIndex".into(),
                    MetadataValue::Number(a.angle_index as f64),
                );
                m.insert("label".into(), MetadataValue::String(a.label.clone()));
                m.insert("mediaId".into(), MetadataValue::String(a.media_id.clone()));
                m.insert(
                    "syncOffsetFrames".into(),
                    MetadataValue::Number(a.sync_offset_frames as f64),
                );
                m.insert(
                    "sourceStartFrames".into(),
                    MetadataValue::Number(a.source_start_frames as f64),
                );
                if let Some(dur) = a.source_duration_frames {
                    m.insert(
                        "sourceDurationFrames".into(),
                        MetadataValue::Number(dur as f64),
                    );
                }
                if let Some(fps) = a.source_fps {
                    m.insert("sourceFps".into(), MetadataValue::Number(fps));
                }
                m.insert("audioEnabled".into(), MetadataValue::Bool(a.audio_enabled));
                if let Some(conf) = a.confidence {
                    m.insert("confidence".into(), MetadataValue::Number(conf));
                }
                MetadataValue::Object(m)
            })
            .collect();
        root.insert("angles".into(), MetadataValue::Array(angles));

        let cuts = self
            .cuts
            .iter()
            .map(|c| {
                let mut m = BTreeMap::new();
                m.insert(
                    "timelineFrame".into(),
                    MetadataValue::Number(c.timeline_frame as f64),
                );
                m.insert(
                    "angleIndex".into(),
                    MetadataValue::Number(c.angle_index as f64),
                );
                MetadataValue::Object(m)
            })
            .collect();
        root.insert("cuts".into(), MetadataValue::Array(cuts));

        MetadataValue::Object(root)
    }

    /// Decodes a [`MulticamSequence`] from a [`MetadataValue`] stored under [`MULTICAM_METADATA_KEY`].
    pub fn from_metadata(meta: &MetadataValue) -> Result<Self, String> {
        let id = meta
            .get("id")
            .and_then(MetadataValue::as_str)
            .ok_or_else(|| "multicam metadata missing string `id`".to_owned())?
            .to_owned();
        let name = meta
            .get("name")
            .and_then(MetadataValue::as_str)
            .unwrap_or(&id)
            .to_owned();
        let active_angle = meta
            .get("activeAngle")
            .and_then(MetadataValue::as_f64)
            .map_or(0, |v| v.max(0.0).round() as usize);
        let sync_method = match meta.get("syncMethod").and_then(MetadataValue::as_str) {
            Some("timecode") => MulticamSyncMethod::Timecode,
            Some("manual") => MulticamSyncMethod::Manual,
            _ => MulticamSyncMethod::Audio,
        };
        let audio_mode = match meta
            .get("audioMode")
            .and_then(|v| v.get("mode"))
            .and_then(MetadataValue::as_str)
        {
            Some("lockedAngle") => {
                let angle_index = meta
                    .get("audioMode")
                    .and_then(|v| v.get("angleIndex"))
                    .and_then(MetadataValue::as_f64)
                    .map_or(0, |v| v.max(0.0).round() as usize);
                MulticamAudioMode::LockedAngle { angle_index }
            }
            _ => MulticamAudioMode::FollowVideo,
        };

        let Some(MetadataValue::Array(raw_angles)) = meta.get("angles") else {
            return Err("multicam metadata missing array `angles`".into());
        };
        let mut angles = Vec::with_capacity(raw_angles.len());
        for (idx, item) in raw_angles.iter().enumerate() {
            let angle_index = item
                .get("angleIndex")
                .and_then(MetadataValue::as_f64)
                .map_or(idx, |v| v.max(0.0).round() as usize);
            let label = item
                .get("label")
                .and_then(MetadataValue::as_str)
                .map_or_else(|| format!("Angle {}", idx + 1), str::to_owned);
            let media_id = item
                .get("mediaId")
                .and_then(MetadataValue::as_str)
                .ok_or_else(|| format!("multicam angle {idx} missing `mediaId`"))?
                .to_owned();
            let sync_offset_frames = item
                .get("syncOffsetFrames")
                .and_then(MetadataValue::as_f64)
                .map_or(0, |v| v.round() as i64);
            let source_start_frames = item
                .get("sourceStartFrames")
                .and_then(MetadataValue::as_f64)
                .map_or(0, |v| v.round() as i64);
            let source_duration_frames = item
                .get("sourceDurationFrames")
                .and_then(MetadataValue::as_f64)
                .map(|v| v.round() as i64);
            let source_fps = item.get("sourceFps").and_then(MetadataValue::as_f64);
            let audio_enabled = item
                .get("audioEnabled")
                .and_then(MetadataValue::as_bool)
                .unwrap_or(true);
            let confidence = item.get("confidence").and_then(MetadataValue::as_f64);
            angles.push(MulticamAngle {
                angle_index,
                label,
                media_id,
                sync_offset_frames,
                source_start_frames,
                source_duration_frames,
                source_fps,
                audio_enabled,
                confidence,
            });
        }

        let mut cuts = Vec::new();
        if let Some(MetadataValue::Array(raw_cuts)) = meta.get("cuts") {
            for item in raw_cuts {
                let timeline_frame = item
                    .get("timelineFrame")
                    .and_then(MetadataValue::as_f64)
                    .map_or(0, |v| v.round() as i64);
                let angle_index = item
                    .get("angleIndex")
                    .and_then(MetadataValue::as_f64)
                    .map_or(0, |v| v.max(0.0).round() as usize);
                cuts.push(MulticamCut {
                    timeline_frame,
                    angle_index,
                });
            }
        }

        let mut seq = Self {
            id,
            name,
            angles,
            cuts,
            audio_mode,
            sync_method,
            active_angle,
        };
        seq.normalize_cuts();
        seq.validate()?;
        Ok(seq)
    }

    /// Reads the multicam sequence attached to a layer's `metadata`, if present.
    pub fn from_layer_metadata(metadata: Option<&MetadataValue>) -> Result<Option<Self>, String> {
        let Some(meta) = metadata else {
            return Ok(None);
        };
        let Some(mc) = meta.get(MULTICAM_METADATA_KEY) else {
            return Ok(None);
        };
        Self::from_metadata(mc).map(Some)
    }

    /// Writes this multicam sequence into a layer's `metadata` map without clobbering sibling keys.
    pub fn write_to_layer_metadata(&self, metadata: &mut Option<MetadataValue>) {
        let mut map = match metadata.take() {
            Some(MetadataValue::Object(existing)) => existing,
            _ => BTreeMap::new(),
        };
        map.insert(MULTICAM_METADATA_KEY.into(), self.to_metadata());
        *metadata = Some(MetadataValue::Object(map));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_sequence() -> MulticamSequence {
        MulticamSequence {
            id: "mc-1".into(),
            name: "Interview Multicam".into(),
            angles: vec![
                MulticamAngle {
                    angle_index: 0,
                    label: "Cam A".into(),
                    media_id: "m-a".into(),
                    sync_offset_frames: 0,
                    source_start_frames: 0,
                    source_duration_frames: Some(1800),
                    source_fps: Some(59.94),
                    audio_enabled: true,
                    confidence: Some(1.0),
                },
                MulticamAngle {
                    angle_index: 1,
                    label: "Cam B".into(),
                    media_id: "m-b".into(),
                    sync_offset_frames: 47,
                    source_start_frames: 10,
                    source_duration_frames: Some(1800),
                    source_fps: Some(59.94),
                    audio_enabled: true,
                    confidence: Some(0.98),
                },
                MulticamAngle {
                    angle_index: 2,
                    label: "Cam C".into(),
                    media_id: "m-c".into(),
                    sync_offset_frames: -15,
                    source_start_frames: 0,
                    source_duration_frames: Some(1800),
                    source_fps: Some(59.94),
                    audio_enabled: false,
                    confidence: Some(0.95),
                },
            ],
            cuts: Vec::new(),
            audio_mode: MulticamAudioMode::FollowVideo,
            sync_method: MulticamSyncMethod::Audio,
            active_angle: 0,
        }
    }

    #[test]
    fn out_of_order_cuts_sort_and_coalesce_same_frame() {
        let mut seq = sample_sequence();
        seq.record_cut(120, 2).expect("cut at 120");
        seq.record_cut(40, 1).expect("cut at 40");
        seq.record_cut(80, 0).expect("cut at 80");
        seq.record_cut(40, 2).expect("coalesce cut at 40");

        assert_eq!(
            seq.cuts,
            vec![
                MulticamCut {
                    timeline_frame: 40,
                    angle_index: 2,
                },
                MulticamCut {
                    timeline_frame: 80,
                    angle_index: 0,
                },
                MulticamCut {
                    timeline_frame: 120,
                    angle_index: 2,
                },
            ]
        );
        assert_eq!(seq.active_angle_at(0), 0);
        assert_eq!(seq.active_angle_at(39), 0);
        assert_eq!(seq.active_angle_at(40), 2);
        assert_eq!(seq.active_angle_at(79), 2);
        assert_eq!(seq.active_angle_at(80), 0);
        assert_eq!(seq.active_angle_at(150), 2);
    }

    #[test]
    fn roll_cut_refines_within_neighbor_bounds() {
        let mut seq = sample_sequence();
        seq.record_cut(50, 1).expect("cut 0");
        seq.record_cut(100, 2).expect("cut 1");

        seq.roll_cut(0, 65, 0, 200).expect("roll cut 0 right");
        assert_eq!(seq.cuts[0].timeline_frame, 65);

        assert!(
            seq.roll_cut(0, 100, 0, 200).is_err(),
            "cannot cross next cut"
        );
        assert!(
            seq.roll_cut(1, 65, 0, 200).is_err(),
            "cannot cross previous cut"
        );
        assert!(
            seq.roll_cut(1, 200, 0, 200).is_err(),
            "cannot move past clip end"
        );
    }

    #[test]
    fn segments_compute_frame_exact_source_ranges_with_offsets() {
        let mut seq = sample_sequence();
        seq.record_cut(50, 1).expect("cut 50");
        seq.record_cut(120, 2).expect("cut 120");

        let segs = seq.segments(20, 180).expect("segments");
        assert_eq!(
            segs,
            vec![
                // [20, 50) -> local [0, 30), angle 0 (offset 0, start 0)
                MulticamSegment {
                    from: 20,
                    duration_in_frames: 30,
                    angle_index: 0,
                    source_start_frames: 0,
                    source_end_frames: 30,
                },
                // [50, 120) -> local [30, 100), angle 1 (offset +47, start 10) => 10 + 30 + 47 = 87
                MulticamSegment {
                    from: 50,
                    duration_in_frames: 70,
                    angle_index: 1,
                    source_start_frames: 87,
                    source_end_frames: 157,
                },
                // [120, 200) -> local [100, 180), angle 2 (offset -15, start 0) => 0 + 100 - 15 = 85
                MulticamSegment {
                    from: 120,
                    duration_in_frames: 80,
                    angle_index: 2,
                    source_start_frames: 85,
                    source_end_frames: 165,
                },
            ]
        );
    }

    #[test]
    fn metadata_round_trip_is_lossless() {
        let mut seq = sample_sequence();
        seq.audio_mode = MulticamAudioMode::LockedAngle { angle_index: 1 };
        seq.record_cut(30, 1).expect("cut");
        seq.record_cut(90, 2).expect("cut");

        let mut layer_meta = None;
        seq.write_to_layer_metadata(&mut layer_meta);
        let decoded = MulticamSequence::from_layer_metadata(layer_meta.as_ref())
            .expect("decode")
            .expect("some multicam");
        assert_eq!(decoded, seq);
    }
}
