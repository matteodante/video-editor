//! Projection-aware mip-level selection and content-hashed caching for static 3D layer pictures.
//!
//! Static 3D `Shape`, `Text`, and `Composition` layers whose local picture pixels do not depend on
//! per-frame animation drivers are rasterized once and reused across frames while the camera or
//! 3D transform animates, upgrading to a hardware mip chain only if and when their screen
//! projection minifies below 1:1 texel density.

use crate::render_graph::PersistentScenePasses;
use crate::render_graph::scene3d_layers::{has_crop_keyframes, prepare_3d_layer_picture};
use crate::scene::FrameDrawer;
use crate::scene::look::color_kit_hash;
use editor_core::compose::{Scene, layer_corner_radius};
use editor_core::project::{
    Content, Draw, Layer, MaskShapeKind, MaskVertex, MediaFit, MetadataValue, Scene3dCameraState,
    Scene3dSettings, Timeline, TriangleDirection,
};
use editor_core::shape::ShapeStyle;
use editor_core::text::{HAlign, TextStyle, VAlign};
use editor_core::transforms::{CropSettings, TransformOverride, TransformProperties};
use editor_gpu::compositing::Picture;
use editor_gpu::pool::{TexturePool, mip_level_count_for, texture_mip_bytes};
use editor_gpu::scene3d::Scene3dRenderer;
use editor_types::property::PropertyId;
use glam::{Mat4, Vec2, Vec4};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

const MAX_STATIC_3D_LAYERS: usize = 64;
const MIN_STATIC_3D_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STATIC_3D_BYTES: u64 = 128 * 1024 * 1024;

const MAX_MIPPED_PICTURES: usize = 64;
const MIN_MIP_CACHE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MIP_CACHE_BYTES: u64 = 128 * 1024 * 1024;

type MipCacheKey = (u64, u32, u32, wgpu::TextureFormat);

struct CachedMipEntry {
    key: MipCacheKey,
    bytes: u64,
    picture: Picture,
}

#[derive(Default)]
pub(super) struct MippedPictureCache {
    entries: Vec<CachedMipEntry>,
    total_bytes: u64,
    hits: u64,
    misses: u64,
}

impl MippedPictureCache {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn cached_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub(super) fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    pub(super) fn get_or_generate(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &Scene3dRenderer,
        source: Rc<Picture>,
        cacheable: bool,
        needed_levels: u32,
    ) -> Rc<Picture> {
        let (w, h) = source.dimensions();
        if needed_levels <= 1
            || (w <= 1 && h <= 1)
            || (source.has_hardware_mips() && source.mip_level_count() >= needed_levels)
        {
            return source;
        }
        let target_fmt = renderer.mip_generator().target_format_for(source.format());
        if !cacheable {
            return Rc::new(renderer.mip_generator().generate_levels(
                device,
                encoder,
                renderer.pool(),
                &source,
                needed_levels,
            ));
        }
        let key = (source.id(), w, h, target_fmt);
        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            let entry = self.entries.remove(pos);
            let pic = entry.picture.clone();
            self.entries.push(entry);
            self.hits = self.hits.saturating_add(1);
            return Rc::new(pic);
        }
        self.misses = self.misses.saturating_add(1);
        let mipped = renderer
            .mip_generator()
            .generate(device, encoder, renderer.pool(), &source);
        let mips = mip_level_count_for(w, h);
        let bytes = texture_mip_bytes(w, h, mips, target_fmt);
        let pool_budget = renderer.pool().budget_bytes();
        let budget = if pool_budget == 0 {
            0
        } else {
            (pool_budget / 4).clamp(MIN_MIP_CACHE_BYTES, MAX_MIP_CACHE_BYTES)
        };
        if bytes <= budget {
            while !self.entries.is_empty()
                && (self.entries.len() >= MAX_MIPPED_PICTURES
                    || self.total_bytes.saturating_add(bytes) > budget)
            {
                let evicted = self.entries.remove(0);
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
            self.total_bytes = self.total_bytes.saturating_add(bytes);
            self.entries.push(CachedMipEntry {
                key,
                bytes,
                picture: mipped.clone(),
            });
        }
        Rc::new(mipped)
    }
}

