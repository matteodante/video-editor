//! Per-frame visual hashes for the RAM preview cache (`Project::visual_frame_hashes`).
//!
//! Reuses the exhaustive streaming `Sha256` hashers in [`super::scene3d_hash`] and [`super::hash`]
//! (avoiding both a duplicate 3D field list and `format!("{:?}")` heap allocations on every edit).
//! Referenced nested compositions are hashed lazily and memoized at arbitrary depth so edits to
//! unreferenced or non-overlapping compositions never invalidate unaffected frames.

use super::builder::DependencyMemo;
use super::hash::{
    hash_clip_look, hash_crop, hash_effects, hash_foreign_reads, hash_item_dependencies,
    hash_item_keyframes, hash_layer_styles, hash_mask_layer, hash_metadata_value, hash_motion_blur,
    hash_motion_layers, hash_motion_modifiers, hash_parent_chain, hash_pin, hash_shadow_range,
    hash_shape_style, hash_stabilization, hash_subtitle, hash_text_style, hash_transform_override,
    hash_transform_props, hash_transition_timing,
};
use super::scene3d_hash::{
    MediaLookup, auto_orient_tag, hash_camera_3d, hash_extrusion_settings,
    hash_gltf_model_ref_lookup, hash_layer_material_3d, hash_light_3d, hash_media_ref_lookup,
    hash_scene3d_settings_lookup, hash_timeline_scene_3d_static, hash_transform_3d,
};
use super::sha256::Sha256;
use crate::lottie::{LoopMode, LottieTiming};
use crate::project::{
    AdjustmentLayer, ColorManagement, Content, Layer, MediaFit, Project, Scene3dSettings, Timeline,
    TrackMatteMode, WorkingFormat,
};
use crate::template::ControlValue;
use crate::timeline::position::ClipTiming;
use crate::timeline::speed::{Ease, EaseSlice, SpeedCurve};
use crate::timeline::video::VideoClip;
use crate::transitions::{Property as TransitionProperty, Transition, Window as TransitionWindow};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

fn sha_u64(build: impl FnOnce(&mut Sha256)) -> u64 {
    let mut h = Sha256::new();
    build(&mut h);
    let digest = h.finish().0;
    u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ])
}

fn hash_opt_fit(h: &mut Sha256, fit: Option<MediaFit>) {
    h.opt_str(fit.map(MediaFit::as_str));
}

fn hash_lottie_timing(h: &mut Sha256, t: &LottieTiming) {
    let LottieTiming {
        total_frames,
        frame_rate,
        speed,
        looped,
        reversed,
        loop_mode,
        segment_start,
        segment_end,
    } = t;
    h.f64_le(*total_frames);
    h.f64_le(*frame_rate);
    h.f64_le(*speed);
    h.bool(*looped);
    h.bool(*reversed);
    h.u8(match loop_mode {
        LoopMode::Loop => 0,
        LoopMode::PingPong => 1,
    });
    h.option_f64(*segment_start);
    h.option_f64(*segment_end);
}

fn hash_speed_curve(h: &mut Sha256, curve: &SpeedCurve) {
    h.u64_le(curve.keys.len() as u64);
    for key in &curve.keys {
        h.i64_le(key.frame);
        h.f64_le(key.speed);
        match key.ease {
            None => h.u8(0),
            Some(Ease::Linear) => h.u8(1),
            Some(Ease::Smooth) => h.u8(2),
            Some(Ease::EaseIn) => h.u8(3),
            Some(Ease::EaseOut) => h.u8(4),
        }
        if let Some(EaseSlice {
            offset,
            length,
            from,
            to,
        }) = key.ease_slice
        {
            h.u8(1);
            h.i64_le(offset);
            h.i64_le(length);
            h.f64_le(from);
            h.f64_le(to);
        } else {
            h.u8(0);
        }
    }
}

