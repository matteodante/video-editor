use super::MediaFingerprint;
use super::builder::DependencyMemo;
use super::hash::{
    hash_foreign_reads, hash_item_dependencies, hash_item_keyframes, hash_metadata_value,
    hash_motion_layers, hash_motion_modifiers, hash_parent_chain, hash_transform_override,
    hash_transform_props,
};
use super::sha256::Sha256;
use crate::particles::ParticleSystemSpec;
use crate::project::{
    AutoOrientMode, Camera3D, CameraDepthOfField, Content, ExtrusionMaterial, ExtrusionSettings,
    Fog3dSettings, GltfModelRef, LayerMaterial3D, Light3D, Project, Scene3dMotionBlurSettings,
    Scene3dSettings, Sky3dSettings, Timeline, Transform3D,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Media identity source shared between the render-graph DAG hasher (full [`MediaFingerprint`])
/// and [`super::visual_hashes::visual_frame_hashes`] (in-memory resolved file paths).
#[derive(Clone, Copy)]
pub(super) enum MediaLookup<'a> {
    Fingerprints(&'a HashMap<String, MediaFingerprint>),
    Paths(&'a HashMap<String, PathBuf>),
}

const MAX_3D_PARENT_HASH_DEPTH: usize = 64;

pub(super) fn hash_transform_3d(h: &mut Sha256, t: &Transform3D) {
    let Transform3D {
        position,
        scale,
        anchor,
        rotation,
        orientation,
        is_3d,
    } = t;
    h.bool(*is_3d);
    for arr in [position, scale, anchor, rotation, orientation] {
        for v in arr {
            h.f64_le(*v);
        }
    }
}

pub(super) fn hash_non_default_transform_3d(h: &mut Sha256, t: &Transform3D) {
    if *t != Transform3D::default() {
        h.tag(b"t3d");
        hash_transform_3d(h, t);
    }
}

pub(super) fn hash_media_ref_lookup(
    project: &Project,
    lookup: MediaLookup<'_>,
    h: &mut Sha256,
    media_id: &str,
) {
    h.str(media_id);
    h.option_str(project.media.get(media_id).map(String::as_str));
    match lookup {
        MediaLookup::Fingerprints(media_fingerprints) => {
            if let Some(fp) = media_fingerprints.get(media_id) {
                h.u8(1);
                h.str(&fp.path);
                h.u64_le(fp.byte_len);
                h.u64_le(fp.modified_unix_secs);
                h.u32_le(fp.modified_nanos);
            } else {
                h.u8(0);
            }
        }
        MediaLookup::Paths(effective_media) => {
            if let Some(path) = effective_media.get(media_id) {
                h.u8(2);
                h.str(&path.to_string_lossy());
            } else {
                h.u8(0);
            }
        }
    }
}

pub(super) fn hash_media_ref(
    project: &Project,
    media_fingerprints: &HashMap<String, MediaFingerprint>,
    h: &mut Sha256,
    media_id: &str,
) {
    hash_media_ref_lookup(
        project,
        MediaLookup::Fingerprints(media_fingerprints),
        h,
        media_id,
    );
}

pub(super) fn hash_layer_material_3d(h: &mut Sha256, mat: Option<&LayerMaterial3D>) {
    let Some(m) = mat else {
        h.u8(0);
        return;
    };
    let LayerMaterial3D {
        accepts_lights,
        receives_shadows,
        shadow_strength,
        casts_shadows,
        metallic,
        roughness,
        reflection,
    } = m;
    h.u8(1);
    h.bool(*accepts_lights);
    h.bool(*receives_shadows);
    h.f64_le(*shadow_strength);
    h.bool(*casts_shadows);
    h.f64_le(*metallic);
    h.f64_le(*roughness);
    h.f64_le(*reflection);
}

pub(super) fn hash_gltf_model_ref_lookup(
    project: &Project,
    lookup: MediaLookup<'_>,
    h: &mut Sha256,
    model: &GltfModelRef,
) {
    let GltfModelRef {
        media_id,
        scale,
        ibl_intensity,
        casts_shadows,
        receives_shadows,
        metallic_override,
        roughness_override,
        base_color_tint,
    } = model;
    hash_media_ref_lookup(project, lookup, h, media_id);
    h.f64_le(*scale);
    h.f64_le(*ibl_intensity);
    h.bool(*casts_shadows);
    h.bool(*receives_shadows);
    h.option_f64(*metallic_override);
    h.option_f64(*roughness_override);
    for c in base_color_tint {
        h.f64_le(*c);
    }
}

pub(super) fn hash_gltf_model_ref(
    project: &Project,
    media_fingerprints: &HashMap<String, MediaFingerprint>,
    h: &mut Sha256,
    model: &GltfModelRef,
) {
    hash_gltf_model_ref_lookup(
        project,
        MediaLookup::Fingerprints(media_fingerprints),
        h,
        model,
    );
}

fn hash_extrusion_material(h: &mut Sha256, mat: &ExtrusionMaterial) {
    let ExtrusionMaterial {
        base_color,
        metallic,
        roughness,
        emissive,
        accepts_lights,
        casts_shadows,
        receives_shadows,
        shadow_strength,
        reflection,
    } = mat;
    for c in base_color {
        h.f64_le(*c);
    }
    h.f64_le(*metallic);
    h.f64_le(*roughness);
    for e in emissive {
        h.f64_le(*e);
    }
    h.bool(*accepts_lights);
    h.bool(*casts_shadows);
    h.bool(*receives_shadows);
    h.f64_le(*shadow_strength);
    h.f64_le(*reflection);
}

pub(super) fn hash_extrusion_settings(h: &mut Sha256, ext: &ExtrusionSettings) {
    let ExtrusionSettings {
        depth,
        direction,
        bevel_style,
        bevel_depth,
        bevel_segments,
        front_material,
        bevel_material,
        side_material,
    } = ext;
    h.f64_le(*depth);
    h.str(direction.as_str());
    h.str(bevel_style.as_str());
    h.f64_le(*bevel_depth);
    h.u32_le(*bevel_segments);
    hash_extrusion_material(h, front_material);
    hash_extrusion_material(h, bevel_material);
    hash_extrusion_material(h, side_material);
}

fn hash_item_3d_drivers(
    h: &mut Sha256,
    project: &Project,
    timeline: &Timeline,
    item_id: &str,
    memo: &DependencyMemo,
) {
    if let Some(kf) = timeline.keyframes(item_id) {
        h.u8(1);
        hash_item_keyframes(h, kf);
        let mut dep_visited = HashSet::new();
        dep_visited.insert(item_id.to_owned());
        hash_item_dependencies(h, timeline, kf, &mut dep_visited, memo);
        hash_foreign_reads(h, project, timeline, item_id, memo);
    } else {
        h.u8(0);
    }
}

pub(super) fn auto_orient_tag(mode: AutoOrientMode) -> u8 {
    match mode {
        AutoOrientMode::Off => 0,
        AutoOrientMode::TowardsPointOfInterest => 1,
        AutoOrientMode::AlongPath => 2,
        AutoOrientMode::TowardsCamera => 3,
    }
}

fn hash_3d_parent_id_chain(
    h: &mut Sha256,
    project: &Project,
    timeline: &Timeline,
    parent_id: Option<&str>,
    memo: &DependencyMemo,
) {
    let mut visited = HashSet::new();
    let mut current = parent_id.map(str::to_owned);
    let mut depth = 0usize;
    while let Some(pid) = current {
        if depth >= MAX_3D_PARENT_HASH_DEPTH || !visited.insert(pid.clone()) {
            break;
        }
        depth += 1;
        if let Some(pl) = timeline.layer(&pid) {
            h.u8(1);
            h.str(&pl.id);
            h.i64_le(pl.from);
            h.i64_le(pl.duration_in_frames);
            h.u8(auto_orient_tag(pl.auto_orient));
            hash_transform_props(h, pl.transform.as_ref());
            hash_transform_3d(h, &pl.transform_3d);
            hash_transform_override(h, pl.live.as_ref());
            hash_motion_layers(h, &pl.motion_layers);
            hash_motion_modifiers(h, &pl.motion_modifiers);
            if let Some(meta) = &pl.metadata {
                h.u8(1);
                hash_metadata_value(h, meta);
            } else {
                h.u8(0);
            }
            hash_item_3d_drivers(h, project, timeline, &pl.id, memo);
            current = pl.parent.as_ref().and_then(|b| b.parent.clone());
        } else if let Some(c) = timeline.controller(&pid) {
            h.u8(2);
            h.str(&c.id);
            h.i64_le(c.from);
            h.i64_le(c.duration_in_frames);
            hash_transform_props(h, c.transform.as_ref());
            hash_transform_override(h, c.live.as_ref());
            hash_motion_layers(h, &c.motion_layers);
            hash_motion_modifiers(h, &c.motion_modifiers);
            hash_item_3d_drivers(h, project, timeline, &c.id, memo);
            current = c.parent.as_ref().and_then(|b| b.parent.clone());
        } else {
            h.u8(3);
            h.str(&pid);
            break;
        }
    }
    h.u8(0);
}

pub(super) fn hash_camera_3d(
    h: &mut Sha256,
    project: &Project,
    timeline: &Timeline,
    cam: &Camera3D,
    memo: &DependencyMemo,
) {
    let Camera3D {
        id,
        name,
        track_id,
        from,
        duration_in_frames,
        mode,
        position,
        point_of_interest,
        orientation,
        rotation,
        focal_length_mm,
        film_size_mm,
        zoom_px,
        near_plane,
        far_plane,
        dof,
        parent_id,
        enabled,
    } = cam;
    let CameraDepthOfField {
        enabled: dof_enabled,
        focus_distance,
        aperture,
        blur_level,
        f_stop,
    } = dof;
    h.str(id);
    h.str(name);
    h.str(track_id);
    h.i64_le(*from);
    h.i64_le(*duration_in_frames);
    h.str(mode.as_str());
    for v in position
        .iter()
        .chain(point_of_interest)
        .chain(orientation)
        .chain(rotation)
    {
        h.f64_le(*v);
    }
    h.f64_le(*focal_length_mm);
    h.f64_le(*film_size_mm);
    h.option_f64(*zoom_px);
    h.f64_le(*near_plane);
    h.f64_le(*far_plane);
    h.bool(*dof_enabled);
    h.f64_le(*focus_distance);
    h.f64_le(*aperture);
    h.f64_le(*blur_level);
    h.f64_le(*f_stop);
    h.opt_str(parent_id.as_deref());
    h.bool(*enabled);
    hash_item_3d_drivers(h, project, timeline, id, memo);
    hash_3d_parent_id_chain(h, project, timeline, parent_id.as_deref(), memo);
}

pub(super) fn hash_light_3d(
    h: &mut Sha256,
    project: &Project,
    timeline: &Timeline,
    l: &Light3D,
    memo: &DependencyMemo,
) {
    let Light3D {
        id,
        name,
        track_id,
        from,
        duration_in_frames,
        kind,
        color,
        intensity,
        falloff,
        radius,
        falloff_distance,
        cone_angle_deg,
        cone_feather,
        casts_shadows,
        shadow_darkness,
        shadow_diffusion,
        shadow_bias,
        shadow_resolution,
        shadow_light_size,
        shadow_fit_camera,
        position,
        target,
        direction,
        parent_id,
        enabled,
    } = l;
    h.str(id);
    h.str(name);
    h.str(track_id);
    h.str(kind.as_str());
    h.i64_le(*from);
    h.i64_le(*duration_in_frames);
    for c in color {
        h.f64_le(*c);
    }
    h.f64_le(*intensity);
    h.str(falloff.as_str());
    h.f64_le(*radius);
    h.f64_le(*falloff_distance);
    h.f64_le(*cone_angle_deg);
    h.f64_le(*cone_feather);
    h.bool(*casts_shadows);
    h.f64_le(*shadow_darkness);
    h.f64_le(*shadow_diffusion);
    h.f64_le(*shadow_bias);
    match shadow_resolution {
        Some(r) => {
            h.u8(1);
            h.u32_le(*r);
        }
        None => h.u8(0),
    }
    h.f64_le(*shadow_light_size);
    h.bool(*shadow_fit_camera);
    for v in position.iter().chain(target).chain(direction) {
        h.f64_le(*v);
    }
    h.opt_str(parent_id.as_deref());
    h.bool(*enabled);
    hash_item_3d_drivers(h, project, timeline, id, memo);
    hash_3d_parent_id_chain(h, project, timeline, parent_id.as_deref(), memo);
}

pub(super) fn hash_scene3d_settings_lookup(
    project: &Project,
    lookup: MediaLookup<'_>,
    s: &Scene3dSettings,
    h: &mut Sha256,
) {
    let Scene3dSettings {
        linear_shading,
        sky,
        fog,
        motion_blur,
    } = s;
    h.tag(b"scene3d");
    h.bool(*linear_shading);
    if let Some(Sky3dSettings {
        kind,
        color,
        top_color,
        bottom_color,
        media_id,
        intensity,
        rotation_deg,
    }) = sky
    {
        h.u8(1);
        h.str(kind.as_str());
        for v in color.iter().chain(top_color).chain(bottom_color) {
            h.f64_le(*v);
        }
        if let Some(mid) = media_id {
            h.u8(1);
            hash_media_ref_lookup(project, lookup, h, mid);
        } else {
            h.u8(0);
        }
        h.f64_le(*intensity);
        h.f64_le(*rotation_deg);
    } else {
        h.u8(0);
    }
    if let Some(Fog3dSettings {
        mode,
        color,
        start,
        end,
        density,
    }) = fog
    {
        h.u8(1);
        h.str(mode.as_str());
        for c in color {
            h.f64_le(*c);
        }
        h.f64_le(*start);
        h.f64_le(*end);
        h.option_f64(*density);
    } else {
        h.u8(0);
    }
    if let Some(Scene3dMotionBlurSettings {
        shutter_degrees,
        shutter_phase,
        samples,
        preview_samples,
        accumulate_dof,
    }) = motion_blur
    {
        h.u8(1);
        h.f64_le(*shutter_degrees);
        h.f64_le(*shutter_phase);
        h.u32_le(*samples);
        h.u32_le(*preview_samples);
        h.bool(*accumulate_dof);
    } else {
        h.u8(0);
    }
}

pub(super) fn hash_timeline_scene_3d(
    project: &Project,
    media_fingerprints: &HashMap<String, MediaFingerprint>,
    timeline: &Timeline,
    frame: i64,
    memo: &DependencyMemo,
    h: &mut Sha256,
) {
    hash_timeline_scene_3d_inner(
        project,
        MediaLookup::Fingerprints(media_fingerprints),
        timeline,
        Some(frame),
        memo,
        h,
    );
}

pub(super) fn hash_timeline_scene_3d_static(
    project: &Project,
    effective_media: &HashMap<String, PathBuf>,
    timeline: &Timeline,
    memo: &DependencyMemo,
    h: &mut Sha256,
) {
    hash_timeline_scene_3d_inner(
        project,
        MediaLookup::Paths(effective_media),
        timeline,
        None,
        memo,
        h,
    );
}

fn hash_timeline_scene_3d_inner(
    project: &Project,
    lookup: MediaLookup<'_>,
    timeline: &Timeline,
    frame: Option<i64>,
    memo: &DependencyMemo,
    h: &mut Sha256,
) {
    let s = timeline.scene_3d();
    let has_scene3d = *s != Scene3dSettings::default();
    if has_scene3d {
        hash_scene3d_settings_lookup(project, lookup, s, h);
    }
    let cameras = timeline.cameras();
    if !cameras.is_empty() {
        h.tag(b"cameras3d");
        h.u64_le(cameras.len() as u64);
        for cam in cameras {
            hash_camera_3d(h, project, timeline, cam, memo);
        }
    }
    let lights = timeline.lights();
    if !lights.is_empty() {
        h.tag(b"lights3d");
        h.u64_le(lights.len() as u64);
        for l in lights {
            hash_light_3d(h, project, timeline, l, memo);
        }
    }
    if !timeline.extrusions.is_empty() {
        h.tag(b"extrusions3d");
        h.u64_le(timeline.extrusions.len() as u64);
        for (layer_id, ext) in &timeline.extrusions {
            h.str(layer_id);
            hash_extrusion_settings(h, ext);
        }
    }
    let particle_nulls: Vec<_> = timeline
        .layers
        .iter()
        .filter(|l| {
            l.enabled
                && matches!(l.content, Content::Null)
                && ParticleSystemSpec::from_layer(l).is_some()
        })
        .collect();
    if !particle_nulls.is_empty() {
        h.tag(b"particle_nulls3d");
        h.u64_le(particle_nulls.len() as u64);
        for l in &particle_nulls {
            h.str(&l.id);
            h.str(&l.track_id);
            h.i64_le(l.from);
            h.i64_le(l.duration_in_frames);
            h.bool(l.is_guide);
            h.f64_le(l.fade_in_seconds);
            h.f64_le(l.fade_out_seconds);
            hash_transform_props(h, l.transform.as_ref());
            hash_transform_3d(h, &l.transform_3d);
            hash_transform_override(h, l.live.as_ref());
            hash_motion_layers(h, &l.motion_layers);
            hash_motion_modifiers(h, &l.motion_modifiers);
            if let Some(meta) = &l.metadata {
                h.u8(1);
                hash_metadata_value(h, meta);
            } else {
                h.u8(0);
            }
            hash_item_3d_drivers(h, project, timeline, &l.id, memo);
            let mut visited = HashSet::new();
            hash_parent_chain(h, timeline, l.parent.as_ref(), &mut visited, memo);
        }
    }
    if let Some(frame) = frame
        && (has_scene3d
            || !cameras.is_empty()
            || !lights.is_empty()
            || !timeline.extrusions.is_empty()
            || !particle_nulls.is_empty())
    {
        h.tag(b"scene3d_frame");
        h.i64_le(frame);
    }
}