/// Computes the exact number of hardware mip levels reachable when a 3D quad of `quad_size`
/// textured with `pic_size` is projected by `camera * world_matrix` onto `canvas_size`.
///
/// Uses the exact projective corner Jacobian (`ds/du(0) = (s1 - s0) * (w1 / w0)`) across all four
/// quad corners so oblique perspective foreshortening is bounded accurately:
/// - Returns `1` when the layer is not minified anywhere on screen (zero mip generation).
/// - Returns only the levels the projection can reach when minified (clamped to the full chain).
/// - Conservatively returns the full mip chain if any corner is at or behind the camera plane.
pub(super) fn required_3d_mip_levels(
    world_matrix: Mat4,
    quad_size: (f32, f32),
    pic_size: (u32, u32),
    camera: &Scene3dCameraState,
    canvas_size: (u32, u32),
) -> u32 {
    let (pw, ph) = (pic_size.0.max(1), pic_size.1.max(1));
    let full = mip_level_count_for(pw, ph);
    if full <= 1 {
        return 1;
    }
    let hw = quad_size.0 * 0.5;
    let hh = quad_size.1 * 0.5;
    if !hw.is_finite() || !hh.is_finite() || hw <= 0.0 || hh <= 0.0 {
        return 1;
    }
    let vp = Mat4::from_cols_array(&camera.projection) * Mat4::from_cols_array(&camera.view);
    let mvp = vp * world_matrix;
    let corners = [
        mvp * Vec4::new(-hw, -hh, 0.0, 1.0),
        mvp * Vec4::new(hw, -hh, 0.0, 1.0),
        mvp * Vec4::new(hw, hh, 0.0, 1.0),
        mvp * Vec4::new(-hw, hh, 0.0, 1.0),
    ];
    if corners.iter().any(|c| !c.is_finite() || c.w <= 1.0e-4) {
        return full;
    }
    let half_w = canvas_size.0.max(1) as f32 * 0.5;
    let half_h = canvas_size.1.max(1) as f32 * 0.5;
    let s = corners.map(|c| Vec2::new((c.x / c.w) * half_w, (c.y / c.w) * half_h));
    let w = corners.map(|c| c.w);

    let du01 = (s[1] - s[0]).length();
    let du32 = (s[2] - s[3]).length();
    let dv03 = (s[3] - s[0]).length();
    let dv12 = (s[2] - s[1]).length();

    let u_min = (du01 * (w[1] / w[0]))
        .min(du01 * (w[0] / w[1]))
        .min(du32 * (w[2] / w[3]))
        .min(du32 * (w[3] / w[2]));
    let v_min = (dv03 * (w[3] / w[0]))
        .min(dv03 * (w[0] / w[3]))
        .min(dv12 * (w[2] / w[1]))
        .min(dv12 * (w[1] / w[2]));

    let rho_u = if u_min > 1.0e-4 {
        pw as f32 / u_min
    } else {
        pw as f32
    };
    let rho_v = if v_min > 1.0e-4 {
        ph as f32 / v_min
    } else {
        ph as f32
    };
    let rho_max = rho_u.max(rho_v);
    if !rho_max.is_finite() || rho_max <= 1.05 {
        return 1;
    }
    (rho_max.log2().ceil() as u32 + 1).clamp(2, full)
}

fn is_external_3d_transform_prop(prop: &PropertyId) -> bool {
    matches!(
        prop,
        PropertyId::X
            | PropertyId::Y
            | PropertyId::Z
            | PropertyId::Width
            | PropertyId::Height
            | PropertyId::Scale
            | PropertyId::ScaleX
            | PropertyId::ScaleY
            | PropertyId::ScaleZ
            | PropertyId::Rotation
            | PropertyId::RotationX
            | PropertyId::RotationY
            | PropertyId::RotationZ
            | PropertyId::Orientation
            | PropertyId::Opacity
            | PropertyId::AnchorX
            | PropertyId::AnchorY
            | PropertyId::AnchorZ
    )
}

