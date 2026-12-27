mod audio;
pub mod collect;
pub mod io;
mod media_needs;
#[cfg(test)]
mod tests;
mod timeline;
pub(crate) mod types;

pub use collect::{
    CollectedExtraAsset, ExtraAssetKind, InlineCubeLut, MediaTrimUsage, TrimmedMediaOffset,
};
pub use io::{ReadMemo, merge_non_engine_metadata, merge_non_engine_metadata_overlay};
pub use media_needs::NeededMedia;
pub(crate) use timeline::{Material3dIneligible, validate_timeline};
pub use types::{
    AdjustmentLayer, AutoOrientMode, Camera3D, CameraDepthOfField, CameraNodeMode,
    CameraViewPreset, ClipLook, ColorManagement, Composition, Content, Controller,
    CustomCameraOrbit, Draw, EmbeddedAudio, ExtrusionBevelStyle, ExtrusionDirection,
    ExtrusionMaterial, ExtrusionSettings, Fog3dMode, Fog3dSettings, GltfModelRef, Layer,
    LayerMaterial3D, LayerStyle, Light3D, Light3DKind, LightFalloff, MaskBooleanMode, MaskLayer,
    MaskShapeKind, MaskVertex, MediaFit, MetadataValue, MotionBlurSpec, Project, ResolvedLight3D,
    Scene3dCameraState, Scene3dMotionBlurSettings, Scene3dSettings, ShadowPatch, ShadowPiece,
    ShadowRange, Sky3dKind, Sky3dSettings, StabilizationSettings, Timeline, TimelineMarker,
    TrackMatte, TrackMatteMode, Transform3D, TransitionDraw, TriangleDirection, WorkingFormat,
};

#[derive(Clone, Debug, PartialEq)]
pub struct UpcomingVideoClip {
    pub layer_id: String,
    pub media_id: String,
    pub from_frame: i64,
    pub start_seconds: f64,
    pub shadow_piece: Option<ShadowPiece>,
    pub source_fps: f64,
}

/// Resolves the newest shadow piece covering `source_frame_idx`, preferring pieces whose `job_id`
/// matches a covering [`ShadowRange`]. Shared by rendering and lookahead prewarm.
pub fn resolve_shadow_piece_index(
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_frame_idx: i64,
) -> Option<usize> {
    let mut newest_covering: Option<usize> = None;
    for (idx, piece) in shadow_pieces.iter().enumerate().rev() {
        let piece_frame = source_frame_idx - piece.start_frame;
        if piece_frame < 0 || piece_frame >= piece.frames {
            continue;
        }
        if !piece.job_id.is_empty()
            && shadow_ranges.iter().any(|r| {
                r.job_id == piece.job_id
                    && r.start_frame <= source_frame_idx
                    && source_frame_idx < r.end_frame
            })
        {
            return Some(idx);
        }
        if newest_covering.is_none() {
            newest_covering = Some(idx);
        }
    }
    newest_covering
}

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;

pub const SCHEMA_VERSION: &str = "2.1";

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

/// A [`Project`] whose Motion Graphics Template instances have been expanded into compositions
/// (`crate::template::expand`). Export and render entry points accept `RenderProject` rather than
/// raw [`Project`], enforcing template expansion at compile time.
#[derive(Clone, Debug)]
pub struct RenderProject(Project);

impl RenderProject {
    /// Expands Motion Graphics Template instances and wraps the resulting project for rendering.
    pub fn from_project(project: Project) -> Self {
        Self(crate::template::expand(&project).unwrap_or(project))
    }

    /// Parses project JSON and expands Motion Graphics Template instances for rendering.
    pub fn parse(json: &str) -> Result<Self, ProjectError> {
        Project::parse(json).map(Self::from_project)
    }

    /// Wraps a single-clip media viewer project directly without running template expansion.
    ///
    /// Only for synthetic single-clip media viewer projects that carry no Motion Graphics
    /// Templates.
    pub fn from_already_expanded_media_viewer(project: Project) -> Self {
        debug_assert!(
            project.compositions.is_empty(),
            "media viewer project must not contain compositions or Motion Graphics Templates"
        );
        Self(project)
    }

