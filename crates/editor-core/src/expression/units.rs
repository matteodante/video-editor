//! Native units to After Effects units and back.
//!
//! The engine keeps a layer's position as its offset from the composition centre and opacity in
//! `0..1`; After Effects counts position from the composition's top-left corner and opacity in
//! `0..100`. Every other property means the same number in both (rotation in degrees, scale in
//! percent, anchor in layer pixels from the box's top-left corner, colours `[r, g, b, a]` in
//! `0..1`). `width` and `height` are those of the composition the property's layer belongs to.

use editor_types::property::{PropertyId, PropertyValue};

/// Whether converting `id` needs the composition size.
pub(super) fn needs_comp_size(id: &PropertyId) -> bool {
    matches!(id, PropertyId::X | PropertyId::Y | PropertyId::Position)
}

pub(super) fn to_ae(
    id: &PropertyId,
    value: PropertyValue,
    width: f64,
    height: f64,
) -> PropertyValue {
    convert(id, value, width / 2.0, height / 2.0, |o| o * 100.0)
}

pub(super) fn to_native(
    id: &PropertyId,
    value: PropertyValue,
    width: f64,
    height: f64,
) -> PropertyValue {
    convert(id, value, -width / 2.0, -height / 2.0, |o| o / 100.0)
}

fn convert(
    id: &PropertyId,
    value: PropertyValue,
    dx: f64,
    dy: f64,
    opacity: fn(f64) -> f64,
) -> PropertyValue {
    match (id, value) {
        (PropertyId::X, PropertyValue::Scalar(x)) => PropertyValue::Scalar(x + dx),
        (PropertyId::Y, PropertyValue::Scalar(y)) => PropertyValue::Scalar(y + dy),
        (PropertyId::Position, PropertyValue::Vec2([x, y])) => {
            PropertyValue::Vec2([x + dx, y + dy])
        }
        (PropertyId::Position, PropertyValue::Vec3([x, y, z])) => {
            PropertyValue::Vec3([x + dx, y + dy, z])
        }
        (PropertyId::Opacity, PropertyValue::Scalar(o)) => PropertyValue::Scalar(opacity(o)),
        (_, value) => value,
    }
}