fn hash_video_clip(h: &mut Sha256, clip: &VideoClip) {
    let VideoClip {
        timing:
            ClipTiming {
                curve_kind,
                source_start,
                source_end,
                source_rate,
                speed,
                speed_curve,
                remainder,
                reversed,
                duration_in_frames: timing_dur,
            },
        from,
        span_from,
        span_source_start,
        duration_in_frames,
        source_fps,
        source_duration,
    } = clip;
    h.bool(*curve_kind);
    h.option_f64(*source_start);
    h.option_f64(*source_end);
    match source_rate {
        Some(r) => {
            h.u8(1);
            h.i64_le(r.num);
            h.i64_le(r.den);
        }
        None => h.u8(0),
    }
    h.option_f64(*speed);
    match speed_curve {
        Some(c) => {
            h.u8(1);
            hash_speed_curve(h, c);
        }
        None => h.u8(0),
    }
    match remainder {
        Some(r) => {
            h.u8(1);
            h.i64_le(r.num);
            h.i64_le(r.den);
        }
        None => h.u8(0),
    }
    h.bool(*reversed);
    h.option_f64(*timing_dur);
    h.i64_le(*from);
    h.i64_le(*span_from);
    h.f64_le(*span_source_start);
    h.f64_le(*duration_in_frames);
    h.option_f64(*source_fps);
    h.option_f64(*source_duration);
}

fn hash_control_value(h: &mut Sha256, val: &ControlValue) {
    match val {
        ControlValue::Text(s) => {
            h.u8(1);
            h.str(s);
        }
        ControlValue::Number(v) => {
            h.u8(2);
            h.f64_le(*v);
        }
        ControlValue::Bool(b) => {
            h.u8(3);
            h.bool(*b);
        }
        ControlValue::Numbers(nums) => {
            h.u8(4);
            h.u64_le(nums.len() as u64);
            for n in nums {
                h.f64_le(*n);
            }
        }
    }
}

fn hash_transition(h: &mut Sha256, win: &TransitionWindow, tr: Option<&Transition>) {
    h.tag(b"tr");
    h.u64_le(win.transition as u64);
    h.f64_le(win.start_frame);
    h.f64_le(win.end_frame);
    h.f64_le(win.duration_in_frames);
    h.f64_le(win.left_portion);
    h.f64_le(win.right_portion);
    h.f64_le(win.cut_point);
    if let Some(tr) = tr {
        h.u8(1);
        h.str(&tr.id);
        h.str(&tr.presentation);
        hash_transition_timing(h, tr.timing);
        h.str(&tr.left_clip_id);
        h.str(&tr.right_clip_id);
        h.str(&tr.track_id);
        h.f64_le(tr.duration_in_frames);
        h.u32_le(tr.direction);
        h.option_f64(tr.alignment);
        h.u64_le(tr.properties.len() as u64);
        for (k, v) in &tr.properties {
            h.str(k);
            match v {
                TransitionProperty::Number(n) => {
                    h.u8(1);
                    h.f64_le(*n);
                }
                TransitionProperty::List(xs) => {
                    h.u8(2);
                    h.u64_le(xs.len() as u64);
                    for x in xs {
                        h.option_f64(*x);
                    }
                }
            }
        }
    } else {
        h.u8(0);
    }
}

fn hash_adjustment(h: &mut Sha256, timeline: &Timeline, adj: &AdjustmentLayer) {
    h.tag(b"adj");
    h.str(&adj.id);
    h.str(&adj.track_id);
    h.i64_le(adj.from);
    h.i64_le(adj.duration_in_frames);
    if !adj.enabled {
        h.tag(b"disabled");
    }
    hash_effects(h, &adj.effects);
    if let Some(live) = &adj.live_effects {
        h.u8(1);
        hash_effects(h, live);
    } else {
        h.u8(0);
    }
    if let Some(meta) = &adj.metadata {
        h.u8(1);
        hash_metadata_value(h, meta);
    } else {
        h.u8(0);
    }
    if let Some(kf) = timeline.keyframes(&adj.id) {
        h.u8(1);
        hash_item_keyframes(h, kf);
    } else {
        h.u8(0);
    }
}