    pub fn project(&self) -> &Project {
        &self.0
    }

    pub fn into_inner(self) -> Project {
        self.0
    }
}

impl std::ops::Deref for RenderProject {
    type Target = Project;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<Project> for RenderProject {
    fn as_ref(&self) -> &Project {
        &self.0
    }
}

/// A stabilized clip: its media, source rate, the size of the frame it is placed in, and its settings.
pub type StabilizedClip = (String, f64, (u32, u32), StabilizationSettings);

impl Project {
    pub fn parse(json: &str) -> Result<Self, ProjectError> {
        io::parse_project(json)
    }

    pub fn to_json(&self) -> Result<String, ProjectError> {
        io::serialize_project(self)
    }

    /// Expands Motion Graphics Template instances and returns a [`RenderProject`] ready for
    /// export or playback rendering.
    pub fn into_render(self) -> RenderProject {
        RenderProject::from_project(self)
    }

    /// The project as it draws: Motion Graphics Template instances expanded into their own
    /// compositions (`template::expand`). Every renderer reads projects through [`RenderProject`].
    pub fn for_render(self) -> Self {
        self.into_render().into_inner()
    }

    /// `parse` then `for_render`.
    pub fn parse_for_render(json: &str) -> Result<Self, ProjectError> {
        RenderProject::parse(json).map(RenderProject::into_inner)
    }

    /// Return a project projection scoped to either the root timeline (`None`) or the named
    /// sub-composition's canvas dimensions, fps, and timeline for viewport preview rendering.
    pub fn project_for_viewport(&self, composition_id: Option<&str>) -> Result<Self, ProjectError> {
        let Some(comp_id) = composition_id else {
            return Ok(self.clone());
        };
        let comp = self
            .compositions
            .get(comp_id)
            .ok_or_else(|| refuse(format!("the composition `{comp_id}` is not there")))?;
        let mut projected = self.clone();
        if comp.width.is_finite() && comp.width >= 1.0 {
            projected.width = comp.width.round() as u32;
        }
        if comp.height.is_finite() && comp.height >= 1.0 {
            projected.height = comp.height.round() as u32;
        }
        if comp.fps.is_finite() && comp.fps > 0.0 {
            projected.fps = comp.fps;
        }
        if let Some(bg) = comp.background {
            projected.background = bg;
        }
        projected.bus_audio_eq = comp.bus_audio_eq.clone();
        projected.timeline = comp.timeline.clone();
        if comp.duration_in_frames > 0 {
            projected.timeline.last_end = projected.timeline.last_end.max(comp.duration_in_frames);
        }
        Ok(projected)
    }