fn has_dynamic_content_drivers(timeline: &Timeline, layer: &Layer) -> bool {
    if !layer.motion_layers.is_empty() || !layer.motion_modifiers.is_empty() {
        return true;
    }
    let Some(kf) = timeline.keyframes(&layer.id) else {
        return false;
    };
    kf.expressions.iter().any(|e| e.enabled)
        || kf
            .links
            .iter()
            .any(|l| l.enabled && !is_external_3d_transform_prop(&l.target))
        || kf.lanes.iter().any(|lane| {
            !lane.keyframes.is_empty() && !is_external_3d_transform_prop(&lane.property)
        })
}

fn hash_f64(h: &mut DefaultHasher, v: f64) {
    let norm = if v == 0.0 { 0.0f64 } else { v };
    norm.to_bits().hash(h);
}

fn hash_opt_f64(h: &mut DefaultHasher, v: Option<f64>) {
    match v {
        Some(x) => {
            1u8.hash(h);
            hash_f64(h, x);
        }
        None => 0u8.hash(h),
    }
}

fn hash_vertices(h: &mut DefaultHasher, verts: &[MaskVertex]) {
    verts.len().hash(h);
    for v in verts {
        hash_f64(h, v.position[0]);
        hash_f64(h, v.position[1]);
        hash_f64(h, v.in_handle[0]);
        hash_f64(h, v.in_handle[1]);
        hash_f64(h, v.out_handle[0]);
        hash_f64(h, v.out_handle[1]);
    }
}

fn hash_metadata(h: &mut DefaultHasher, v: &MetadataValue) {
    match v {
        MetadataValue::Null => 0u8.hash(h),
        MetadataValue::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        MetadataValue::Number(n) => {
            2u8.hash(h);
            hash_f64(h, *n);
        }
        MetadataValue::String(s) => {
            3u8.hash(h);
            s.hash(h);
        }
        MetadataValue::Array(arr) => {
            4u8.hash(h);
            arr.len().hash(h);
            for item in arr {
                hash_metadata(h, item);
            }
        }
        MetadataValue::Object(map) => {
            5u8.hash(h);
            map.len().hash(h);
            for (k, val) in map {
                k.hash(h);
                hash_metadata(h, val);
            }
        }
    }
}

fn hash_shape_style(h: &mut DefaultHasher, s: &ShapeStyle, metadata: Option<&MetadataValue>) {
    // A new field must be added to the hash below: this pattern stops compiling until it is.
    let ShapeStyle {
        shape: _,
        corner_radius: _,
        aspect_locked: _,
        path_closed: _,
        fill_enabled: _,
        fill_color: _,
        fill_gradient: _,
        stroke_enabled: _,
        stroke_color: _,
        stroke_width: _,
        stroke_cap: _,
        stroke_join: _,
        stroke_miter_limit: _,
        trim_start: _,
        trim_end: _,
        trim_offset: _,
        taper_start_width: _,
        taper_end_width: _,
        taper_start_length: _,
        taper_end_length: _,
        live_path_vertices: _,
    } = s;
    match &s.shape {
        MaskShapeKind::Rectangle => 0u8.hash(h),
        MaskShapeKind::Ellipse => 1u8.hash(h),
        MaskShapeKind::Circle => 2u8.hash(h),
        MaskShapeKind::Triangle(d) => {
            3u8.hash(h);
            (match d {
                TriangleDirection::Up => 0u8,
                TriangleDirection::Down => 1,
                TriangleDirection::Left => 2,
                TriangleDirection::Right => 3,
            })
            .hash(h);
        }
        MaskShapeKind::Star {
            points,
            inner_radius,
        } => {
            4u8.hash(h);
            hash_f64(h, *points);
            hash_f64(h, *inner_radius);
        }
        MaskShapeKind::Polygon { points } => {
            5u8.hash(h);
            hash_f64(h, *points);
        }
        MaskShapeKind::Heart => 6u8.hash(h),
        MaskShapeKind::Path(verts) => {
            7u8.hash(h);
            hash_vertices(h, verts);
        }
    }
    hash_f64(h, s.corner_radius);
    s.aspect_locked.hash(h);
    s.path_closed.hash(h);
    s.fill_enabled.hash(h);
    s.fill_color.hash(h);
    if let Some(g) = &s.fill_gradient {
        1u8.hash(h);
        g.start_color.hash(h);
        g.end_color.hash(h);
        hash_f64(h, g.angle_degrees);
    } else {
        0u8.hash(h);
    }
    s.stroke_enabled.hash(h);
    s.stroke_color.hash(h);
    hash_f64(h, s.stroke_width);
    (s.stroke_cap as u8).hash(h);
    (s.stroke_join as u8).hash(h);
    hash_f64(h, s.stroke_miter_limit);
    hash_f64(h, s.trim_start);
    hash_f64(h, s.trim_end);
    hash_f64(h, s.trim_offset);
    hash_f64(h, s.taper_start_width);
    hash_f64(h, s.taper_end_width);
    hash_f64(h, s.taper_start_length);
    hash_f64(h, s.taper_end_length);
    if let Some(v) = &s.live_path_vertices {
        1u8.hash(h);
        hash_vertices(h, v);
    } else {
        0u8.hash(h);
    }
    if let Some(m) = metadata {
        1u8.hash(h);
        hash_metadata(h, m);
    } else {
        0u8.hash(h);
    }
}