struct VisualHashCtx<'a> {
    project: &'a Project,
    effective_media: &'a HashMap<String, PathBuf>,
    memo: DependencyMemo,
    comp_digests: HashMap<String, u64>,
    visiting_comps: HashSet<String>,
}

impl<'a> VisualHashCtx<'a> {
    fn new(project: &'a Project, effective_media: &'a HashMap<String, PathBuf>) -> Self {
        Self {
            project,
            effective_media,
            memo: DependencyMemo::default(),
            comp_digests: HashMap::new(),
            visiting_comps: HashSet::new(),
        }
    }

    fn media_lookup(&self) -> MediaLookup<'a> {
        MediaLookup::Paths(self.effective_media)
    }

    fn comp_digest(&mut self, comp_id: &str) -> u64 {
        if let Some(&cached) = self.comp_digests.get(comp_id) {
            return cached;
        }
        if !self.visiting_comps.insert(comp_id.to_owned()) {
            return sha_u64(|h| {
                h.tag(b"comp-cycle");
                h.str(comp_id);
            });
        }
        let Some(comp) = self.project.compositions.get(comp_id) else {
            self.visiting_comps.remove(comp_id);
            return sha_u64(|h| {
                h.tag(b"comp-missing");
                h.str(comp_id);
            });
        };

        // Pre-resolve nested composition digests referenced inside this composition before hashing
        // into the `Sha256` stream so mutable borrow of `self` does not overlap `Sha256`.
        let mut child_comp_digests: Vec<u64> = Vec::new();
        for layer in &comp.timeline.layers {
            if let Content::Composition { id, .. } = &layer.content {
                child_comp_digests.push(self.comp_digest(id));
            }
        }

        let digest = sha_u64(|h| {
            h.tag(b"comp");
            h.str(comp_id);
            h.f64_le(comp.fps);
            h.i64_le(comp.duration_in_frames);
            h.f64_le(comp.width);
            h.f64_le(comp.height);

            h.u64_le(comp.timeline.tracks.len() as u64);
            for t in &comp.timeline.tracks {
                h.str(&t.id);
                h.f64_le(t.order);
                h.bool(t.visible);
                h.bool(t.solo);
            }

            h.u64_le(comp.timeline.controllers.len() as u64);
            for c in &comp.timeline.controllers {
                h.str(&c.id);
                h.i64_le(c.from);
                h.i64_le(c.duration_in_frames);
                if !c.enabled {
                    h.tag(b"disabled");
                }
                hash_transform_props(h, c.transform.as_ref());
                hash_transform_override(h, c.live.as_ref());
                hash_motion_layers(h, &c.motion_layers);
                hash_motion_modifiers(h, &c.motion_modifiers);
                if let Some(kf) = comp.timeline.keyframes(&c.id) {
                    h.u8(1);
                    hash_item_keyframes(h, kf);
                } else {
                    h.u8(0);
                }
            }

            h.u64_le(comp.timeline.adjustments.len() as u64);
            for adj in &comp.timeline.adjustments {
                hash_adjustment(h, &comp.timeline, adj);
            }

            h.u64_le(comp.timeline.masks.len() as u64);
            for m in &comp.timeline.masks {
                hash_mask_layer(h, &comp.timeline, m, &self.memo);
            }

            h.u64_le(comp.timeline.windows.len() as u64);
            for win in &comp.timeline.windows {
                hash_transition(h, win, comp.timeline.transitions.get(win.transition));
            }

            // Exhaustive 3D state of this composition (scene3d + resolved sky path, cameras,
            // lights, extrusions, particle nulls, plus all their keyframes/links/expressions/parents).
            hash_timeline_scene_3d_static(
                self.project,
                self.effective_media,
                &comp.timeline,
                &self.memo,
                h,
            );

            let mut child_idx = 0usize;
            h.u64_le(comp.timeline.layers.len() as u64);
            for layer in &comp.timeline.layers {
                let nested_digest = if matches!(layer.content, Content::Composition { .. }) {
                    let d = child_comp_digests[child_idx];
                    child_idx += 1;
                    Some(d)
                } else {
                    None
                };
                self.hash_layer_into(layer, &comp.timeline, nested_digest, h);
            }
        });

        self.visiting_comps.remove(comp_id);
        self.comp_digests.insert(comp_id.to_owned(), digest);
        digest
    }

    fn hash_layer_into(
        &self,
        layer: &Layer,
        timeline: &Timeline,
        nested_comp_digest: Option<u64>,
        h: &mut Sha256,
    ) {
        h.tag(b"layer");
        h.str(&layer.id);
        h.str(&layer.track_id);
        h.i64_le(layer.from);
        h.i64_le(layer.duration_in_frames);
        match layer.source_size {
            Some((sw, sh)) => {
                h.u8(1);
                h.f64_le(sw);
                h.f64_le(sh);
            }
            None => h.u8(0),
        }
        hash_transform_props(h, layer.transform.as_ref());
        hash_crop(h, layer.crop.as_ref());
        hash_transform_3d(h, &layer.transform_3d);
        hash_layer_material_3d(h, layer.material_3d.as_ref());
        if let Some(ext) = timeline.extrusions.get(&layer.id) {
            h.u8(1);
            hash_extrusion_settings(h, ext);
        } else {
            h.u8(0);
        }
        h.bool(layer.collapse_transformations);
        hash_layer_styles(h, &layer.layer_styles);
        h.bool(layer.is_guide);
        if !layer.enabled {
            h.tag(b"disabled");
        }
        h.u8(auto_orient_tag(layer.auto_orient));
        h.option_f64(layer.time_remap);
        h.u32_le(layer.blend_mode);
        hash_effects(h, &layer.effects);
        if let Some(live_fx) = &layer.live_effects {
            h.u8(1);
            hash_effects(h, live_fx);
        } else {
            h.u8(0);
        }
        hash_motion_layers(h, &layer.motion_layers);
        hash_motion_modifiers(h, &layer.motion_modifiers);
        hash_pin(h, layer.pin.as_ref());
        hash_transform_override(h, layer.live.as_ref());
        h.f64_le(layer.fade_in_seconds);
        h.f64_le(layer.fade_out_seconds);
        if let Some(meta) = &layer.metadata {
            h.u8(1);
            hash_metadata_value(h, meta);
        } else {
            h.u8(0);
        }
        if let Some(tm) = &layer.track_matte {
            h.u8(1);
            h.str(&tm.layer_id);
            h.u8(match tm.mode {
                TrackMatteMode::Alpha => 0,
                TrackMatteMode::AlphaInverted => 1,
                TrackMatteMode::Luma => 2,
                TrackMatteMode::LumaInverted => 3,
            });
        } else {
            h.u8(0);
        }
        h.u64_le(layer.control_overrides.len() as u64);
        for (k, v) in &layer.control_overrides {
            h.str(k);
            hash_control_value(h, v);
        }

        if layer.parent.is_some() {
            let mut visited = HashSet::new();
            visited.insert(layer.id.clone());
            hash_parent_chain(h, timeline, layer.parent.as_ref(), &mut visited, &self.memo);
        } else {
            h.u8(0);
        }
        if let Some(kf) = timeline.keyframes(&layer.id) {
            h.u8(1);
            hash_item_keyframes(h, kf);
            if !kf.links.is_empty() || !kf.expressions.is_empty() {
                let mut dep_visited = HashSet::new();
                dep_visited.insert(layer.id.clone());
                hash_item_dependencies(h, timeline, kf, &mut dep_visited, &self.memo);
                hash_foreign_reads(h, self.project, timeline, &layer.id, &self.memo);
            } else {
                h.u64_le(0);
            }
        } else {
            h.u8(0);
        }

        let lookup = self.media_lookup();
        match &layer.content {
            Content::Image {
                media_id,
                speed,
                fit,
            } => {
                h.u8(1);
                hash_media_ref_lookup(self.project, lookup, h, media_id);
                h.option_f64(*speed);
                hash_opt_fit(h, *fit);
            }
            Content::Composition {
                id,
                width,
                height,
                source_start,
                remainder,
                speed,
                source_fps,
            } => {
                h.u8(2);
                h.str(id);
                h.f64_le(*width);
                h.f64_le(*height);
                h.i64_le(*source_start);
                if let Some(r) = remainder {
                    h.u8(1);
                    h.i64_le(r.num);
                    h.i64_le(r.den);
                } else {
                    h.u8(0);
                }
                h.f64_le(*speed);
                h.option_f64(*source_fps);
                h.u64_le(nested_comp_digest.unwrap_or(0));
            }
            Content::Text(style) => {
                h.u8(3);
                hash_text_style(h, style);
            }
            Content::Lottie { media_id, timing } => {
                h.u8(4);
                hash_media_ref_lookup(self.project, lookup, h, media_id);
                hash_lottie_timing(h, timing);
            }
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
                h.u8(5);
                hash_media_ref_lookup(self.project, lookup, h, media_id);
                hash_video_clip(h, clip);
                h.opt_str(input_color.as_deref());
                hash_clip_look(h, look.as_ref());
                hash_stabilization(h, stabilization.as_deref());
                hash_motion_blur(h, motion_blur.as_ref());
                h.u64_le(shadow_pieces.len() as u64);
                for sp in shadow_pieces {
                    super::hash_shadow_piece(h, sp);
                    let key = super::shadow_piece_fingerprint_key(media_id, sp);
                    h.opt_str(
                        self.effective_media
                            .get(&key)
                            .map(|p| p.to_string_lossy())
                            .as_deref(),
                    );
                }
                h.u64_le(shadow_ranges.len() as u64);
                for sr in shadow_ranges {
                    hash_shadow_range(h, sr);
                }
                hash_opt_fit(h, *fit);
            }
            Content::Shape(style) => {
                h.u8(6);
                hash_shape_style(h, style);
            }
            Content::Subtitle(seg) => {
                h.u8(7);
                hash_subtitle(h, seg);
            }
            Content::GltfModel(model) => {
                h.u8(8);
                hash_gltf_model_ref_lookup(self.project, lookup, h, model);
            }
            Content::Null => h.u8(9),
        }
    }
}

