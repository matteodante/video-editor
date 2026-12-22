//! One field traversal for persistent render keys and the in-memory 3D raster cache.
use super::sha256::Sha256;
use crate::project::{Content, Layer, MaskShapeKind, TriangleDirection};
use crate::shape::{ShapeStyle, shape_modifiers_from_metadata};
use crate::shape_ops::ShapeModifier;
use crate::text::TextStyle;
use editor_types::text::{StrokeCap, StrokeJoin};
use std::hash::{DefaultHasher, Hasher};

pub(super) trait StyleSink {
    fn bytes(&mut self, data: &[u8]);
    fn str(&mut self, s: &str) {
        self.u64_le(s.len() as u64);
        self.bytes(s.as_bytes());
    }
    fn u8(&mut self, v: u8) {
        self.bytes(&[v]);
    }
    fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }
    fn u32_le(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    fn u64_le(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    fn f64_le(&mut self, v: f64) {
        self.u64_le(if v == 0.0 { 0 } else { v.to_bits() });
    }
}

impl StyleSink for Sha256 {
    fn bytes(&mut self, data: &[u8]) {
        Sha256::bytes(self, data);
    }
}

impl StyleSink for DefaultHasher {
    fn bytes(&mut self, data: &[u8]) {
        self.write(data);
    }
}

/// Writes a shape or text style to a local raster key. Dynamic content must be
/// redrawn even without keyframes, including when nested in a static precomp.
pub fn hash_static_layer_style(h: &mut DefaultHasher, layer: &Layer) -> Option<()> {
    match &layer.content {
        Content::Shape(style) => {
            let modifiers = shape_modifiers_from_metadata(layer.metadata.as_ref());
            if modifiers.iter().any(|m|
                matches!(m, ShapeModifier::WigglePaths(w) if w.enabled && w.wiggles_per_second != 0.0)
            ) { return None; }
            h.u8(1);
            hash_shape_style(h, style);
            h.bool(layer.metadata.is_some());
            if let Some(meta) = &layer.metadata {
                hash_metadata_value(h, meta);
            }
        }
        Content::Text(style)
            if !style.preset
                && style.motion.is_none()
                && style.animators.is_empty()
                && style.path.is_none() =>
        {
            h.u8(2);
            hash_text_style(h, style);
        }
        _ => return None,
    }
    Some(())
}

/// An opaque box hashes as it did before backgrounds carried alpha, so opaque titles keep their cache keys.
pub(super) fn hash_text_background(h: &mut impl StyleSink, background: Option<[u8; 4]>) {
    match background {
        Some([r, g, b, 255]) => {
            h.u8(1);
            h.bytes(&[r, g, b]);
        }
        Some(rgba) => {
            h.u8(2);
            h.bytes(&rgba);
        }
        None => h.u8(0),
    }
}

pub(super) fn hash_mask_shape_kind(h: &mut impl StyleSink, shape: &MaskShapeKind) {
    match shape {
        MaskShapeKind::Rectangle => h.u8(0),
        MaskShapeKind::Ellipse => h.u8(1),
        MaskShapeKind::Circle => h.u8(2),
        MaskShapeKind::Triangle(d) => {
            h.u8(3);
            h.u8(match d {
                TriangleDirection::Up => 0,
                TriangleDirection::Down => 1,
                TriangleDirection::Left => 2,
                TriangleDirection::Right => 3,
            });
        }
        MaskShapeKind::Star {
            points,
            inner_radius,
        } => {
            h.u8(4);
            h.f64_le(*points);
            h.f64_le(*inner_radius);
        }
        MaskShapeKind::Polygon { points } => {
            h.u8(5);
            h.f64_le(*points);
        }
        MaskShapeKind::Heart => h.u8(6),
        MaskShapeKind::Path(verts) => {
            h.u8(7);
            h.u64_le(verts.len() as u64);
            for v in verts {
                h.f64_le(v.position[0]);
                h.f64_le(v.position[1]);
                h.f64_le(v.in_handle[0]);
                h.f64_le(v.in_handle[1]);
                h.f64_le(v.out_handle[0]);
                h.f64_le(v.out_handle[1]);
            }
        }
    }
}

pub(super) fn hash_text_style(h: &mut impl StyleSink, style: &TextStyle) {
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
    } = style;
    h.str(&style.text);
    h.f64_le(style.font_size);
    h.str(&style.font_family);
    h.u32_le(u32::from(style.font_weight));
    h.bytes(&style.color);
    h.f64_le(style.letter_spacing);
    h.f64_le(style.line_height);
    h.u8(style.align as u8);
    h.u8(style.vertical as u8);
    h.f64_le(style.padding);
    hash_text_background(h, style.background);
    h.f64_le(style.background_radius);
    h.bool(style.underline);
    match style.stroke {
        Some((w, c)) => {
            h.u8(1);
            h.f64_le(w);
            h.bytes(&c);
        }
        None => h.u8(0),
    }
    if let Some(sh) = style.shadow {
        h.u8(1);
        h.bytes(&sh.color);
        h.f64_le(sh.offset_x);
        h.f64_le(sh.offset_y);
        h.f64_le(sh.blur);
    } else {
        h.u8(0);
    }
    h.u64_le(style.spans.len() as u64);
    for sp in &style.spans {
        h.str(&sp.text);
        h.bytes(&sp.color);
        h.str(&sp.font.family);
        h.u32_le(u32::from(sp.font.weight));
        h.bool(sp.font.italic);
        h.f64_le(sp.font.size);
        h.bool(sp.underline);
        h.bool(sp.own_size);
        h.f64_le(sp.letter_spacing);
    }
    h.bool(style.inline);
    h.bool(style.preset);
    if let Some(motion) = &style.motion {
        h.u8(1);
        h.str(&format!("{motion:?}"));
    } else {
        h.u8(0);
    }
    // Only when present, so a title without them keeps the key it had before animators existed.
    if !style.animators.is_empty() {
        h.str(&format!("{:?}", style.animators));
    }
    if let Some(path) = &style.path {
        h.str(&format!("{path:?}"));
    }
}