fn hash_text_style(h: &mut DefaultHasher, t: &TextStyle) {
    // A new field must be added to the hash below: this pattern stops compiling until it is.
    let TextStyle {
        text: _,
        font_size: _,
        font_family: _,
        font_weight: _,
        color: _,
        letter_spacing: _,
        line_height: _,
        align: _,
        vertical: _,
        padding: _,
        background: _,
        background_radius: _,
        underline: _,
        stroke: _,
        shadow: _,
        spans: _,
        inline: _,
        preset: _,
        preset_id: _,
        motion: _,
        animators: _,
        path: _,
        text_role: _,
        caption_source: _,
    } = t;
    t.text.hash(h);
    hash_f64(h, t.font_size);
    t.font_family.hash(h);
    t.font_weight.hash(h);
    t.color.hash(h);
    hash_f64(h, t.letter_spacing);
    hash_f64(h, t.line_height);
    (match t.align {
        HAlign::Left => 0u8,
        HAlign::Center => 1,
        HAlign::Right => 2,
    })
    .hash(h);
    (match t.vertical {
        VAlign::Top => 0u8,
        VAlign::Middle => 1,
        VAlign::Bottom => 2,
    })
    .hash(h);
    hash_f64(h, t.padding);
    t.background.hash(h);
    hash_f64(h, t.background_radius);
    t.underline.hash(h);
    if let Some((w, c)) = t.stroke {
        1u8.hash(h);
        hash_f64(h, w);
        c.hash(h);
    } else {
        0u8.hash(h);
    }
    if let Some(sh) = &t.shadow {
        1u8.hash(h);
        hash_f64(h, sh.offset_x);
        hash_f64(h, sh.offset_y);
        hash_f64(h, sh.blur);
        sh.color.hash(h);
    } else {
        0u8.hash(h);
    }
    t.inline.hash(h);
    t.spans.len().hash(h);
    for sp in &t.spans {
        sp.text.hash(h);
        sp.font.family.hash(h);
        hash_f64(h, sp.font.size);
        sp.font.weight.hash(h);
        sp.font.italic.hash(h);
        hash_f64(h, sp.letter_spacing);
        sp.color.hash(h);
        sp.underline.hash(h);
        sp.own_size.hash(h);
    }
}

fn hash_transform_props(h: &mut DefaultHasher, t: Option<&TransformProperties>) {
    let Some(t) = t else {
        0u8.hash(h);
        return;
    };
    1u8.hash(h);
    hash_opt_f64(h, t.x);
    hash_opt_f64(h, t.y);
    hash_opt_f64(h, t.width);
    hash_opt_f64(h, t.height);
    hash_opt_f64(h, t.anchor_x);
    hash_opt_f64(h, t.anchor_y);
    hash_opt_f64(h, t.rotation);
    t.flip_horizontal.hash(h);
    t.flip_vertical.hash(h);
    hash_opt_f64(h, t.opacity);
    hash_opt_f64(h, t.corner_radius);
    t.aspect_ratio_locked.hash(h);
}

