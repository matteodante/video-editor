//! Where a layer's picture lands on the canvas: 0.1.11's arithmetic, ported line for line in f64 as JavaScript
//! computes it, so a placement v2 draws is the one 0.1.11 drew. Sources (`studio/src/`):
//! `runtime/composition-runtime/utils/transform-resolver.ts` (`resolveTransform`, the fit-to-canvas defaults),
//! `shared/utils/media-crop.ts` (`calculateMediaCropLayout`: contain fit, crop, refit, softness, the viewport rounded to
//! whole pixels), `runtime/renderer/canvas-item-renderer/media-draw.ts` (`calculateContainedMediaDrawLayout`: the box
//! placed on the canvas) and `canvas-item-renderer/shared.ts` (`applyItemTransformToContext`: rotation and flips about
//! the anchor, as Canvas 2D's translate / rotate / scale / translate).

/// A rectangle in canvas pixels (y down), as 0.1.11's `Rect`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Four edge amounts, as 0.1.11's `CropInsets`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

/// A clip's transform as the project stores it (`TransformProperties`): every field optional.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransformProperties {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub anchor_x: Option<f64>,
    pub anchor_y: Option<f64>,
    pub rotation: Option<f64>,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub opacity: Option<f64>,
    pub corner_radius: Option<f64>,
    pub aspect_ratio_locked: Option<bool>,
}

/// What 0.1.11's preview draws in place of an item's transform while an editor holds it (M4): the gizmo's in-flight
/// transform, converted to the item's own space, or a property field's live value (`preview[id].transform`). Each value
/// given replaces the one resolved at the frame, after the keyframes and before the parents, as 0.1.11's preview
/// renderer applies its transform override; a value not given keeps the resolved one. The editor sends it as the
/// item's `livePreview.transform`, beside the document's own values and never saved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransformOverride {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub anchor_x: Option<f64>,
    pub anchor_y: Option<f64>,
    pub rotation: Option<f64>,
    pub opacity: Option<f64>,
    pub corner_radius: Option<f64>,
    pub aspect_ratio_locked: Option<bool>,
}

impl TransformOverride {
    /// `t` with the values given here.
    pub fn apply(&self, t: &mut ResolvedTransform) {
        let pairs = [
            (self.x, &mut t.x),
            (self.y, &mut t.y),
            (self.width, &mut t.width),
            (self.height, &mut t.height),
            (self.anchor_x, &mut t.anchor_x),
            (self.anchor_y, &mut t.anchor_y),
            (self.rotation, &mut t.rotation),
            (self.opacity, &mut t.opacity),
            (self.corner_radius, &mut t.corner_radius),
        ];
        for (given, slot) in pairs {
            if let Some(v) = given {
                *slot = v;
            }
        }
    }
}

/// A transform with every value resolved (`ResolvedTransform`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTransform {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub corner_radius: f64,
}

/// `resolveTransform`: the stored values, and for the missing ones the source fitted to the canvas, centred.
pub fn resolve_transform(
    transform: Option<&TransformProperties>,
    canvas: (f64, f64),
    source: Option<(f64, f64)>,
) -> ResolvedTransform {
    let (source_width, source_height) = source.unwrap_or(canvas);
    let fit_scale = (canvas.0 / source_width).min(canvas.1 / source_height);
    let width = transform
        .and_then(|t| t.width)
        .unwrap_or(source_width * fit_scale);
    let height = transform
        .and_then(|t| t.height)
        .unwrap_or(source_height * fit_scale);
    ResolvedTransform {
        x: transform.and_then(|t| t.x).unwrap_or(0.0),
        y: transform.and_then(|t| t.y).unwrap_or(0.0),
        width,
        height,
        anchor_x: transform.and_then(|t| t.anchor_x).unwrap_or(width / 2.0),
        anchor_y: transform.and_then(|t| t.anchor_y).unwrap_or(height / 2.0),
        rotation: transform.and_then(|t| t.rotation).unwrap_or(0.0),
        opacity: transform.and_then(|t| t.opacity).unwrap_or(1.0),
        corner_radius: transform.and_then(|t| t.corner_radius).unwrap_or(0.0),
    }
}

