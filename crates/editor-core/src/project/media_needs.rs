use super::types::{Content, Layer, Project, Sky3dKind, Timeline};
use crate::timeline::precomp;
use std::collections::{BTreeSet, HashSet};

/// Media IDs a project needs to render a frame (or across all frames).
///
/// Returned by [`Project::needed_media_at`] and [`Project::needed_media`] so every
/// single-frame renderer (CLI `render`, `EngineApi::render_frame_rgba`, native bridge
/// `render_project_frame` / thumbnails) shares one authoritative discovery walk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NeededMedia {
    /// Video media IDs (`Content::Video`).
    pub videos: BTreeSet<String>,
    /// Still-image layer media IDs (`Content::Image`).
    pub images: BTreeSet<String>,
    /// 3D sky panorama image media IDs (`timeline.scene3d.sky.mediaId` when `kind == Image`).
    pub sky_images: BTreeSet<String>,
    /// Lottie animation media IDs (`Content::Lottie`).
    pub lotties: BTreeSet<String>,
    /// 3D glTF model media IDs (`Content::GltfModel`).
    pub gltfs: BTreeSet<String>,
}

impl NeededMedia {
    /// Deduplicated iterator over all still-image media IDs (`images` and `sky_images`).
    pub fn all_images(&self) -> impl Iterator<Item = &str> {
        self.images.union(&self.sky_images).map(String::as_str)
    }
}

fn expand_for_motion_blur(tl: &Timeline, range: (i64, i64)) -> (i64, i64) {
    let Some(mb) = tl.scene_3d.motion_blur.as_ref() else {
        return range;
    };
    if !mb.shutter_degrees.is_finite() || mb.shutter_degrees <= 0.0 {
        return range;
    }
    let phase = if mb.shutter_phase.is_finite() {
        mb.shutter_phase
    } else {
        -0.5 * mb.shutter_degrees
    };
    let min_off = (phase / 360.0).floor() as i64;
    let max_off = ((phase + mb.shutter_degrees) / 360.0).ceil() as i64;
    (
        range.0.saturating_add(min_off.min(0)),
        range.1.saturating_add(max_off.max(0)),
    )
}

fn layer_covers_range(layer: &Layer, lo: i64, hi: i64) -> bool {
    layer.duration_in_frames > 0
        && layer.from <= hi
        && layer.from.saturating_add(layer.duration_in_frames) > lo
}

