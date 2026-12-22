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
    Scene3dCameraState, Scene3dMotionBlurSettings, Scene3dSettings, ShadowPiece, ShadowRange,
    Sky3dKind, Sky3dSettings, StabilizationSettings, Timeline, TimelineMarker, TrackMatte,
    TrackMatteMode, Transform3D, TransitionDraw, TriangleDirection, WorkingFormat,
};

#[derive(Clone, Debug, PartialEq)]
pub struct UpcomingVideoClip {
    pub layer_id: String,
    pub media_id: String,
    pub from_frame: i64,
    pub start_seconds: f64,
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

    pub fn stabilized_clips(&self) -> Vec<StabilizedClip> {
        self.stabilized_clips_from(0)
    }

    pub fn stabilized_clips_from(&self, playhead: i64) -> Vec<StabilizedClip> {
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
                upcoming.push((media_id, fps, self.frame_size_of(None), settings));
            } else {
                passed.push((media_id, fps, self.frame_size_of(None), settings));
            }
            let _ = from;
        }
        upcoming.extend(passed);

        let mut comp_entries: Vec<(&String, &Composition)> = self.compositions.iter().collect();
        comp_entries.sort_by(|a, b| a.0.cmp(b.0));
        for (id, comp) in comp_entries {
            let frame_size = self.frame_size_of(Some(id));
            upcoming.extend(
                collect(&comp.timeline, comp.fps)
                    .into_iter()
                    .map(|(_, _, media_id, fps, settings)| (media_id, fps, frame_size, settings)),
            );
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

    pub fn visual_frame_hashes(
        &self,
        render_size: (u32, u32),
        effective_media: &HashMap<String, PathBuf>,
    ) -> Vec<u64> {
        crate::render_plan::visual_frame_hashes(self, render_size, effective_media)
    }
}