fn hash_transform_override(h: &mut DefaultHasher, t: Option<&TransformOverride>) {
    let Some(t) = t else {
        0u8.hash(h);
        return;
    };
    1u8.hash(h);
    hash_opt_f64(h, t.x);
    hash_opt_f64(h, t.y);
    hash_opt_f64(h, t.width);
    hash_opt_f64(h, t.height);
    hash_opt_f64(h, t.anchor_x);
    hash_opt_f64(h, t.anchor_y);
    hash_opt_f64(h, t.rotation);
    hash_opt_f64(h, t.opacity);
    hash_opt_f64(h, t.corner_radius);
    t.aspect_ratio_locked.hash(h);
}

fn hash_crop(h: &mut DefaultHasher, c: Option<&CropSettings>) {
    let Some(c) = c else {
        0u8.hash(h);
        return;
    };
    1u8.hash(h);
    hash_opt_f64(h, c.left);
    hash_opt_f64(h, c.right);
    hash_opt_f64(h, c.top);
    hash_opt_f64(h, c.bottom);
    hash_opt_f64(h, c.softness);
    c.refit.hash(h);
}

/// Computes a sound content hash for a 3D `Shape`, `Text`, or `Composition` layer whose local
/// picture pixels depend only on static state at `frame`. Returns `None` whenever any dynamic
/// driver, animation, mask, animated crop, pin, or effect could vary the local pixels per frame
/// (or across sub-frame motion-blur offsets).
fn static_3d_layer_content_hash(
    drawer: &FrameDrawer<'_, '_>,
    scene: &Scene<'_>,
    layer: &Layer,
    local_size: (f64, f64),
    frame: i64,
    omit_guide_layers: bool,
) -> Option<u64> {
    if !local_size.0.is_finite()
        || !local_size.1.is_finite()
        || local_size.0 <= 0.0
        || local_size.1 <= 0.0
    {
        return None;
    }
    if layer.pin.is_some()
        || !layer.control_overrides.is_empty()
        || has_crop_keyframes(scene, layer)
        || !scene.timeline.masks_over(layer, frame).is_empty()
        || !drawer.layer_effects(scene, layer, frame).is_empty()
        || has_dynamic_content_drivers(scene.timeline, layer)
    {
        return None;
    }
    if scene.subframe_offset != 0.0
        && scene.timeline.keyframes(&layer.id).is_some_and(|kf| {
            kf.lanes.iter().any(|l| {
                !l.keyframes.is_empty()
                    && matches!(l.property, PropertyId::Width | PropertyId::Height)
            }) || kf
                .links
                .iter()
                .any(|l| l.enabled && matches!(l.target, PropertyId::Width | PropertyId::Height))
        })
    {
        return None;
    }
    let corner_radius = layer_corner_radius(scene, layer, frame);
    let aspect_ratio_locked = layer
        .live
        .as_ref()
        .and_then(|l| l.aspect_ratio_locked)
        .or_else(|| layer.transform.and_then(|t| t.aspect_ratio_locked));

    let mut h = DefaultHasher::new();
    drawer.format.hash(&mut h);
    omit_guide_layers.hash(&mut h);
    drawer.color.map(color_kit_hash).hash(&mut h);
    hash_f64(&mut h, local_size.0);
    hash_f64(&mut h, local_size.1);
    hash_f64(&mut h, corner_radius);
    aspect_ratio_locked.hash(&mut h);
    hash_crop(&mut h, layer.crop.as_ref());
    if let Some((sw, sh)) = layer.source_size {
        1u8.hash(&mut h);
        hash_f64(&mut h, sw);
        hash_f64(&mut h, sh);
    } else {
        0u8.hash(&mut h);
    }

    match &layer.content {
        Content::Shape(style) => {
            1u8.hash(&mut h);
            hash_shape_style(&mut h, style, layer.metadata.as_ref());
        }
        Content::Text(style) => {
            if style.preset
                || style.motion.is_some()
                || !style.animators.is_empty()
                || style.path.is_some()
            {
                return None;
            }
            2u8.hash(&mut h);
            hash_text_style(&mut h, style);
        }
        Content::Composition { id, .. } => {
            let (inner, local_frame) = scene.inside(drawer.project, layer, frame)?;
            if !inner.timeline.lights().is_empty()
                || !inner.timeline.cameras().is_empty()
                || inner.timeline.scene_3d() != &Scene3dSettings::default()
            {
                return None;
            }
            let inner_draws = if omit_guide_layers {
                inner.timeline.draws_for_export(local_frame)
            } else {
                inner.timeline.draws_at(local_frame)
            };
            3u8.hash(&mut h);
            id.hash(&mut h);
            hash_f64(&mut h, inner.canvas.0);
            hash_f64(&mut h, inner.canvas.1);
            hash_f64(&mut h, inner.logical.0);
            hash_f64(&mut h, inner.logical.1);
            inner.project.background.hash(&mut h);
            inner_draws.len().hash(&mut h);
            for draw in &inner_draws {
                let Draw::Layer(child) = draw else {
                    return None;
                };
                if !child.effects.is_empty()
                    || child.live_effects.is_some()
                    || !child.layer_styles.is_empty()
                    || child.track_matte.is_some()
                    || child.pin.is_some()
                    || child.parent.is_some()
                    || child.transform_3d.is_3d
                    || !child.control_overrides.is_empty()
                    || !child.motion_layers.is_empty()
                    || !child.motion_modifiers.is_empty()
                    || child.fade_in_seconds != 0.0
                    || child.fade_out_seconds != 0.0
                    || !inner.timeline.masks_over(child, local_frame).is_empty()
                {
                    return None;
                }
                if let Some(kf) = inner.timeline.keyframes(&child.id)
                    && (kf.lanes.iter().any(|l| !l.keyframes.is_empty())
                        || kf.links.iter().any(|l| l.enabled)
                        || kf.expressions.iter().any(|e| e.enabled))
                {
                    return None;
                }
                child.id.hash(&mut h);
                child.blend_mode.hash(&mut h);
                if let Some((sw, sh)) = child.source_size {
                    1u8.hash(&mut h);
                    hash_f64(&mut h, sw);
                    hash_f64(&mut h, sh);
                } else {
                    0u8.hash(&mut h);
                }
                hash_transform_props(&mut h, child.transform.as_ref());
                hash_transform_override(&mut h, child.live.as_ref());
                hash_crop(&mut h, child.crop.as_ref());
                match &child.content {
                    Content::Null => 0u8.hash(&mut h),
                    Content::Shape(st) => {
                        1u8.hash(&mut h);
                        hash_shape_style(&mut h, st, child.metadata.as_ref());
                    }
                    Content::Text(st) => {
                        if st.preset
                            || st.motion.is_some()
                            || !st.animators.is_empty()
                            || st.path.is_some()
                        {
                            return None;
                        }
                        2u8.hash(&mut h);
                        hash_text_style(&mut h, st);
                    }
                    Content::Image { media_id, fit, .. } => {
                        let (pic, dims) = (drawer.pictures)(media_id)?;
                        if drawer
                            .media_paths
                            .and_then(|m| m.get(media_id))
                            .is_some_and(|p| editor_media::picture::is_svg(p))
                        {
                            return None;
                        }
                        3u8.hash(&mut h);
                        pic.id().hash(&mut h);
                        dims.hash(&mut h);
                        fit.map(MediaFit::as_str).hash(&mut h);
                    }
                    _ => return None,
                }
            }
        }
        _ => return None,
    }
    Some(h.finish())
}