pub(crate) fn visual_frame_hashes(
    project: &Project,
    render_size: (u32, u32),
    effective_media: &HashMap<String, PathBuf>,
) -> Vec<u64> {
    let len = project.length_in_frames();
    if len <= 0 {
        return Vec::new();
    }
    let total_frames = len as usize;
    let len_i64 = len;

    let mut ctx = VisualHashCtx::new(project, effective_media);

    let tracks_hash = sha_u64(|h| {
        h.tag(b"tracks");
        for t in &project.timeline.tracks {
            h.str(&t.id);
            h.f64_le(t.order);
            h.bool(t.visible);
            h.bool(t.solo);
        }
        for c in &project.timeline.controllers {
            h.str(&c.id);
            h.i64_le(c.from);
            h.i64_le(c.duration_in_frames);
            hash_transform_props(h, c.transform.as_ref());
            hash_transform_override(h, c.live.as_ref());
            hash_motion_layers(h, &c.motion_layers);
            hash_motion_modifiers(h, &c.motion_modifiers);
            let mut visited = HashSet::new();
            visited.insert(c.id.clone());
            hash_parent_chain(
                h,
                &project.timeline,
                c.parent.as_ref(),
                &mut visited,
                &ctx.memo,
            );
            if let Some(kf) = project.timeline.keyframes(&c.id) {
                h.u8(1);
                hash_item_keyframes(h, kf);
            } else {
                h.u8(0);
            }
        }
    });

    let base_hash = sha_u64(|h| {
        h.tag(b"vfh-base");
        h.u32_le(render_size.0);
        h.u32_le(render_size.1);
        h.u32_le(project.width);
        h.u32_le(project.height);
        h.f64_le(project.fps);
        h.bytes(&project.background);
        if project.working_format != WorkingFormat::Float16 {
            h.u8(match project.working_format {
                WorkingFormat::Float16 => 0,
                WorkingFormat::Float32 => 1,
            });
        }
        if let Some(ColorManagement {
            config,
            working_space,
            display,
            view,
            hdr_view,
        }) = &project.color_management
        {
            h.u8(1);
            h.str(config);
            h.str(working_space);
            h.str(display);
            h.str(view);
            h.str(hdr_view);
        } else {
            h.u8(0);
        }
        let s3d = project.timeline.scene_3d();
        if *s3d != Scene3dSettings::default() {
            hash_scene3d_settings_lookup(project, ctx.media_lookup(), s3d, h);
        }
        h.u64_le(tracks_hash);
    });

    let mb_pad = project
        .timeline
        .scene_3d()
        .motion_blur
        .filter(|mb| mb.shutter_degrees > 0.0)
        .map_or(0i64, |mb| {
            ((mb.shutter_phase.abs() + mb.shutter_degrees) / 360.0).ceil() as i64
        });

    struct SpanHash {
        start: i64,
        end: i64,
        hash: u64,
    }

    let mut spans: Vec<SpanHash> = Vec::new();
    let mut bounds: Vec<i64> = Vec::with_capacity(
        2 + 2
            * (project.timeline.layers.len()
                + project.timeline.masks.len()
                + project.timeline.adjustments.len()
                + project.timeline.cameras().len()
                + project.timeline.lights().len()
                + project.timeline.windows.len()),
    );
    bounds.push(0);
    bounds.push(len_i64);

    let mut push_span = |from: i64, dur: i64, hash: u64| {
        let start = from.clamp(0, len_i64);
        let end = (from.saturating_add(dur.max(0))).clamp(0, len_i64);
        if end > start {
            bounds.push(start);
            bounds.push(end);
            spans.push(SpanHash { start, end, hash });
        }
    };

    let mut transition_extents: HashMap<&str, (i64, i64)> = HashMap::new();
    for win in &project.timeline.windows {
        if let Some(tr) = project.timeline.transitions.get(win.transition) {
            let tr_start = win.start_frame.floor() as i64;
            let tr_end = win.end_frame.ceil() as i64;
            for clip_id in [tr.left_clip_id.as_str(), tr.right_clip_id.as_str()] {
                transition_extents
                    .entry(clip_id)
                    .and_modify(|(s, e)| {
                        *s = (*s).min(tr_start);
                        *e = (*e).max(tr_end);
                    })
                    .or_insert((tr_start, tr_end));
            }
        }
    }

    for layer in &project.timeline.layers {
        if !layer.enabled {
            continue;
        }
        let nested_digest = match &layer.content {
            Content::Composition { id, .. } => Some(ctx.comp_digest(id)),
            _ => None,
        };
        let h = sha_u64(|hasher| {
            ctx.hash_layer_into(layer, &project.timeline, nested_digest, hasher);
        });
        let mut start = layer.from;
        let mut end = layer.from.saturating_add(layer.duration_in_frames.max(0));
        if let Some(&(tr_s, tr_e)) = transition_extents.get(layer.id.as_str()) {
            start = start.min(tr_s);
            end = end.max(tr_e);
        }
        push_span(start, (end - start).max(0), h);
    }

    for mask in &project.timeline.masks {
        if !mask.enabled {
            continue;
        }
        let h = sha_u64(|hasher| {
            hash_mask_layer(hasher, &project.timeline, mask, &ctx.memo);
        });
        push_span(mask.from, mask.duration_in_frames, h);
    }

    for adj in &project.timeline.adjustments {
        if !adj.enabled {
            continue;
        }
        let h = sha_u64(|hasher| {
            hash_adjustment(hasher, &project.timeline, adj);
        });
        push_span(adj.from, adj.duration_in_frames, h);
    }

    for cam in project.timeline.cameras() {
        let h = sha_u64(|hasher| {
            hasher.tag(b"camera3d");
            hash_camera_3d(hasher, project, &project.timeline, cam, &ctx.memo);
        });
        push_span(
            cam.from.saturating_sub(mb_pad),
            cam.duration_in_frames
                .max(0)
                .saturating_add(mb_pad.saturating_mul(2)),
            h,
        );
    }

    for light in project.timeline.lights() {
        let h = sha_u64(|hasher| {
            hasher.tag(b"light3d");
            hash_light_3d(hasher, project, &project.timeline, light, &ctx.memo);
        });
        push_span(
            light.from.saturating_sub(mb_pad),
            light
                .duration_in_frames
                .max(0)
                .saturating_add(mb_pad.saturating_mul(2)),
            h,
        );
    }

    let enabled_layer_ids: HashSet<&str> = if project.timeline.windows.is_empty() {
        HashSet::new()
    } else {
        project
            .timeline
            .layers
            .iter()
            .filter(|l| l.enabled)
            .map(|l| l.id.as_str())
            .collect()
    };

    for win in &project.timeline.windows {
        let tr = project.timeline.transitions.get(win.transition);
        if let Some(tr) = tr
            && (!enabled_layer_ids.contains(tr.left_clip_id.as_str())
                || !enabled_layer_ids.contains(tr.right_clip_id.as_str()))
        {
            continue;
        }
        let h = sha_u64(|hasher| hash_transition(hasher, win, tr));
        let tr_start = win.start_frame.floor() as i64;
        let tr_end = win.end_frame.ceil() as i64;
        push_span(tr_start, (tr_end - tr_start).max(0), h);
    }

    bounds.sort_unstable();
    bounds.dedup();
    let mut starts: Vec<(i64, usize)> = spans
        .iter()
        .enumerate()
        .map(|(idx, s)| (s.start, idx))
        .collect();
    let mut ends: Vec<(i64, usize)> = spans
        .iter()
        .enumerate()
        .map(|(idx, s)| (s.end, idx))
        .collect();
    starts.sort_unstable();
    ends.sort_unstable();

    let empty_seg_hash = sha_u64(|hasher| {
        hasher.u64_le(base_hash);
    });
    let mut out = vec![empty_seg_hash; total_frames];
    // Sweep elementary intervals in O(N log N) using a compact bitset of active span indices so
    // active spans iterate in exact ascending original insertion order (bit-identical SHA-256)
    // with zero per-span heap allocations.
    let mut active_bits: Vec<u64> = vec![0; spans.len().div_ceil(64)];
    let mut active_count = 0usize;
    let mut s_ptr = 0usize;
    let mut e_ptr = 0usize;
    for pair in bounds.windows(2) {
        let start = pair[0];
        let end = pair[1];
        while e_ptr < ends.len() && ends[e_ptr].0 <= start {
            let idx = ends[e_ptr].1;
            let mask = 1u64 << (idx & 63);
            if active_bits[idx >> 6] & mask != 0 {
                active_bits[idx >> 6] &= !mask;
                active_count -= 1;
            }
            e_ptr += 1;
        }
        while s_ptr < starts.len() && starts[s_ptr].0 <= start {
            let idx = starts[s_ptr].1;
            let mask = 1u64 << (idx & 63);
            if active_bits[idx >> 6] & mask == 0 {
                active_bits[idx >> 6] |= mask;
                active_count += 1;
            }
            s_ptr += 1;
        }
        if end <= start || active_count == 0 {
            continue;
        }
        let seg_hash = sha_u64(|hasher| {
            hasher.u64_le(base_hash);
            for (word_idx, &word_val) in active_bits.iter().enumerate() {
                let mut w = word_val;
                let base_idx = word_idx << 6;
                while w != 0 {
                    let tz = w.trailing_zeros() as usize;
                    hasher.u64_le(spans[base_idx + tz].hash);
                    w &= w - 1;
                }
            }
        });
        let s_idx = (start as usize).min(total_frames);
        let e_idx = (end as usize).min(total_frames);
        out[s_idx..e_idx].fill(seg_hash);
    }
    out
}
