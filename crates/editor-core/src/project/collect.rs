use crate::project::types::{Content, Project, Timeline};
use crate::time::timeline_to_source_frames;
use crate::timeline::video::source_frame;
use std::collections::{BTreeMap, HashMap};

/// Aggregate source-frame range referenced for one media asset across the root timeline
/// and all compositions.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaTrimUsage {
    pub media_id: String,
    pub trimmable: bool,
    pub min_source_frame: i64,
    pub max_source_frame: i64,
    pub source_fps: f64,
}

/// Source-frame shift applied to a media asset when Collect Project Files trims it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrimmedMediaOffset {
    pub offset_frames: i64,
    pub new_duration_frames: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExtraAssetKind {
    Lut,
    Ocio,
    ShadowPiece,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedExtraAsset {
    pub kind: ExtraAssetKind,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineCubeLut {
    pub id: String,
    pub contents: String,
}

fn looks_like_file_path(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && !trimmed.contains('\n') && !trimmed.contains('\r')
}

fn merge_usage(
    out: &mut BTreeMap<String, MediaTrimUsage>,
    media_id: &str,
    trimmable: bool,
    min_frame: i64,
    max_frame: i64,
    source_fps: f64,
) {
    let fps = if source_fps.is_finite() && source_fps > 0.0 {
        source_fps
    } else {
        30.0
    };
    out.entry(media_id.to_owned())
        .and_modify(|existing| {
            existing.trimmable = existing.trimmable && trimmable;
            existing.min_source_frame = existing.min_source_frame.min(min_frame.max(0));
            existing.max_source_frame = existing.max_source_frame.max(max_frame.max(0));
            if (existing.source_fps - fps).abs() > 1e-3 {
                // Different clips declare conflicting source rates for the same media: play safe and full-copy.
                existing.trimmable = false;
            }
        })
        .or_insert_with(|| MediaTrimUsage {
            media_id: media_id.to_owned(),
            trimmable,
            min_source_frame: min_frame.max(0),
            max_source_frame: max_frame.max(0),
            source_fps: fps,
        });
}

fn scan_timeline_media(
    timeline: &Timeline,
    comp_fps: f64,
    out: &mut BTreeMap<String, MediaTrimUsage>,
) {
    if let Some(sky) = &timeline.scene_3d.sky
        && let Some(mid) = &sky.media_id
        && !mid.is_empty()
    {
        merge_usage(out, mid, false, 0, 0, comp_fps);
    }
    for layer in &timeline.layers {
        match &layer.content {
            Content::Image { media_id, .. } | Content::Lottie { media_id, .. } => {
                if !media_id.is_empty() {
                    merge_usage(out, media_id, false, 0, 0, comp_fps);
                }
            }
            Content::GltfModel(model) => {
                if !model.media_id.is_empty() {
                    merge_usage(out, &model.media_id, false, 0, 0, comp_fps);
                }
            }
            Content::Video {
                media_id,
                clip,
                shadow_pieces,
                shadow_ranges,
                ..
            } => {
                let src_fps = clip.source_fps.unwrap_or(comp_fps).max(1.0);
                if layer.time_remap.is_some()
                    || !shadow_pieces.is_empty()
                    || !shadow_ranges.is_empty()
                {
                    merge_usage(out, media_id, false, 0, 0, src_fps);
                    continue;
                }
                if clip.timing.speed_curve.is_some() {
                    let mut lo = i64::MAX;
                    let mut hi = 0i64;
                    let start = layer.from;
                    let end = layer.from.saturating_add(layer.duration_in_frames.max(1));
                    for f in start..end {
                        let sf = source_frame(clip, f, comp_fps).max(0);
                        lo = lo.min(sf);
                        hi = hi.max(sf.saturating_add(1));
                    }
                    if lo == i64::MAX {
                        lo = 0;
                    }
                    merge_usage(out, media_id, true, lo, hi, src_fps);
                } else {
                    let speed = clip.timing.speed.unwrap_or(1.0).abs().max(1e-4);
                    let start = clip
                        .timing
                        .source_start
                        .unwrap_or(clip.span_source_start)
                        .floor()
                        .max(0.0) as i64;
                    let needed = timeline_to_source_frames(
                        clip.duration_in_frames.max(1.0),
                        speed,
                        comp_fps,
                        src_fps,
                    )
                    .ceil()
                    .max(1.0) as i64;
                    let end = clip
                        .timing
                        .source_end
                        .map(|e| e.ceil() as i64)
                        .unwrap_or_else(|| start.saturating_add(needed))
                        .max(start.saturating_add(1));
                    merge_usage(out, media_id, true, start, end, src_fps);
                }
            }
            _ => {}
        }
    }

    for audio in &timeline.audio {
        if audio.composition_id.is_some() || audio.media_id.is_empty() {
            continue;
        }
        let src_fps = audio.source_fps.unwrap_or(comp_fps).max(1.0);
        let speed = audio.speed.abs().max(1e-4);
        let start = audio.source_start.max(0);
        let needed = timeline_to_source_frames(
            audio.duration_in_frames.max(1) as f64,
            speed,
            comp_fps,
            src_fps,
        )
        .ceil()
        .max(1.0) as i64;
        merge_usage(
            out,
            &audio.media_id,
            true,
            start,
            start.saturating_add(needed),
            src_fps,
        );
    }
}

fn scan_timeline_extras(timeline: &Timeline, out: &mut Vec<CollectedExtraAsset>) {
    for layer in &timeline.layers {
        if let Content::Video {
            look,
            shadow_pieces,
            ..
        } = &layer.content
        {
            if let Some(cube) = look.as_ref().and_then(|l| l.cube.as_deref())
                && looks_like_file_path(cube)
            {
                out.push(CollectedExtraAsset {
                    kind: ExtraAssetKind::Lut,
                    path: cube.to_owned(),
                });
            }
            for piece in shadow_pieces {
                if let Some(path) = piece.path.as_deref()
                    && looks_like_file_path(path)
                {
                    out.push(CollectedExtraAsset {
                        kind: ExtraAssetKind::ShadowPiece,
                        path: path.to_owned(),
                    });
                }
            }
        }
    }
}

fn scan_timeline_inline_luts(timeline: &Timeline, out: &mut Vec<InlineCubeLut>) {
    for layer in &timeline.layers {
        if let Content::Video {
            look: Some(look), ..
        } = &layer.content
            && let Some(cube) = look.cube.as_deref()
            && !looks_like_file_path(cube)
            && !cube.trim().is_empty()
        {
            out.push(InlineCubeLut {
                id: look.id.clone(),
                contents: cube.to_owned(),
            });
        }
    }
}

fn rewrite_timeline(
    timeline: &mut Timeline,
    trim_offsets: &HashMap<String, TrimmedMediaOffset>,
    lut_paths: &HashMap<String, String>,
    shadow_paths: &HashMap<String, String>,
) {
    for layer in &mut timeline.layers {
        if let Content::Video {
            media_id,
            clip,
            embedded_audio,
            look,
            shadow_pieces,
            ..
        } = &mut layer.content
        {
            if let Some(trim) = trim_offsets.get(media_id) {
                let off = trim.offset_frames as f64;
                if off > 0.0 {
                    if let Some(ss) = clip.timing.source_start.as_mut() {
                        *ss = (*ss - off).max(0.0);
                    }
                    if let Some(se) = clip.timing.source_end.as_mut() {
                        *se = (*se - off).max(0.0);
                    }
                    clip.span_source_start = (clip.span_source_start - off).max(0.0);
                    embedded_audio.source_start_exact =
                        (embedded_audio.source_start_exact - off).max(0.0);
                }
                if let Some(new_dur) = trim.new_duration_frames {
                    clip.source_duration = Some(new_dur.max(1.0));
                } else if off > 0.0
                    && let Some(dur) = clip.source_duration.as_mut()
                {
                    *dur = (*dur - off).max(1.0);
                }
            }
            if let Some(lk) = look.as_mut()
                && let Some(cube) = lk.cube.as_ref()
                && let Some(rewritten) = lut_paths.get(cube)
            {
                lk.cube = Some(rewritten.clone());
            }
            for piece in shadow_pieces.iter_mut() {
                if let Some(orig) = piece.path.as_ref()
                    && let Some(rewritten) = shadow_paths.get(orig)
                {
                    piece.path = Some(rewritten.clone());
                }
            }
        }
    }

    for audio in &mut timeline.audio {
        if audio.composition_id.is_some() || audio.media_id.is_empty() {
            continue;
        }
        if let Some(trim) = trim_offsets.get(&audio.media_id)
            && trim.offset_frames > 0
        {
            audio.source_start = audio.source_start.saturating_sub(trim.offset_frames).max(0);
            audio.source_start_exact =
                (audio.source_start_exact - trim.offset_frames as f64).max(0.0);
        }
    }
}

impl Project {
    /// Returns every media ID referenced by the root timeline or any composition, together with
    /// the union of its used source-frame range and whether it can be safely trimmed.
    pub fn collect_media_usages(&self) -> BTreeMap<String, MediaTrimUsage> {
        let mut out = BTreeMap::new();
        scan_timeline_media(&self.timeline, self.fps, &mut out);
        let mut comp_keys: Vec<&String> = self.compositions.keys().collect();
        comp_keys.sort();
        for key in comp_keys {
            if let Some(comp) = self.compositions.get(key) {
                scan_timeline_media(&comp.timeline, comp.fps, &mut out);
            }
        }
        out
    }

    /// Returns referenced auxiliary asset paths (local `.cube` LUTs, local `.ocio` configs,
    /// and shadow removal pieces) in deterministic order.
    pub fn collect_extra_assets(&self) -> Vec<CollectedExtraAsset> {
        let mut out = Vec::new();
        if let Some(cm) = &self.color_management
            && !cm.config.starts_with("ocio://")
            && looks_like_file_path(&cm.config)
        {
            out.push(CollectedExtraAsset {
                kind: ExtraAssetKind::Ocio,
                path: cm.config.clone(),
            });
        }
        scan_timeline_extras(&self.timeline, &mut out);
        let mut comp_keys: Vec<&String> = self.compositions.keys().collect();
        comp_keys.sort();
        for key in comp_keys {
            if let Some(comp) = self.compositions.get(key) {
                scan_timeline_extras(&comp.timeline, &mut out);
            }
        }
        out
    }

    /// Returns inline `.cube` LUT payloads embedded in video clip looks so Collect Project Files
    /// can materialize portable `.cube` copies alongside the project manifest.
    pub fn collect_inline_cube_luts(&self) -> Vec<InlineCubeLut> {
        let mut out = Vec::new();
        scan_timeline_inline_luts(&self.timeline, &mut out);
        let mut comp_keys: Vec<&String> = self.compositions.keys().collect();
        comp_keys.sort();
        for key in comp_keys {
            if let Some(comp) = self.compositions.get(key) {
                scan_timeline_inline_luts(&comp.timeline, &mut out);
            }
        }
        out
    }

    /// Rewrites `self` for a collected self-contained project folder:
    /// - updates `self.media` to portable relative paths,
    /// - remaps `sourceStart`, `sourceEnd`, and `sourceDuration` for trimmed media,
    /// - updates local `.cube`, shadow piece, and `.ocio` paths.
    pub fn rewrite_for_collect(
        &mut self,
        media_paths: &HashMap<String, String>,
        trim_offsets: &HashMap<String, TrimmedMediaOffset>,
        lut_paths: &HashMap<String, String>,
        shadow_paths: &HashMap<String, String>,
        ocio_path: Option<&str>,
    ) {
        self.media = media_paths.clone();
        rewrite_timeline(&mut self.timeline, trim_offsets, lut_paths, shadow_paths);
        for comp in self.compositions.values_mut() {
            rewrite_timeline(&mut comp.timeline, trim_offsets, lut_paths, shadow_paths);
        }
        if let (Some(cm), Some(rewritten_ocio)) = (self.color_management.as_mut(), ocio_path) {
            cm.config = rewritten_ocio.to_owned();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::project::types::Project;

    #[test]
    fn collect_media_usages_includes_gltf_model_and_skips_composition_audio() {
        let json = r##"{
            "schemaVersion": "2.1",
            "id": "collect-unit",
            "name": "Collect Unit",
            "metadata": { "width": 1920, "height": 1080, "fps": 30 },
            "media": {
                "m-glb": "/Volumes/SSD/drone.glb",
                "m-vid": "/Volumes/SSD/clip.mp4"
            },
            "timeline": {
                "tracks": [
                    { "id": "t-v", "kind": "video", "order": 0, "visible": true, "items": [] },
                    { "id": "t-a", "kind": "audio", "order": 1, "visible": true, "items": [] }
                ],
                "items": [
                    {
                        "id": "g1",
                        "type": "gltf",
                        "trackId": "t-v",
                        "mediaId": "m-glb",
                        "from": 0,
                        "durationInFrames": 60
                    },
                    {
                        "id": "v1",
                        "type": "video",
                        "trackId": "t-v",
                        "mediaId": "m-vid",
                        "from": 0,
                        "durationInFrames": 30,
                        "sourceStart": 10,
                        "sourceEnd": 40,
                        "sourceFps": 30,
                        "shadowRemoval": {
                            "ranges": [{ "jobId": "j1", "startFrame": 10, "endFrame": 40 }]
                        }
                    },
                    {
                        "id": "ca1",
                        "type": "audio",
                        "trackId": "t-a",
                        "compositionId": "sub-1",
                        "mediaId": "",
                        "from": 0,
                        "durationInFrames": 30
                    }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": [
                    {
                        "id": "sub-1",
                        "name": "Sub",
                        "width": 1920,
                        "height": 1080,
                        "fps": 30,
                        "durationInFrames": 30,
                        "tracks": [],
                        "items": []
                    }
                ]
            }
        }"##;
        let project = Project::parse(json).expect("parse collect unit project");
        let usages = project.collect_media_usages();

        // DATA-27: glTF 3D model asset is discovered and marked non-trimmable.
        let glb = usages.get("m-glb").expect("m-glb must be collected");
        assert!(!glb.trimmable, "glTF asset must not be marked trimmable");

        // DATA-28: nested composition audio with empty mediaId is skipped.
        assert!(!usages.contains_key(""));

        // DATA-38: shadow-removed video clip is marked non-trimmable so shadow ranges stay aligned.
        let vid = usages.get("m-vid").expect("m-vid must be collected");
        assert!(
            !vid.trimmable,
            "video clip with shadow ranges must not be trimmed"
        );
    }
}
