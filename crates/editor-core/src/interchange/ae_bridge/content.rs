use super::AeImportReport;
use super::keyframes::{convert_property_keyframes, import_property_expression};
use super::schema::{AeProperty, AeShapeData, AeTextData};
use super::values::{
    ae_path_to_normalized_vertices, rgb_from_unit_vec, value_as_f64, value_as_rgb_u8, value_as_vec2,
};
use crate::keyframes::ItemKeyframes;
use crate::project::types::MaskShapeKind;
use crate::shape::ShapeStyle;
use crate::text::{HAlign, TextStyle, VAlign};
use crate::text_animator::{
    AnimatorProperties, RangeSelector, RangeShape, RangeUnits, SelectorBasis, SelectorMode,
    TextAnimator, TextSelector,
};
use editor_types::property::PropertyId;
use editor_types::text::{StrokeCap, StrokeJoin};

pub(super) fn convert_text_content(
    data: Option<&AeTextData>,
    from: i64,
    fps: f64,
    layer_id: &str,
    track_id: &str,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> TextStyle {
    let Some(td) = data else {
        return default_text_style("");
    };
    let st = &td.source_text;
    let font_size = if st.font_size.is_finite() && st.font_size > 1.0 {
        st.font_size
    } else {
        64.0
    };
    let line_height = st
        .leading
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|l| (l / font_size).clamp(0.6, 4.0))
        .unwrap_or(1.2);
    let align = match st.justification.to_ascii_lowercase().as_str() {
        "left" => HAlign::Left,
        "right" => HAlign::Right,
        _ => HAlign::Center,
    };
    let color = rgb_from_unit_vec(st.fill_color.as_deref()).unwrap_or([255, 255, 255]);
    let stroke = st
        .stroke_color
        .as_deref()
        .and_then(|c| rgb_from_unit_vec(Some(c)))
        .filter(|_| st.stroke_width > 0.0)
        .map(|rgb| (st.stroke_width, rgb));

    if let Some(expr) = st.expression.as_deref().filter(|s| !s.trim().is_empty()) {
        let prop = AeProperty {
            value: None,
            expression: Some(expr.to_owned()),
            expression_enabled: st.expression_enabled,
            keyframes: Vec::new(),
        };
        import_property_expression(
            PropertyId::SourceText,
            &prop,
            layer_id,
            track_id,
            item_kf,
            report,
        );
    }

    let mut animators = Vec::new();
    for (a_idx, ae_anim) in td.animators.iter().enumerate() {
        let anim_id = format!("anim-{}", a_idx + 1);
        let mut props = AnimatorProperties::default();
        if let Some(p) = &ae_anim.properties.position
            && let Some(v) = value_as_vec2(p.value.as_ref())
        {
            props.position = Some(v);
        }
        if let Some(p) = &ae_anim.properties.scale
            && let Some(v) = value_as_vec2(p.value.as_ref())
        {
            props.scale = Some(v);
        }
        if let Some(p) = &ae_anim.properties.rotation
            && let Some(v) = value_as_f64(p.value.as_ref())
        {
            props.rotation = Some(v);
        }
        if let Some(p) = &ae_anim.properties.tracking
            && let Some(v) = value_as_f64(p.value.as_ref())
        {
            props.tracking = Some(v);
        }
        if let Some(p) = &ae_anim.properties.opacity
            && let Some(v) = value_as_f64(p.value.as_ref())
        {
            props.opacity = Some(v.clamp(0.0, 100.0));
        }
        if let Some(p) = &ae_anim.properties.fill_color
            && let Some(rgb) = value_as_rgb_u8(p.value.as_ref())
        {
            props.fill_color = Some(rgb);
        }

        let mut selectors = Vec::new();
        for (s_idx, ae_sel) in ae_anim.selectors.iter().enumerate() {
            let sel_id = format!("range-{}", s_idx + 1);
            let mut rs = RangeSelector {
                id: sel_id.clone(),
                mode: SelectorMode::Add,
                based_on: SelectorBasis::parse(&ae_sel.based_on)
                    .unwrap_or(SelectorBasis::Characters),
                units: RangeUnits::parse(&ae_sel.units).unwrap_or(RangeUnits::Percent),
                shape: RangeShape::parse(&ae_sel.shape).unwrap_or(RangeShape::Square),
                ..RangeSelector::default()
            };
            if let Some(v) = ae_sel
                .start
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
            {
                rs.start = v;
            }
            if let Some(v) = ae_sel
                .end
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
            {
                rs.end = v;
            }
            if let Some(v) = ae_sel
                .offset
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
            {
                rs.offset = v;
            }
            if let Some(v) = ae_sel.smoothness.filter(|v| v.is_finite()) {
                rs.smoothness = v.clamp(0.0, 100.0);
            }
            if let Some(v) = ae_sel.ease_high.filter(|v| v.is_finite()) {
                rs.ease_high = v.clamp(-100.0, 100.0);
            }
            if let Some(v) = ae_sel.ease_low.filter(|v| v.is_finite()) {
                rs.ease_low = v.clamp(-100.0, 100.0);
            }
            for (param_name, prop_opt) in [
                ("start", &ae_sel.start),
                ("end", &ae_sel.end),
                ("offset", &ae_sel.offset),
            ] {
                if let Some(prop) = prop_opt
                    && let Some(lane) = convert_property_keyframes(
                        PropertyId::TextSelector {
                            animator_id: anim_id.clone(),
                            selector_id: sel_id.clone(),
                            param: param_name.to_owned(),
                        },
                        prop,
                        from,
                        fps,
                        None,
                        None,
                    )
                {
                    report.keyframes_imported += lane.keyframes.len();
                    item_kf.lanes.push(lane);
                }
            }
            selectors.push(TextSelector::Range(rs));
        }

        animators.push(TextAnimator {
            id: anim_id,
            name: if ae_anim.name.trim().is_empty() {
                format!("Animator {}", a_idx + 1)
            } else {
                ae_anim.name.clone()
            },
            enabled: ae_anim.enabled,
            properties: props,
            selectors,
        });
    }

    TextStyle {
        text: st.text.clone(),
        font_size,
        font_family: if st.font.trim().is_empty() {
            "Inter".into()
        } else {
            st.font.clone()
        },
        font_weight: 400,
        color,
        letter_spacing: if st.tracking.is_finite() {
            st.tracking * font_size / 1000.0
        } else {
            0.0
        },
        line_height,
        align,
        vertical: VAlign::Middle,
        padding: 0.0,
        background: None,
        background_radius: 0.0,
        underline: false,
        stroke,
        shadow: None,
        spans: Vec::new(),
        inline: false,
        preset: false,
        preset_id: None,
        motion: None,
        animators,
        path: None,
        text_role: None,
        caption_source: None,
    }
}