struct CachedStaticLayer {
    key: u64,
    bytes: u64,
    picture: Picture,
    is_transparent: bool,
}

/// Bounded LRU cache of rasterized (and optionally hardware-mipmapped) local pictures for static
/// 3D `Shape`, `Text`, and `Composition` layers.
#[derive(Default)]
pub(super) struct StaticLayerPictureCache {
    entries: Vec<CachedStaticLayer>,
    total_bytes: u64,
    hits: u64,
    misses: u64,
}

impl StaticLayerPictureCache {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    pub(super) fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    pub(super) fn cached_bytes(&self) -> u64 {
        self.total_bytes
    }

    fn budget_for(pool: &TexturePool) -> u64 {
        let pool_budget = pool.budget_bytes();
        if pool_budget == 0 {
            0
        } else {
            (pool_budget / 3).clamp(MIN_STATIC_3D_BYTES, MAX_STATIC_3D_BYTES)
        }
    }

    fn picture_bytes(pic: &Picture) -> u64 {
        let (w, h) = pic.dimensions();
        let levels = if pic.has_hardware_mips() {
            pic.mip_level_count()
        } else {
            1
        };
        texture_mip_bytes(w, h, levels, pic.format())
    }

    /// Returns `(picture, is_transparent, already_mip_handled)` for a 3D layer.
    /// Static layers whose content hash matches the cache are reused without re-rasterizing or
    /// rebuilding mip chains; if a cached level-0 picture later becomes minified on screen, it is
    /// upgraded once to a full hardware mip chain.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_or_get(
        &mut self,
        drawer: &FrameDrawer<'_, '_>,
        renderer: &Scene3dRenderer,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene<'_>,
        layer: &Layer,
        local_size: (f64, f64),
        world_matrix: Mat4,
        camera: &Scene3dCameraState,
        canvas_size: (u32, u32),
        frame: i64,
        omit_guide_layers: bool,
        passes: Option<&PersistentScenePasses>,
    ) -> Result<Option<(Rc<Picture>, bool, bool)>, String> {
        let Some(key) = static_3d_layer_content_hash(
            drawer,
            scene,
            layer,
            local_size,
            frame,
            omit_guide_layers,
        ) else {
            let Some((pic, is_transparent)) = prepare_3d_layer_picture(
                drawer,
                encoder,
                scene,
                layer,
                local_size,
                frame,
                omit_guide_layers,
                passes,
            )?
            else {
                return Ok(None);
            };
            return Ok(Some((pic, is_transparent, false)));
        };

        let budget = Self::budget_for(renderer.pool());
        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            let mut entry = self.entries.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            let needed = required_3d_mip_levels(
                world_matrix,
                (local_size.0 as f32, local_size.1 as f32),
                entry.picture.dimensions(),
                camera,
                canvas_size,
            );
            if needed > 1 && !entry.picture.has_hardware_mips() {
                entry.picture = renderer.mip_generator().generate(
                    drawer.device,
                    encoder,
                    renderer.pool(),
                    &entry.picture,
                );
                entry.bytes = Self::picture_bytes(&entry.picture);
            }
            let out = (Rc::new(entry.picture.clone()), entry.is_transparent, true);
            if entry.bytes <= budget {
                while !self.entries.is_empty()
                    && (self.entries.len() >= MAX_STATIC_3D_LAYERS
                        || self.total_bytes.saturating_add(entry.bytes) > budget)
                {
                    let evicted = self.entries.remove(0);
                    self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
                }
                self.total_bytes = self.total_bytes.saturating_add(entry.bytes);
                self.entries.push(entry);
            }
            self.hits = self.hits.saturating_add(1);
            return Ok(Some(out));
        }

        self.misses = self.misses.saturating_add(1);
        let Some((pic, is_transparent)) = prepare_3d_layer_picture(
            drawer,
            encoder,
            scene,
            layer,
            local_size,
            frame,
            omit_guide_layers,
            passes,
        )?
        else {
            return Ok(None);
        };
        let needed = required_3d_mip_levels(
            world_matrix,
            (local_size.0 as f32, local_size.1 as f32),
            pic.dimensions(),
            camera,
            canvas_size,
        );
        let stored_pic = if needed > 1 && !pic.has_hardware_mips() {
            renderer
                .mip_generator()
                .generate(drawer.device, encoder, renderer.pool(), &pic)
        } else {
            (*pic).clone()
        };
        let bytes = Self::picture_bytes(&stored_pic);
        if bytes <= budget {
            while !self.entries.is_empty()
                && (self.entries.len() >= MAX_STATIC_3D_LAYERS
                    || self.total_bytes.saturating_add(bytes) > budget)
            {
                let evicted = self.entries.remove(0);
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
            self.total_bytes = self.total_bytes.saturating_add(bytes);
            self.entries.push(CachedStaticLayer {
                key,
                bytes,
                picture: stored_pic.clone(),
                is_transparent,
            });
        }
        Ok(Some((Rc::new(stored_pic), is_transparent, true)))
    }
}