/// A clip's crop as the project stores it (`CropSettings`): edge ratios of the fitted media, a softness against its
/// smaller side (negative inward, positive outward), and `refit` (fit the cropped window instead of the whole source).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CropSettings {
    pub left: Option<f64>,
    pub right: Option<f64>,
    pub top: Option<f64>,
    pub bottom: Option<f64>,
    pub softness: Option<f64>,
    pub refit: Option<bool>,
}

/// `ResolvedCropSettings`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedCrop {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub softness: f64,
}

/// How the media fills its box (`MediaCropFitMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitMode {
    Contain,
    Fill,
}

/// `MediaCropLayout`, in the box's own pixels (the box's top-left at 0, 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaCropLayout {
    pub media_rect: Rect,
    pub crop_viewport_rect: Rect,
    pub viewport_rect: Rect,
    pub crop_pixels: Insets,
    pub crop: ResolvedCrop,
    pub softness_pixels: f64,
    pub feather_pixels: Insets,
}

const MAX_EDGE_SUM: f64 = 0.999;

fn clamp01(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else if value >= 1.0 {
        1.0
    } else {
        value
    }
}

fn clamp_signed01(value: f64) -> f64 {
    if !value.is_finite() {
        0.0
    } else {
        value.clamp(-1.0, 1.0)
    }
}

fn clamp_axis_pair(start: f64, end: f64) -> (f64, f64) {
    let total = start + end;
    if total <= MAX_EDGE_SUM {
        return (start, end);
    }
    if total <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = MAX_EDGE_SUM / total;
    (start * scale, end * scale)
}

fn clamp_feather_axis(start: f64, end: f64, dimension: f64) -> (f64, f64) {
    if !dimension.is_finite() || dimension <= 0.0 {
        return (0.0, 0.0);
    }
    let start = start.min(dimension).max(0.0);
    let end = end.min(dimension).max(0.0);
    let total = start + end;
    if total <= dimension {
        return (start, end);
    }
    if total <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = dimension / total;
    (start * scale, end * scale)
}

/// `getCropSoftnessReferenceDimension`.
fn softness_reference(width: f64, height: f64) -> f64 {
    let w = if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    };
    let h = if height.is_finite() && height > 0.0 {
        height
    } else {
        0.0
    };
    if w == 0.0 || h == 0.0 {
        w.max(h)
    } else {
        w.min(h)
    }
}

/// `resolveCropSettings`.
pub fn resolve_crop(crop: Option<&CropSettings>) -> ResolvedCrop {
    let get = |f: fn(&CropSettings) -> Option<f64>| crop.and_then(f).unwrap_or(0.0);
    let (left, right) = clamp_axis_pair(clamp01(get(|c| c.left)), clamp01(get(|c| c.right)));
    let (top, bottom) = clamp_axis_pair(clamp01(get(|c| c.top)), clamp01(get(|c| c.bottom)));
    ResolvedCrop {
        left,
        right,
        top,
        bottom,
        softness: clamp_signed01(get(|c| c.softness)),
    }
}