pub(super) fn hash_shape_style(h: &mut impl StyleSink, style: &ShapeStyle) {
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
    } = style;
    hash_mask_shape_kind(h, &style.shape);
    h.f64_le(style.corner_radius);
    h.bool(style.aspect_locked);
    h.bool(style.path_closed);
    h.bool(style.fill_enabled);
    match style.fill_color {
        Some(c) => {
            h.u8(1);
            h.bytes(&c);
        }
        None => h.u8(0),
    }
    if let Some(grad) = style.fill_gradient {
        h.u8(1);
        h.bytes(&grad.start_color);
        h.bytes(&grad.end_color);
        h.f64_le(grad.angle_degrees);
    } else {
        h.u8(0);
    }
    h.bool(style.stroke_enabled);
    match style.stroke_color {
        Some(c) => {
            h.u8(1);
            h.bytes(&c);
        }
        None => h.u8(0),
    }
    h.f64_le(style.stroke_width);
    h.u8(match style.stroke_cap {
        StrokeCap::Butt => 0,
        StrokeCap::Round => 1,
        StrokeCap::Square => 2,
    });
    h.u8(match style.stroke_join {
        StrokeJoin::Miter => 0,
        StrokeJoin::Round => 1,
        StrokeJoin::Bevel => 2,
    });
    h.f64_le(style.stroke_miter_limit);
    h.f64_le(style.trim_start);
    h.f64_le(style.trim_end);
    h.f64_le(style.trim_offset);
    h.f64_le(style.taper_start_width);
    h.f64_le(style.taper_end_width);
    h.f64_le(style.taper_start_length);
    h.f64_le(style.taper_end_length);
    if let Some(verts) = &style.live_path_vertices {
        h.u8(1);
        h.u64_le(verts.len() as u64);
        for v in verts {
            h.f64_le(v.position[0]);
            h.f64_le(v.position[1]);
            h.f64_le(v.in_handle[0]);
            h.f64_le(v.in_handle[1]);
            h.f64_le(v.out_handle[0]);
            h.f64_le(v.out_handle[1]);
        }
    } else {
        h.u8(0);
    }
}

pub(super) fn hash_metadata_value(h: &mut impl StyleSink, val: &crate::project::MetadataValue) {
    use crate::project::MetadataValue;
    match val {
        MetadataValue::Null => h.u8(0),
        MetadataValue::Bool(b) => {
            h.u8(1);
            h.bool(*b);
        }
        MetadataValue::Number(n) => {
            h.u8(2);
            h.f64_le(*n);
        }
        MetadataValue::String(s) => {
            h.u8(3);
            h.str(s);
        }
        MetadataValue::Array(items) => {
            h.u8(4);
            h.u64_le(items.len() as u64);
            for item in items {
                hash_metadata_value(h, item);
            }
        }
        MetadataValue::Object(map) => {
            h.u8(5);
            h.u64_le(map.len() as u64);
            for (k, v) in map {
                h.str(k);
                hash_metadata_value(h, v);
            }
        }
    }
}