    pub(super) fn refuse_cycles(&self) -> Result<(), ProjectError> {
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

    /// The frame clips are placed in: the composition named `comp`, or the project's own. A stabilized clip is
    /// reframed to it, so a vertical composition inside a wide project gets a vertical picture.
    pub fn frame_size_of(&self, comp: Option<&str>) -> (u32, u32) {
        match comp.and_then(|id| self.compositions.get(id)) {
            Some(c) => (
                c.width.round().max(1.0) as u32,
                c.height.round().max(1.0) as u32,
            ),
            None => (self.width, self.height),
        }
    }

    /// Target output aspect/size passed to the clip stabilizer by rendering, retiming, and
    /// prewarming. Uses the enclosing composition's canvas when `keep_full_frame` is false, or
    /// `(0, 0)` when `keep_full_frame` is true so the stabilizer keeps the source's full upright
    /// aspect ratio.
    pub fn stabilization_target_size(
        &self,
        comp: Option<&str>,
        settings: &StabilizationSettings,
    ) -> (u32, u32) {
        if settings.keep_full_frame {
            (0, 0)
        } else {
            self.frame_size_of(comp)
        }
    }

    pub fn stabilized_clips(&self) -> Vec<StabilizedClip> {
        self.stabilized_clips_from(0)
    }

    pub fn stabilized_clips_from(&self, playhead: i64) -> Vec<StabilizedClip> {
        let collect = |timeline: &Timeline,
                       default_fps: f64|
         -> Vec<(i64, i64, String, f64, StabilizationSettings)> {
            let mut items = Vec::new();
            for layer in &timeline.layers {
                if !layer.enabled {
                    continue;
                }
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
            let target_size = self.stabilization_target_size(None, &settings);
            if end > playhead {
                upcoming.push((media_id, fps, target_size, settings));
            } else {
                passed.push((media_id, fps, target_size, settings));
            }
            let _ = from;
        }
        upcoming.extend(passed);

        let mut comp_entries: Vec<(&String, &Composition)> = self.compositions.iter().collect();
        comp_entries.sort_by(|a, b| a.0.cmp(b.0));
        for (id, comp) in comp_entries {
            upcoming.extend(collect(&comp.timeline, comp.fps).into_iter().map(
                |(_, _, media_id, fps, settings)| {
                    let target_size = self.stabilization_target_size(Some(id), &settings);
                    (media_id, fps, target_size, settings)
                },
            ));
        }
        upcoming
    }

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
        let mut results = Vec::new();
        let mut visited = HashSet::new();
        self.collect_upcoming_in_timeline(
            &self.timeline,
            self.fps,
            frame,
            max_from,
            frame,
            false,
            &mut visited,
            &mut results,
        );
        results.sort_by(|a, b| {
            a.from_frame
                .cmp(&b.from_frame)
                .then_with(|| a.layer_id.cmp(&b.layer_id))
        });
        let mut seen = HashSet::new();
        results.retain(|c| seen.insert((c.layer_id.clone(), c.media_id.clone())));
        results.truncate(limit);
        results
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_upcoming_in_timeline(
        &self,
        timeline: &Timeline,
        timeline_fps: f64,
        local_frame: i64,
        local_max_from: i64,
        root_origin: i64,
        include_active_at_start: bool,
        visited: &mut HashSet<String>,
        out: &mut Vec<UpcomingVideoClip>,
    ) {
        let visible_tracks: HashSet<&str> = timeline
            .tracks
            .iter()
            .filter(|t| t.visible)
            .map(|t| t.id.as_str())
            .collect();
        let root_ratio = if timeline_fps.is_finite() && timeline_fps > 0.0 {
            self.fps / timeline_fps
        } else {
            1.0
        };
        let to_root_frame = |local_target: i64| -> i64 {
            let delta = local_target.saturating_sub(local_frame);
            root_origin.saturating_add((delta as f64 * root_ratio).round() as i64)
        };

        for layer in &timeline.layers {
            if !layer.enabled || !visible_tracks.contains(layer.track_id.as_str()) {
                continue;
            }
            let layer_end = layer.from.saturating_add(layer.duration_in_frames);
            match &layer.content {
                Content::Video {
                    media_id,
                    clip,
                    motion_blur,
                    shadow_pieces,
                    shadow_ranges,
                    ..
                } => {
                    let sample_at = if include_active_at_start
                        && layer.from <= local_frame
                        && local_frame < layer_end
                    {
                        Some((local_frame, root_origin))
                    } else if layer.from > local_frame && layer.from <= local_max_from {
                        Some((layer.from, to_root_frame(layer.from)))
                    } else {
                        None
                    };
                    let Some((eval_frame, root_from)) = sample_at else {
                        continue;
                    };
                    let src_idx =
                        crate::timeline::video::source_frame(clip, eval_frame, timeline_fps);
                    let first_idx = if motion_blur
                        .as_ref()
                        .is_some_and(|mb| mb.shutter_degrees > 0.0)
                    {
                        src_idx.saturating_sub(1)
                    } else {
                        src_idx
                    };
                    let source_fps = clip.source_fps.unwrap_or(timeline_fps).max(1.0);
                    let source_rate = crate::time::to_rate(source_fps);
                    let start_seconds =
                        crate::timeline::video::frame_seconds(source_rate, first_idx);
                    let shadow_piece =
                        resolve_shadow_piece_index(shadow_pieces, shadow_ranges, first_idx)
                            .map(|idx| shadow_pieces[idx].clone());
                    out.push(UpcomingVideoClip {
                        layer_id: layer.id.clone(),
                        media_id: media_id.clone(),
                        from_frame: root_from,
                        start_seconds,
                        shadow_piece,
                        source_fps,
                    });
                }
                Content::Composition { id, .. } => {
                    if layer.from > local_max_from || layer_end <= local_frame {
                        continue;
                    }
                    let Some(comp) = self.compositions.get(id) else {
                        continue;
                    };
                    if !visited.insert(id.clone()) {
                        continue;
                    }
                    let window_end_parent = local_max_from.min(layer_end.saturating_sub(1));
                    if layer.from > local_frame {
                        if let Some(child_entry) =
                            crate::timeline::precomp::nested_frame_for_timeline(
                                timeline,
                                layer,
                                comp,
                                layer.from,
                                timeline_fps,
                            )
                        {
                            let child_end = crate::timeline::precomp::nested_frame_for_timeline(
                                timeline,
                                layer,
                                comp,
                                window_end_parent,
                                timeline_fps,
                            )
                            .unwrap_or(child_entry)
                            .max(child_entry);
                            self.collect_upcoming_in_timeline(
                                &comp.timeline,
                                comp.fps,
                                child_entry,
                                child_end,
                                to_root_frame(layer.from),
                                true,
                                visited,
                                out,
                            );
                        }
                    } else if let Some(child_now) =
                        crate::timeline::precomp::nested_frame_for_timeline(
                            timeline,
                            layer,
                            comp,
                            local_frame,
                            timeline_fps,
                        )
                    {
                        let child_end = crate::timeline::precomp::nested_frame_for_timeline(
                            timeline,
                            layer,
                            comp,
                            window_end_parent,
                            timeline_fps,
                        )
                        .unwrap_or(child_now);
                        if child_end > child_now || include_active_at_start {
                            self.collect_upcoming_in_timeline(
                                &comp.timeline,
                                comp.fps,
                                child_now,
                                child_end.max(child_now),
                                root_origin,
                                include_active_at_start,
                                visited,
                                out,
                            );
                        }
                    }
                    visited.remove(id);
                }
                _ => {}
            }
        }
    }

    pub fn visual_frame_hashes(
        &self,
        render_size: (u32, u32),
        effective_media: &HashMap<String, PathBuf>,
    ) -> Vec<u64> {
        crate::render_plan::visual_frame_hashes(self, render_size, effective_media)
    }
}

#[cfg(test)]
mod enabled_prewarm_tests {
    use super::*;

    #[test]
    fn upcoming_and_stabilized_clips_skip_disabled_layers() {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1920, "height": 1080, "fps": 30}},
                "media": {{"m1": "a.mp4", "m2": "b.mp4"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "items": []}}],
                    "items": [
                        {{
                            "id": "v-disabled", "type": "video", "trackId": "t0", "from": 10, "durationInFrames": 30,
                            "mediaId": "m1", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "enabled": false,
                            "stabilization": {{"enabled": true, "method": "Default", "fov": 1.0}}
                        }},
                        {{
                            "id": "v-enabled", "type": "video", "trackId": "t0", "from": 45, "durationInFrames": 30,
                            "mediaId": "m2", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "enabled": true,
                            "stabilization": {{"enabled": true, "method": "Default", "fov": 1.0}}
                        }}
                    ],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        );
        let project = Project::parse(&json).expect("parse");

        let upcoming = project.upcoming_video_clips(0, 90, 4);
        assert_eq!(upcoming.len(), 1);
        assert_eq!(upcoming[0].layer_id, "v-enabled");
        assert_eq!(upcoming[0].media_id, "m2");

        let stabilized = project.stabilized_clips_from(0);
        assert_eq!(stabilized.len(), 1);
        assert_eq!(stabilized[0].0, "m2");
    }
}
