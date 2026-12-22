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
pub(crate) use timeline::validate_timeline;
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

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::hash::{Hash, Hasher};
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

    pub fn stabilized_clips(&self) -> Vec<(String, f64, StabilizationSettings)> {
        self.stabilized_clips_from(0)
    }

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
            format!("{:?}", layer.transform_3d).hash(hasher);
            if let Some(mat) = &layer.material_3d {
                format!("{mat:?}").hash(hasher);
            }
            format!("{:?}", timeline.extrusions.get(&layer.id)).hash(hasher);
            layer.collapse_transformations.hash(hasher);
            format!("{:?}", layer.layer_styles).hash(hasher);
            layer.is_guide.hash(hasher);
            format!("{:?}", layer.auto_orient).hash(hasher);
            layer.time_remap.map(f64::to_bits).hash(hasher);
            layer.blend_mode.hash(hasher);
            format!("{:?}", layer.effects).hash(hasher);
            format!("{:?}", layer.parent).hash(hasher);
            format!("{:?}", layer.motion_layers).hash(hasher);
            format!("{:?}", layer.motion_modifiers).hash(hasher);
            format!("{:?}", layer.pin).hash(hasher);
            format!("{:?}", layer.live).hash(hasher);
            format!("{:?}", layer.live_effects).hash(hasher);
            layer.fade_in_seconds.to_bits().hash(hasher);
            layer.fade_out_seconds.to_bits().hash(hasher);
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
                    fit,
                    ..
                } => {
                    resolved_media(media_id).hash(hasher);
                    format!(
                        "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
                        clip,
                        input_color,
                        look,
                        stabilization,
                        motion_blur,
                        shadow_pieces,
                        shadow_ranges,
                        fit
                    )
                    .hash(hasher);
                }
                Content::Image { media_id, .. } | Content::Lottie { media_id, .. } => {
                    resolved_media(media_id).hash(hasher);
                    format!("{:?}", layer.content).hash(hasher);
                }
                Content::GltfModel(model) => {
                    resolved_media(&model.media_id).hash(hasher);
                    format!("{:?}", model).hash(hasher);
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
                    if comp.timeline.scene_3d != Scene3dSettings::default() {
                        format!("{:?}", comp.timeline.scene_3d).hash(h);
                    }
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
            if self.working_format != WorkingFormat::Float16 {
                self.working_format.hash(h);
            }
            if let Some(color) = &self.color_management {
                color.hash(h);
            }
            if self.timeline.scene_3d != Scene3dSettings::default() {
                format!("{:?}", self.timeline.scene_3d).hash(h);
            }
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
        for light in &self.timeline.lights {
            let kf = self.timeline.keyframes.get(&light.id);
            let h = hash_of(&|hasher| {
                "light3d".hash(hasher);
                format!("{light:?}").hash(hasher);
                if let Some(k) = kf {
                    format!("{k:?}").hash(hasher);
                }
            });
            push_span(light.from, light.duration_in_frames, h);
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