/// `normalizeCropSettings`: the crop resolved (`resolve_crop`), or none when its four edges are all zero. It keeps only
/// the edges and the softness, so `refit` is dropped, and a crop of softness alone is no crop: 0.1.11's canvas path
/// normalizes every picture's crop on every frame (`applyAnimatedCropToItem`, keyframes or not), so neither reaches
/// its drawing (probed: a refit crop and a plain one draw the same frame, a softness-only crop none).
pub fn normalize_crop(crop: Option<&CropSettings>) -> Option<CropSettings> {
    let crop = crop?;
    let r = resolve_crop(Some(crop));
    if r.left == 0.0 && r.right == 0.0 && r.top == 0.0 && r.bottom == 0.0 {
        return None;
    }
    Some(CropSettings {
        left: Some(r.left),
        right: Some(r.right),
        top: Some(r.top),
        bottom: Some(r.bottom),
        softness: Some(r.softness),
        refit: None,
    })
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// `calculateContainedRect`: the source fitted inside the container, centred.
pub fn contained_rect(sw: f64, sh: f64, cw: f64, ch: f64) -> Rect {
    if ![sw, sh, cw, ch].into_iter().all(positive_finite) {
        return Rect {
            x: 0.0,
            y: 0.0,
            width: cw.max(0.0),
            height: ch.max(0.0),
        };
    }
    let fit_scale = (cw / sw).min(ch / sh);
    let width = sw * fit_scale;
    let height = sh * fit_scale;
    Rect {
        x: (cw - width) / 2.0,
        y: (ch - height) / 2.0,
        width,
        height,
    }
}

fn refit_media_rect(sw: f64, sh: f64, cw: f64, ch: f64, crop: &ResolvedCrop) -> Rect {
    let remaining_w = (1.0 - crop.left - crop.right).max(1e-6);
    let remaining_h = (1.0 - crop.top - crop.bottom).max(1e-6);
    let cropped_w = sw * remaining_w;
    let cropped_h = sh * remaining_h;
    let fitted = contained_rect(cropped_w, cropped_h, cw, ch);
    let scale = fitted.width / cropped_w;
    Rect {
        x: fitted.x - sw * crop.left * scale,
        y: fitted.y - sh * crop.top * scale,
        width: sw * scale,
        height: sh * scale,
    }
}

/// `calculateMediaCropLayout`: the media fitted in a box of `container` pixels, cropped, the visible window rounded
/// outward to whole pixels, and the soft edges' widths.
pub fn media_crop_layout(
    source: (f64, f64),
    container: (f64, f64),
    crop: Option<&CropSettings>,
    fit: FitMode,
) -> MediaCropLayout {
    let (sw, sh) = source;
    let (cw, ch) = container;
    let resolved = resolve_crop(crop);
    let valid = [sw, sh, cw, ch].into_iter().all(positive_finite);
    let media_rect = if crop.and_then(|c| c.refit) == Some(true) && valid {
        refit_media_rect(sw, sh, cw, ch, &resolved)
    } else if fit == FitMode::Fill {
        Rect {
            x: 0.0,
            y: 0.0,
            width: cw.max(0.0),
            height: ch.max(0.0),
        }
    } else {
        contained_rect(sw, sh, cw, ch)
    };
    let crop_pixels = Insets {
        left: media_rect.width * resolved.left,
        right: media_rect.width * resolved.right,
        top: media_rect.height * resolved.top,
        bottom: media_rect.height * resolved.bottom,
    };
    let crop_viewport_rect = Rect {
        x: media_rect.x + crop_pixels.left,
        y: media_rect.y + crop_pixels.top,
        width: (media_rect.width - crop_pixels.left - crop_pixels.right).max(0.0),
        height: (media_rect.height - crop_pixels.top - crop_pixels.bottom).max(0.0),
    };
    // `cropSignedRatioToPixels`
    let reference = softness_reference(media_rect.width, media_rect.height);
    let raw_softness = if reference.is_finite() && reference > 0.0 {
        clamp_signed01(resolved.softness) * reference
    } else {
        0.0
    };
    let softness_pixels = raw_softness.abs();
    let outward = |edge: f64| {
        if edge > 0.0 {
            softness_pixels.min(edge)
        } else {
            0.0
        }
    };
    let outer = if raw_softness > 0.0 {
        Insets {
            left: outward(crop_pixels.left),
            right: outward(crop_pixels.right),
            top: outward(crop_pixels.top),
            bottom: outward(crop_pixels.bottom),
        }
    } else {
        Insets::default()
    };
    // Rounded to pixel boundaries, as 0.1.11 does ("fractional viewport edges cause 1px seams")
    let raw_x = crop_viewport_rect.x - outer.left;
    let raw_y = crop_viewport_rect.y - outer.top;
    let raw_r = raw_x + (crop_viewport_rect.width + outer.left + outer.right).max(0.0);
    let raw_b = raw_y + (crop_viewport_rect.height + outer.top + outer.bottom).max(0.0);
    let viewport_rect = Rect {
        x: raw_x.floor(),
        y: raw_y.floor(),
        width: raw_r.ceil() - raw_x.floor(),
        height: raw_b.ceil() - raw_y.floor(),
    };
    let feather_in = |edge: f64, outer_edge: f64| {
        if edge > 0.0 {
            if raw_softness > 0.0 {
                outer_edge
            } else {
                softness_pixels
            }
        } else {
            0.0
        }
    };
    let (left, right) = clamp_feather_axis(
        feather_in(crop_pixels.left, outer.left),
        feather_in(crop_pixels.right, outer.right),
        viewport_rect.width,
    );
    let (top, bottom) = clamp_feather_axis(
        feather_in(crop_pixels.top, outer.top),
        feather_in(crop_pixels.bottom, outer.bottom),
        viewport_rect.height,
    );
    MediaCropLayout {
        media_rect,
        crop_viewport_rect,
        viewport_rect,
        crop_pixels,
        crop: resolved,
        softness_pixels,
        feather_pixels: Insets {
            left,
            right,
            top,
            bottom,
        },
    }
}

/// A 2D affine map, Canvas 2D's `DOMMatrix(a, b, c, d, e, f)`: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    /// `self` with `m` composed on its local side, as Canvas 2D's `translate`, `rotate` and `scale` post-multiply the
    /// current matrix: a point goes through `m` first, then through `self`.
    fn then_local(self, m: Affine) -> Affine {
        Affine {
            a: self.a * m.a + self.c * m.b,
            b: self.b * m.a + self.d * m.b,
            c: self.a * m.c + self.c * m.d,
            d: self.b * m.c + self.d * m.d,
            e: self.a * m.e + self.c * m.f + self.e,
            f: self.b * m.e + self.d * m.f + self.f,
        }
    }

    pub fn translate(self, x: f64, y: f64) -> Self {
        self.then_local(Affine {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: x,
            f: y,
        })
    }

    pub fn rotate(self, radians: f64) -> Self {
        let (s, c) = radians.sin_cos();
        self.then_local(Affine {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.0,
            f: 0.0,
        })
    }

    pub fn scale(self, x: f64, y: f64) -> Self {
        self.then_local(Affine {
            a: x,
            b: 0.0,
            c: 0.0,
            d: y,
            e: 0.0,
            f: 0.0,
        })
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// The inverse map (canvas to layer), `None` when the map is singular.
    pub fn inverse(&self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        Some(Affine {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        })
    }
}

/// `applyItemTransformToContext`: the layer's map onto the canvas, rotation (degrees, clockwise) and flips about the
/// anchor; the identity when there is neither, as 0.1.11 leaves the context untouched then.
pub fn layer_matrix(
    t: &ResolvedTransform,
    flip_h: bool,
    flip_v: bool,
    canvas: (f64, f64),
) -> Affine {
    let left = canvas.0 / 2.0 + t.x - t.width / 2.0;
    let top = canvas.1 / 2.0 + t.y - t.height / 2.0;
    let center_x = left + t.anchor_x;
    let center_y = top + t.anchor_y;
    let (sx, sy) = (
        if flip_h { -1.0 } else { 1.0 },
        if flip_v { -1.0 } else { 1.0 },
    );
    if t.rotation == 0.0 && !flip_h && !flip_v {
        return Affine::IDENTITY;
    }
    let mut m = Affine::IDENTITY.translate(center_x, center_y);
    if t.rotation != 0.0 {
        m = m.rotate(t.rotation * std::f64::consts::PI / 180.0);
    }
    if flip_h || flip_v {
        m = m.scale(sx, sy);
    }
    m.translate(-center_x, -center_y)
}

/// Where one media layer is drawn: `calculateContainedMediaDrawLayout` (the box placed on the canvas) under the layer's
/// matrix. `media_rect` and `viewport_rect` are in the layer's own space (canvas pixels before `matrix`): the picture
/// fills `media_rect` and shows only inside `viewport_rect`, whose soft edges are `feather_pixels` wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaPlacement {
    pub matrix: Affine,
    pub media_rect: Rect,
    pub viewport_rect: Rect,
    pub feather_pixels: Insets,
    pub opacity: f64,
}

pub fn place_media(
    source: (f64, f64),
    t: &ResolvedTransform,
    flip_h: bool,
    flip_v: bool,
    canvas: (f64, f64),
    crop: Option<&CropSettings>,
    fit: FitMode,
) -> MediaPlacement {
    let left = canvas.0 / 2.0 + t.x - t.width / 2.0;
    let top = canvas.1 / 2.0 + t.y - t.height / 2.0;
    let layout = media_crop_layout(source, (t.width, t.height), crop, fit);
    let shift = |r: Rect| Rect {
        x: left + r.x,
        y: top + r.y,
        width: r.width,
        height: r.height,
    };
    MediaPlacement {
        matrix: layer_matrix(t, flip_h, flip_v, canvas),
        media_rect: shift(layout.media_rect),
        viewport_rect: shift(layout.viewport_rect),
        feather_pixels: layout.feather_pixels,
        opacity: t.opacity,
    }
}