fn default_text_style(text: &str) -> TextStyle {
    TextStyle {
        text: text.to_owned(),
        font_size: 64.0,
        font_family: "Inter".into(),
        font_weight: 400,
        color: [255, 255, 255],
        letter_spacing: 0.0,
        line_height: 1.2,
        align: HAlign::Center,
        vertical: VAlign::Middle,
        padding: 0.0,
        background: None,
        background_radius: 0.0,
        underline: false,
        stroke: None,
        shadow: None,
        spans: Vec::new(),
        inline: false,
        preset: false,
        preset_id: None,
        motion: None,
        animators: Vec::new(),
        path: None,
        text_role: None,
        caption_source: None,
    }
}

pub(super) fn convert_shape_content(
    data: Option<&AeShapeData>,
    comp_w: f64,
    comp_h: f64,
) -> ShapeStyle {
    let Some(sh) = data else {
        return ShapeStyle {
            shape: MaskShapeKind::Rectangle,
            corner_radius: 0.0,
            aspect_locked: false,
            path_closed: true,
            fill_enabled: true,
            fill_color: Some([255, 255, 255]),
            fill_gradient: None,
            stroke_enabled: false,
            stroke_color: None,
            stroke_width: 0.0,
            stroke_cap: StrokeCap::Butt,
            stroke_join: StrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            trim_start: 0.0,
            trim_end: 100.0,
            trim_offset: 0.0,
            taper_start_width: 100.0,
            taper_end_width: 100.0,
            taper_start_length: 0.0,
            taper_end_length: 0.0,
            live_path_vertices: None,
        };
    };

    let (w, h) = match sh.size.as_deref() {
        Some([sw, sh_h, ..]) if sw.is_finite() && *sw > 0.0 && sh_h.is_finite() && *sh_h > 0.0 => {
            (*sw, *sh_h)
        }
        _ => (comp_w, comp_h),
    };

    let (shape, path_closed) = match sh.shape_kind.to_ascii_lowercase().as_str() {
        "ellipse" => (MaskShapeKind::Ellipse, true),
        "path" => {
            if let Some(p) = &sh.path {
                let verts = ae_path_to_normalized_vertices(p, w, h);
                if verts.len() >= 2 {
                    (MaskShapeKind::Path(verts), p.closed)
                } else {
                    (MaskShapeKind::Rectangle, true)
                }
            } else {
                (MaskShapeKind::Rectangle, true)
            }
        }
        _ => (MaskShapeKind::Rectangle, true),
    };

    let fill_color = rgb_from_unit_vec(sh.fill_color.as_deref());
    let stroke_color = rgb_from_unit_vec(sh.stroke_color.as_deref());
    let stroke_enabled = stroke_color.is_some() && sh.stroke_width > 0.0;

    ShapeStyle {
        shape,
        corner_radius: sh.corner_radius.max(0.0),
        aspect_locked: false,
        path_closed,
        fill_enabled: fill_color.is_some() || !stroke_enabled,
        fill_color: fill_color.or(Some([255, 255, 255])),
        fill_gradient: None,
        stroke_enabled,
        stroke_color,
        stroke_width: sh.stroke_width.max(0.0),
        stroke_cap: StrokeCap::Round,
        stroke_join: StrokeJoin::Round,
        stroke_miter_limit: 4.0,
        trim_start: 0.0,
        trim_end: 100.0,
        trim_offset: 0.0,
        taper_start_width: 100.0,
        taper_end_width: 100.0,
        taper_start_length: 0.0,
        taper_end_length: 0.0,
        live_path_vertices: None,
    }
}