fn collect_timeline(
    project: &Project,
    tl: &Timeline,
    fps: f64,
    frame_range: Option<(i64, i64)>,
    ancestors: &mut HashSet<String>,
    out: &mut NeededMedia,
) {
    let expanded = frame_range.map(|r| expand_for_motion_blur(tl, r));

    if let Some(sky) = tl.scene_3d.sky.as_ref()
        && sky.kind == Sky3dKind::Image
        && let Some(mid) = sky.media_id.as_deref()
        && !mid.is_empty()
    {
        out.sky_images.insert(mid.to_owned());
    }

    let mut included: Vec<&Layer> = Vec::new();
    let mut included_ids: HashSet<&str> = HashSet::new();

    match expanded {
        None => {
            for layer in &tl.layers {
                if layer.enabled && included_ids.insert(layer.id.as_str()) {
                    included.push(layer);
                }
            }
        }
        Some((lo, hi)) => {
            for layer in &tl.layers {
                if layer.enabled
                    && layer_covers_range(layer, lo, hi)
                    && included_ids.insert(layer.id.as_str())
                {
                    included.push(layer);
                }
            }
            let lo_f = lo as f64;
            let hi_end_f = hi.saturating_add(1) as f64;
            for w in &tl.windows {
                if w.start_frame < hi_end_f && w.end_frame > lo_f {
                    let t = &tl.transitions[w.transition];
                    for id in [&t.left_clip_id, &t.right_clip_id] {
                        if let Some(layer) = tl.layer(id)
                            && layer.enabled
                            && included_ids.insert(layer.id.as_str())
                        {
                            included.push(layer);
                        }
                    }
                }
            }
        }
    }

    // Transitively pull in enabled track-matte sources (including on hidden tracks).
    let mut cursor = 0;
    while cursor < included.len() {
        let layer = included[cursor];
        cursor += 1;
        if let Some((matte, _)) = tl.track_matte_of(layer)
            && matte.enabled
            && included_ids.insert(matte.id.as_str())
        {
            included.push(matte);
        }
    }

    for layer in included {
        match &layer.content {
            Content::Video { media_id, .. } if !media_id.is_empty() => {
                out.videos.insert(media_id.clone());
            }
            Content::Image { media_id, .. } if !media_id.is_empty() => {
                out.images.insert(media_id.clone());
            }
            Content::Lottie { media_id, .. } if !media_id.is_empty() => {
                out.lotties.insert(media_id.clone());
            }
            Content::GltfModel(model) if !model.media_id.is_empty() => {
                out.gltfs.insert(model.media_id.clone());
            }
            Content::Composition { id, .. } => {
                let Some(comp) = project.compositions.get(id) else {
                    continue;
                };
                if !ancestors.insert(id.clone()) {
                    continue;
                }
                let inner_range = match expanded {
                    None => None,
                    Some(_) if precomp::remaps_time(tl, layer) => None,
                    Some((lo, hi)) => {
                        let last = layer
                            .from
                            .saturating_add(layer.duration_in_frames.saturating_sub(1));
                        let c_lo = lo.max(layer.from);
                        let c_hi = hi.min(last);
                        if c_lo > c_hi {
                            // Included via transition/matte outside its direct span: play safe.
                            None
                        } else {
                            match (
                                precomp::natural_frame(layer, comp, c_lo - layer.from, fps),
                                precomp::natural_frame(layer, comp, c_hi - layer.from, fps),
                            ) {
                                (Some(f0), Some(f1)) => Some((
                                    f0.min(f1).saturating_sub(1),
                                    f0.max(f1).saturating_add(1),
                                )),
                                _ => None,
                            }
                        }
                    }
                };
                collect_timeline(
                    project,
                    &comp.timeline,
                    comp.fps,
                    inner_range,
                    ancestors,
                    out,
                );
                ancestors.remove(id);
            }
            _ => {}
        }
    }
}

impl Project {
    /// Lists every media ID needed to render `frame` (active layers, transitions, track-matte
    /// sources, motion-blur shutter neighbors, reachable nested compositions, and active 3D
    /// sky images).
    pub fn needed_media_at(&self, frame: i64) -> NeededMedia {
        let mut out = NeededMedia::default();
        let mut ancestors = HashSet::new();
        collect_timeline(
            self,
            &self.timeline,
            self.fps,
            Some((frame, frame)),
            &mut ancestors,
            &mut out,
        );
        out
    }

