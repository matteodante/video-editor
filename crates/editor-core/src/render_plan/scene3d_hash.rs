use super::MediaFingerprint;
use super::sha256::Sha256;
use crate::project::{LayerMaterial3D, Light3D, Project, Scene3dSettings, Timeline};
use std::collections::HashMap;

pub(super) fn hash_media_ref(
    project: &Project,
    media_fingerprints: &HashMap<String, MediaFingerprint>,
    h: &mut Sha256,
    media_id: &str,
) {
    h.str(media_id);
    h.option_str(project.media.get(media_id).map(String::as_str));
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

pub(super) fn hash_layer_material_3d(h: &mut Sha256, mat: Option<&LayerMaterial3D>) {
    let Some(m) = mat else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.bool(m.accepts_lights);
    h.bool(m.receives_shadows);
    h.f64_le(m.shadow_strength);
    h.bool(m.casts_shadows);
    h.f64_le(m.metallic);
    h.f64_le(m.roughness);
    h.f64_le(m.reflection);
}

fn hash_light_3d(h: &mut Sha256, l: &Light3D) {
    h.str(&l.id);
    h.str(l.kind.as_str());
    h.i64_le(l.from);
    h.i64_le(l.duration_in_frames);
    for c in l.color {
        h.f64_le(c);
    }
    h.f64_le(l.intensity);
    h.str(l.falloff.as_str());
    h.f64_le(l.radius);
    h.f64_le(l.falloff_distance);
    h.f64_le(l.cone_angle_deg);
    h.f64_le(l.cone_feather);
    h.bool(l.casts_shadows);
    h.f64_le(l.shadow_darkness);
    h.f64_le(l.shadow_diffusion);
    h.f64_le(l.shadow_bias);
    match l.shadow_resolution {
        Some(r) => {
            h.u8(1);
            h.u32_le(r);
        }
        None => h.u8(0),
    }
    h.f64_le(l.shadow_light_size);
    h.bool(l.shadow_fit_camera);
    for v in l.position.iter().chain(&l.target).chain(&l.direction) {
        h.f64_le(*v);
    }
    h.opt_str(l.parent_id.as_deref());
    h.bool(l.enabled);
}

pub(super) fn hash_timeline_scene_3d(
    project: &Project,
    media_fingerprints: &HashMap<String, MediaFingerprint>,
    timeline: &Timeline,
    h: &mut Sha256,
) {
    let s = timeline.scene_3d();
    if *s != Scene3dSettings::default() {
        h.tag(b"scene3d");
        h.bool(s.linear_shading);
        if let Some(sky) = &s.sky {
            h.u8(1);
            h.str(sky.kind.as_str());
            for v in sky
                .color
                .iter()
                .chain(&sky.top_color)
                .chain(&sky.bottom_color)
            {
                h.f64_le(*v);
            }
            if let Some(mid) = &sky.media_id {
                h.u8(1);
                hash_media_ref(project, media_fingerprints, h, mid);
            } else {
                h.u8(0);
            }
            h.f64_le(sky.intensity);
            h.f64_le(sky.rotation_deg);
        } else {
            h.u8(0);
        }
        if let Some(fog) = &s.fog {
            h.u8(1);
            h.str(fog.mode.as_str());
            for c in fog.color {
                h.f64_le(c);
            }
            h.f64_le(fog.start);
            h.f64_le(fog.end);
            h.option_f64(fog.density);
        } else {
            h.u8(0);
        }
        if let Some(mb) = &s.motion_blur {
            h.u8(1);
            h.f64_le(mb.shutter_degrees);
            h.f64_le(mb.shutter_phase);
            h.u32_le(mb.samples);
            h.u32_le(mb.preview_samples);
            h.bool(mb.accumulate_dof);
        } else {
            h.u8(0);
        }
    }
    let lights = timeline.lights();
    if !lights.is_empty() {
        h.tag(b"lights3d");
        h.u64_le(lights.len() as u64);
        for l in lights {
            hash_light_3d(h, l);
        }
    }
}