    /// Lists every media ID referenced anywhere in the root timeline or reachable compositions.
    pub fn needed_media(&self) -> NeededMedia {
        let mut out = NeededMedia::default();
        let mut ancestors = HashSet::new();
        collect_timeline(
            self,
            &self.timeline,
            self.fps,
            None,
            &mut ancestors,
            &mut out,
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::SCHEMA_VERSION;
    use serde_json::json;

    #[test]
    fn needed_media_at_includes_root_and_active_nested_sky_and_filters_inactive_frames() {
        let j = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "needs",
            "name": "needs",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "media": {
                "sky_root": "root_sky.png",
                "sky_sub": "sub_sky.png",
                "img_early": "early.png",
                "img_late": "late.png",
                "img_matte": "matte.png",
                "vid_sub": "sub.mp4"
            },
            "timeline": {
                "tracks": [
                    { "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] },
                    { "id": "t1", "kind": "video", "order": 1, "visible": false, "items": [] }
                ],
                "items": [
                    {
                        "id": "i0", "type": "image", "trackId": "t0", "mediaId": "img_early",
                        "from": 0, "durationInFrames": 10,
                        "trackMatte": { "layerId": "m0", "mode": "alpha" }
                    },
                    {
                        "id": "m0", "type": "image", "trackId": "t1", "mediaId": "img_matte",
                        "from": 0, "durationInFrames": 10
                    },
                    {
                        "id": "i1", "type": "image", "trackId": "t0", "mediaId": "img_late",
                        "from": 50, "durationInFrames": 10
                    },
                    {
                        "id": "c0", "type": "composition", "trackId": "t0",
                        "compositionId": "sub", "compositionWidth": 320, "compositionHeight": 180,
                        "from": 20, "durationInFrames": 20
                    }
                ],
                "scene3d": { "sky": { "kind": "image", "mediaId": "sky_root" } },
                "transitions": [],
                "keyframes": [],
                "compositions": [{
                    "id": "sub", "name": "Sub", "width": 320, "height": 180, "fps": 30, "durationInFrames": 20,
                    "tracks": [{ "id": "st0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                    "items": [{
                        "id": "sv0", "type": "video", "trackId": "st0", "mediaId": "vid_sub",
                        "from": 0, "durationInFrames": 20, "sourceFps": 30, "sourceDuration": 20
                    }],
                    "scene3d": { "sky": { "kind": "image", "mediaId": "sky_sub" } },
                    "transitions": [], "keyframes": []
                }]
            }
        });
        let project = Project::parse(&j.to_string()).expect("parse");

        let at_0 = project.needed_media_at(0);
        assert!(at_0.sky_images.contains("sky_root"));
        assert!(at_0.images.contains("img_early"));
        assert!(at_0.images.contains("img_matte"));
        assert!(!at_0.images.contains("img_late"));
        assert!(!at_0.sky_images.contains("sky_sub"));
        assert!(!at_0.videos.contains("vid_sub"));

        let at_25 = project.needed_media_at(25);
        assert!(at_25.sky_images.contains("sky_root"));
        assert!(at_25.sky_images.contains("sky_sub"));
        assert!(at_25.videos.contains("vid_sub"));
        assert!(!at_25.images.contains("img_early"));
    }

    #[test]
    fn needed_media_at_ignores_sky_media_when_kind_is_solid() {
        let j = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "solid-sky",
            "name": "solid-sky",
            "metadata": { "width": 160, "height": 90, "fps": 30 },
            "media": { "unused_sky": "unused.png" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [],
                "scene3d": { "sky": { "kind": "solid", "color": [0.1, 0.2, 0.3], "mediaId": "unused_sky" } },
                "transitions": [], "keyframes": [], "compositions": []
            }
        });
        let project = Project::parse(&j.to_string()).expect("parse");
        let needs = project.needed_media_at(0);
        assert!(needs.sky_images.is_empty());
    }

    #[test]
    fn needed_media_at_includes_transition_and_motion_blur_neighbors() {
        let j = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "tr-mb",
            "name": "tr-mb",
            "metadata": { "width": 160, "height": 90, "fps": 30 },
            "media": { "a": "a.png", "b": "b.png", "c": "c.png" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [
                    { "id": "la", "type": "image", "trackId": "t0", "mediaId": "a", "from": 0, "durationInFrames": 10 },
                    { "id": "lb", "type": "image", "trackId": "t0", "mediaId": "b", "from": 10, "durationInFrames": 10 },
                    { "id": "lc", "type": "image", "trackId": "t0", "mediaId": "c", "from": 20, "durationInFrames": 10 }
                ],
                "transitions": [{
                    "id": "tr0", "type": "crossfade", "presentation": "fade", "timing": "linear",
                    "leftClipId": "la", "rightClipId": "lb", "trackId": "t0",
                    "durationInFrames": 6, "alignment": 0.5
                }],
                "scene3d": { "motionBlur": { "shutterDegrees": 360, "samples": 8 } },
                "keyframes": [], "compositions": []
            }
        });
        let project = Project::parse(&j.to_string()).expect("parse");
        // Frame 8 is inside transition [7, 13): both `a` and `b` must be included.
        let at_8 = project.needed_media_at(8);
        assert!(at_8.images.contains("a"));
        assert!(at_8.images.contains("b"));
        assert!(!at_8.images.contains("c"));
        // Frame 19 with 360-deg centred shutter covers [18, 20]: both `b` and `c` included.
        let at_19 = project.needed_media_at(19);
        assert!(at_19.images.contains("b"));
        assert!(at_19.images.contains("c"));
    }
}
