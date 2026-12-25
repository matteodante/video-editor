use std::collections::{BTreeMap, HashMap};

use super::content::{convert_shape_content, convert_text_content};
use super::keyframes::{
    convert_property_keyframes, extract_control_value, import_property_expression,
    is_item_kf_empty, parse_expression_control_kind,
};
use super::scene3d::{convert_camera_layer, convert_light_layer};
use super::schema::AeComp;
use super::transform::convert_transform;
use super::values::{
    ae_path_to_normalized_vertices, rgb_from_unit_vec, sec_to_frame, value_as_f64,
    value_as_first_f64,
};
use super::{AeImportReport, AeUnsupportedEffect};
use crate::audio::mixer::Routing;
use crate::graph::{Binding, Control, Reference};
use crate::interchange::{InterchangeWarning, TimelineMarker, file_url_to_path};
use crate::keyframes::ItemKeyframes;
use crate::project::types::{
    AdjustmentLayer, AudioItem, AutoOrientMode, Camera3D, Content, EmbeddedAudio, Layer, Light3D,
    MaskBooleanMode, MaskLayer, MaskShapeKind, MetadataValue, Timeline, Track, TrackMatte,
    TrackMatteMode,
};
use crate::shape::ShapeStyle;
use crate::time::to_rate;
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;
use editor_types::blend::BLEND_MODES;
use editor_types::property::PropertyId;
use editor_types::text::{StrokeCap, StrokeJoin};

const MAX_LAYERS_PER_COMP: usize = 2_048;

#[allow(clippy::too_many_arguments)]
pub(super) fn convert_composition(
    comp: &AeComp,
    width: u32,
    height: u32,
    fps: f64,
    comp_dims: &HashMap<&str, (u32, u32, f64)>,
    media: &mut HashMap<String, String>,
    media_by_path: &mut BTreeMap<String, String>,
    next_media_seq: &mut usize,
    report: &mut AeImportReport,
) -> (Timeline, Vec<TimelineMarker>) {
    let comp_w = f64::from(width);
    let comp_h = f64::from(height);
    let comp_dur_frames = if comp.duration.is_finite() && comp.duration > 0.0 {
        (comp.duration * fps).round().max(1.0) as i64
    } else {
        (5.0 * fps).round() as i64
    };

    let mut tracks: Vec<Track> = Vec::new();
    let mut layers: Vec<Layer> = Vec::new();
    let mut audio: Vec<AudioItem> = Vec::new();
    let mut masks: Vec<MaskLayer> = Vec::new();
    let mut adjustments: Vec<AdjustmentLayer> = Vec::new();
    let mut cameras: Vec<Camera3D> = Vec::new();
    let mut lights: Vec<Light3D> = Vec::new();
    let mut keyframes: HashMap<String, ItemKeyframes> = HashMap::new();

    let layer_count = comp.layers.len().min(MAX_LAYERS_PER_COMP);
    let mut index_to_id: HashMap<i64, String> = HashMap::with_capacity(layer_count);
    for (pos, ae_layer) in comp.layers.iter().take(layer_count).enumerate() {
        let idx = if ae_layer.index > 0 {
            ae_layer.index
        } else {
            (pos + 1) as i64
        };
        let id = if !ae_layer.id.trim().is_empty() {
            ae_layer.id.clone()
        } else {
            format!("{}-layer-{idx}", comp.id)
        };
        index_to_id.insert(idx, id);
    }

    for (pos, ae_layer) in comp.layers.iter().take(layer_count).enumerate() {
        let idx = if ae_layer.index > 0 {
            ae_layer.index
        } else {
            (pos + 1) as i64
        };
        let layer_id = index_to_id
            .get(&idx)
            .cloned()
            .unwrap_or_else(|| format!("{}-layer-{idx}", comp.id));
        let track_id = format!("ae-track-{}-{idx}", comp.id);
        let order = (layer_count.saturating_sub(pos)) as f64;
        tracks.push(Track {
            id: track_id.clone(),
            order,
            visible: ae_layer.enabled,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        });

        let effective_in = if ae_layer.in_point.is_finite() {
            ae_layer.in_point.max(0.0)
        } else {
            0.0
        };
        let layer_start_time = if ae_layer.start_time.is_finite() {
            ae_layer.start_time
        } else {
            0.0
        };
        let from = sec_to_frame(effective_in, fps).max(0);
        let out_frame = if ae_layer.out_point.is_finite() && ae_layer.out_point > ae_layer.in_point
        {
            sec_to_frame(ae_layer.out_point, fps)
        } else {
            comp_dur_frames
        };
        let duration_in_frames = (out_frame - from).max(1);
        let parent_id = ae_layer
            .parent_index
            .and_then(|pi| index_to_id.get(&pi).cloned());

        for fx in &ae_layer.effects {
            if fx.is_expression_control {
                continue;
            }
            let status_note = if fx.enabled { "" } else { " [disabled]" };
            report.unsupported_effects.push(AeUnsupportedEffect {
                comp_name: comp.name.clone(),
                layer_id: layer_id.clone(),
                layer_name: ae_layer.name.clone(),
                effect_name: fx.name.clone(),
                match_name: fx.match_name.clone(),
            });
            report.warnings.push(InterchangeWarning::warning(
                "unsupported_ae_effect",
                Some(track_id.clone()),
                Some(layer_id.clone()),
                format!(
                    "Unsupported After Effects effect `{}` ({}){} on layer `{}` in comp `{}` was skipped",
                    fx.name, fx.match_name, status_note, ae_layer.name, comp.name
                ),
            ));
        }

        let kind_lower = ae_layer.kind.trim().to_ascii_lowercase();
        let mut item_kf = ItemKeyframes::default();

        for (c_idx, ctrl) in ae_layer.expression_controls.iter().enumerate() {
            if !ctrl.enabled {
                continue;
            }
            if let Some(kind) = parse_expression_control_kind(&ctrl.kind) {
                let ctrl_id = format!("ctrl-{idx}-{}", c_idx + 1);
                let val = extract_control_value(kind, ctrl.property.as_ref());
                item_kf.controls.push(Control {
                    id: ctrl_id.clone(),
                    name: if ctrl.name.trim().is_empty() {
                        format!("Control {}", c_idx + 1)
                    } else {
                        ctrl.name.clone()
                    },
                    kind,
                    value: val,
                });
                report.expression_controls_imported += 1;
                if let Some(prop) = &ctrl.property {
                    let pid = PropertyId::ExpressionControl {
                        kind,
                        control_id: ctrl_id,
                    };
                    if let Some(lane) =
                        convert_property_keyframes(pid.clone(), prop, from, fps, None, None)
                    {
                        report.keyframes_imported += lane.keyframes.len();
                        item_kf.lanes.push(lane);
                    }
                    import_property_expression(
                        pid,
                        prop,
                        &layer_id,
                        &track_id,
                        &mut item_kf,
                        report,
                    );
                }
            }
        }

        if kind_lower == "camera" {
            let cam = convert_camera_layer(
                ae_layer,
                &layer_id,
                &track_id,
                from,
                duration_in_frames,
                comp_w,
                comp_h,
                fps,
                parent_id,
                &mut item_kf,
                report,
            );
            cameras.push(cam);
            report.cameras_imported += 1;
            report.layers_imported += 1;
            report.layers_3d += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        if kind_lower == "light" {
            let light = convert_light_layer(
                ae_layer,
                &layer_id,
                &track_id,
                from,
                duration_in_frames,
                comp_w,
                comp_h,
                fps,
                parent_id,
                &mut item_kf,
                report,
            );
            lights.push(light);
            report.lights_imported += 1;
            report.layers_imported += 1;
            report.layers_3d += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        if kind_lower == "adjustment" {
            let mut meta = BTreeMap::new();
            meta.insert("name".into(), MetadataValue::String(ae_layer.name.clone()));
            adjustments.push(AdjustmentLayer {
                id: layer_id.clone(),
                track_id: track_id.clone(),
                from,
                duration_in_frames,
                effects: Vec::new(),
                live_effects: None,
                metadata: Some(MetadataValue::Object(meta)),
                enabled: true,
            });
            report.adjustment_layers += 1;
            report.layers_imported += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        let is_footage_kind = !matches!(
            kind_lower.as_str(),
            "camera" | "light" | "adjustment" | "null" | "text" | "shape" | "solid" | "precomp"
        );
        let is_audio_only = kind_lower == "audio"
            || (is_footage_kind
                && !ae_layer.source.is_still
                && !is_still_extension(&ae_layer.source.footage_path)
                && (is_audio_extension(&ae_layer.source.footage_path)
                    || ae_layer.source.has_video == Some(false)
                    || (ae_layer.source.width == Some(0.0)
                        && ae_layer.source.height == Some(0.0)
                        && !ae_layer.source.footage_path.trim().is_empty())));
        if is_audio_only {
            if let Some(tr) = tracks.last_mut() {
                tr.muted = !ae_layer.enabled;
            }
            let media_id = register_media_path(
                &ae_layer.source.footage_path,
                media,
                media_by_path,
                next_media_seq,
            );
            let speed = stretch_to_speed(ae_layer.stretch);
            let src_start = ((effective_in - layer_start_time).max(0.0) * speed * fps).round();
            let mut meta = BTreeMap::new();
            if !ae_layer.name.is_empty() {
                meta.insert("name".into(), MetadataValue::String(ae_layer.name.clone()));
            }
            audio.push(AudioItem {
                id: layer_id.clone(),
                track_id,
                media_id,
                composition_id: None,
                from,
                duration_in_frames,
                source_start: src_start.max(0.0).floor() as i64,
                source_start_exact: src_start.max(0.0),
                source_fps: Some(fps),
                volume: 0.0,
                fade_in: (0.0, 0.0, 0.52),
                fade_out: (0.0, 0.0, 0.52),
                speed,
                is_reversed: ae_layer.stretch < 0.0,
                pitch_semitones: 0.0,
                pitch_cents: 0.0,
                eq: None,
                ducking: None,
                metadata: if meta.is_empty() {
                    None
                } else {
                    Some(MetadataValue::Object(meta))
                },
                channel_map: None,
                linked_group_id: None,
                origin_id: None,
                enabled: true,
            });
            report.layers_imported += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        let src_w = ae_layer
            .source
            .width
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(comp_w);
        let src_h = ae_layer
            .source
            .height
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(comp_h);

        let (transform_2d, transform_3d) = convert_transform(
            ae_layer,
            comp_w,
            comp_h,
            src_w,
            src_h,
            from,
            fps,
            &layer_id,
            &track_id,
            &mut item_kf,
            report,
        );
        if transform_3d.is_3d {
            report.layers_3d += 1;
        }

        let binding = parent_id.map(|pid| {
            let local_ref = Reference {
                x: transform_2d.x.unwrap_or(0.0),
                y: transform_2d.y.unwrap_or(0.0),
                width: transform_2d.width.unwrap_or(src_w),
                height: transform_2d.height.unwrap_or(src_h),
                rotation: transform_2d.rotation.unwrap_or(0.0),
                anchor_x: transform_2d.anchor_x.unwrap_or(src_w * 0.5),
                anchor_y: transform_2d.anchor_y.unwrap_or(src_h * 0.5),
                flip_horizontal: false,
                flip_vertical: false,
            };
            Binding {
                parent: Some(pid),
                parent_reference: None,
                child_local: local_ref,
                child_world: local_ref,
            }
        });

        let track_matte = parse_track_matte(&ae_layer.track_matte_type).and_then(|mode| {
            // In AE, a layer's track matte defaults to the layer directly above it (`idx - 1`).
            index_to_id.get(&(idx - 1)).map(|matte_id| TrackMatte {
                layer_id: matte_id.clone(),
                mode,
            })
        });

        let content = match kind_lower.as_str() {
            "null" => {
                report.null_layers += 1;
                Content::Null
            }
            "text" => {
                report.text_layers += 1;
                let style = convert_text_content(
                    ae_layer.text.as_ref(),
                    from,
                    fps,
                    &layer_id,
                    &track_id,
                    &mut item_kf,
                    report,
                );
                Content::Text(style)
            }
            "shape" => {
                report.shape_layers += 1;
                Content::Shape(Box::new(convert_shape_content(
                    ae_layer.shape.as_ref(),
                    comp_w,
                    comp_h,
                )))
            }
            "solid" => {
                report.shape_layers += 1;
                let color = rgb_from_unit_vec(ae_layer.source.solid_color.as_deref())
                    .unwrap_or([128, 128, 128]);
                Content::Shape(Box::new(ShapeStyle {
                    shape: MaskShapeKind::Rectangle,
                    corner_radius: 0.0,
                    aspect_locked: false,
                    path_closed: true,
                    fill_enabled: true,
                    fill_color: Some(color),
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
                }))
            }
            "precomp" => {
                let target_id = ae_layer
                    .source
                    .precomp_id
                    .clone()
                    .unwrap_or_else(|| format!("missing-precomp-{idx}"));
                let (pw, ph, pfps) = comp_dims
                    .get(target_id.as_str())
                    .copied()
                    .unwrap_or((width, height, fps));
                let speed = stretch_to_speed(ae_layer.stretch);
                if ae_layer.stretch < 0.0 {
                    report.warnings.push(InterchangeWarning::warning(
                        "unsupported_ae_reverse_stretch",
                        Some(track_id.clone()),
                        Some(layer_id.clone()),
                        format!(
                            "After Effects precomp layer `{}` has negative stretch ({}%); reversed playback is not supported and was imported forward",
                            ae_layer.name, ae_layer.stretch
                        ),
                    ));
                }
                let src_start =
                    sec_to_frame((effective_in - layer_start_time).max(0.0) * speed, pfps);
                Content::Composition {
                    id: target_id,
                    width: f64::from(pw),
                    height: f64::from(ph),
                    source_start: src_start,
                    remainder: None,
                    speed,
                    source_fps: Some(pfps),
                }
            }
            _ => {
                let media_id = register_media_path(
                    &ae_layer.source.footage_path,
                    media,
                    media_by_path,
                    next_media_seq,
                );
                if ae_layer.source.is_still || is_still_extension(&ae_layer.source.footage_path) {
                    Content::Image {
                        media_id,
                        speed: None,
                        fit: None,
                    }
                } else {
                    let speed = stretch_to_speed(ae_layer.stretch);
                    if ae_layer.stretch < 0.0 {
                        report.warnings.push(InterchangeWarning::warning(
                            "unsupported_ae_reverse_stretch",
                            Some(track_id.clone()),
                            Some(layer_id.clone()),
                            format!(
                                "After Effects video layer `{}` has negative stretch ({}%); reversed video playback is not supported and was imported forward",
                                ae_layer.name, ae_layer.stretch
                            ),
                        ));
                    }
                    let src_start =
                        ((effective_in - layer_start_time).max(0.0) * speed * fps).round();
                    let clip = VideoClip {
                        timing: ClipTiming {
                            curve_kind: true,
                            source_start: Some(src_start),
                            source_end: None,
                            source_rate: Some(to_rate(fps)),
                            speed: Some(speed),
                            speed_curve: None,
                            remainder: None,
                            reversed: false,
                            duration_in_frames: Some(duration_in_frames as f64),
                        },
                        from,
                        span_from: from,
                        span_source_start: src_start,
                        duration_in_frames: duration_in_frames as f64,
                        source_fps: Some(fps),
                        source_duration: None,
                    };
                    let embedded_audio = EmbeddedAudio {
                        muted: false,
                        has_src: true,
                        volume: 0.0,
                        fade_in: (0.0, 0.0, 0.52),
                        fade_out: (0.0, 0.0, 0.52),
                        speed,
                        is_reversed: false,
                        pitch_semitones: 0.0,
                        pitch_cents: 0.0,
                        source_start_exact: src_start,
                        source_fps: Some(fps),
                        eq: None,
                        ducking: None,
                        channel_map: None,
                    };
                    Content::Video {
                        media_id,
                        clip,
                        speaks: true,
                        embedded_audio: Box::new(embedded_audio),
                        input_color: None,
                        look: None,
                        stabilization: None,
                        motion_blur: None,
                        shadow_pieces: Vec::new(),
                        shadow_ranges: Vec::new(),
                        fit: None,
                    }
                }
            }
        };

        for (m_idx, ae_mask) in ae_layer.masks.iter().enumerate() {
            if ae_mask.mode.eq_ignore_ascii_case("none") {
                continue;
            }
            let mask_id = format!("{layer_id}-mask-{}", m_idx + 1);
            let vertices = ae_mask
                .path
                .as_ref()
                .map(|p| ae_path_to_normalized_vertices(p, src_w, src_h))
                .unwrap_or_default();
            let shape = if vertices.len() >= 3 {
                MaskShapeKind::Path(vertices)
            } else {
                if ae_mask.path.is_some() {
                    report.warnings.push(InterchangeWarning::warning(
                        "mask_path_fallback",
                        Some(track_id.clone()),
                        Some(mask_id.clone()),
                        format!(
                            "AE mask `{mask_id}` has fewer than 3 valid vertices; falling back to rectangle mask"
                        ),
                    ));
                }
                MaskShapeKind::Rectangle
            };
            let opacity = ae_mask
                .opacity
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
                .filter(|v| v.is_finite())
                .map(|v| (v / 100.0).clamp(0.0, 1.0))
                .unwrap_or(1.0);
            let feather = ae_mask
                .feather
                .as_ref()
                .and_then(|p| value_as_first_f64(p.value.as_ref()))
                .filter(|v| v.is_finite())
                .map(|v| v.max(0.0))
                .unwrap_or(0.0);
            let expansion = ae_mask
                .expansion
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);

            let mut mask_kf = ItemKeyframes::default();
            if let Some(op) = &ae_mask.opacity
                && let Some(lane) = convert_property_keyframes(
                    PropertyId::MaskOpacity,
                    op,
                    from,
                    fps,
                    Some(0.01),
                    None,
                )
            {
                report.keyframes_imported += lane.keyframes.len();
                mask_kf.lanes.push(lane);
            }
            if let Some(ft) = &ae_mask.feather
                && let Some(lane) =
                    convert_property_keyframes(PropertyId::MaskFeather, ft, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                mask_kf.lanes.push(lane);
            }
            if let Some(ex) = &ae_mask.expansion
                && let Some(lane) =
                    convert_property_keyframes(PropertyId::MaskExpansion, ex, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                mask_kf.lanes.push(lane);
            }
            if !is_item_kf_empty(&mask_kf) {
                keyframes.insert(mask_id.clone(), mask_kf);
            }

            masks.push(MaskLayer {
                id: mask_id,
                track_id: track_id.clone(),
                from,
                duration_in_frames,
                shape,
                transform: Some(transform_2d),
                clip: false,
                boolean_mode: parse_mask_mode(&ae_mask.mode),
                expansion,
                invert: ae_mask.inverted,
                opacity,
                feather,
                corner_radius: 0.0,
                aspect_locked: false,
                parent: Some(Binding {
                    parent: Some(layer_id.clone()),
                    parent_reference: None,
                    child_local: zero_ref(src_w, src_h),
                    child_world: zero_ref(src_w, src_h),
                }),
                motion_layers: Vec::new(),
                motion_modifiers: Vec::new(),
                live: None,
                live_path_vertices: None,
                enabled: true,
            });
            report.masks_imported += 1;
        }

        let mut meta = BTreeMap::new();
        if !ae_layer.name.is_empty() {
            meta.insert("name".into(), MetadataValue::String(ae_layer.name.clone()));
        }

        layers.push(Layer {
            id: layer_id.clone(),
            track_id,
            from,
            duration_in_frames,
            content,
            source_size: Some((src_w, src_h)),
            transform: Some(transform_2d),
            transform_3d,
            material_3d: None,
            collapse_transformations: ae_layer.collapse_transformations,
            crop: None,
            blend_mode: parse_blend_mode(&ae_layer.blending_mode),
            effects: Vec::new(),
            layer_styles: Vec::new(),
            is_guide: ae_layer.guide_layer,
            enabled: true,
            auto_orient: parse_auto_orient(&ae_layer.auto_orient),
            time_remap: None,
            parent: binding,
            motion_layers: Vec::new(),
            motion_modifiers: Vec::new(),
            pin: None,
            live: None,
            live_effects: None,
            fade_in_seconds: 0.0,
            fade_out_seconds: 0.0,
            metadata: if meta.is_empty() {
                None
            } else {
                Some(MetadataValue::Object(meta))
            },
            track_matte,
            control_overrides: BTreeMap::new(),
            linked_group_id: None,
            origin_id: None,
        });
        report.layers_imported += 1;

        if !is_item_kf_empty(&item_kf) {
            keyframes.insert(layer_id, item_kf);
        }
    }

    if tracks.is_empty() {
        tracks.push(Track {
            id: format!("ae-track-{}-1", comp.id),
            order: 0.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        });
    }

    let mut last_end = comp_dur_frames;
    for l in &layers {
        last_end = last_end.max(l.from.saturating_add(l.duration_in_frames));
    }
    for a in &audio {
        last_end = last_end.max(a.from.saturating_add(a.duration_in_frames));
    }
    for c in &cameras {
        last_end = last_end.max(c.from.saturating_add(c.duration_in_frames));
    }
    for lt in &lights {
        last_end = last_end.max(lt.from.saturating_add(lt.duration_in_frames));
    }

    let markers: Vec<TimelineMarker> = comp
        .markers
        .iter()
        .enumerate()
        .map(|(i, m)| TimelineMarker {
            id: format!("ae-marker-{}", i + 1),
            frame: sec_to_frame(m.time, fps).max(0),
            duration: sec_to_frame(m.duration, fps).max(0),
            label: m.comment.clone(),
            color: "#3b82f6".into(),
            comment: m.comment.clone(),
        })
        .collect();

    let timeline = Timeline {
        tracks,
        layers,
        masks,
        controllers: Vec::new(),
        keyframes,
        transitions: Vec::new(),
        windows: Vec::new(),
        adjustments,
        audio,
        last_end,
        audio_buses: Vec::new(),
        cameras,
        lights,
        extrusions: BTreeMap::new(),
        scene_3d: Default::default(),
        markers: Vec::new(),
    };

    (timeline, markers)
}

fn register_media_path(
    raw_path: &str,
    media: &mut HashMap<String, String>,
    media_by_path: &mut BTreeMap<String, String>,
    next_media_seq: &mut usize,
) -> String {
    let normalized = file_url_to_path(raw_path);
    if normalized.is_empty() {
        let id = format!("ae-media-{}", *next_media_seq);
        *next_media_seq += 1;
        return id;
    }
    if let Some(existing) = media_by_path.get(&normalized) {
        return existing.clone();
    }
    let id = format!("ae-media-{}", *next_media_seq);
    *next_media_seq += 1;
    media.insert(id.clone(), normalized.clone());
    media_by_path.insert(normalized, id.clone());
    id
}

fn is_still_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".png", ".jpg", ".jpeg", ".webp", ".tif", ".tiff", ".psd", ".exr",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn is_audio_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".wav", ".mp3", ".aac", ".m4a", ".flac", ".ogg", ".opus", ".aif", ".aiff", ".wma", ".mka",
        ".caf",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn stretch_to_speed(stretch: f64) -> f64 {
    if !stretch.is_finite() || stretch.abs() < 1e-3 {
        return 1.0;
    }
    (100.0 / stretch.abs()).clamp(0.1, 16.0)
}

fn parse_blend_mode(raw: &str) -> u32 {
    let lower = raw.trim().to_ascii_lowercase();
    BLEND_MODES
        .iter()
        .position(|m| *m == lower)
        .map(|i| i as u32)
        .unwrap_or(0)
}

fn parse_mask_mode(raw: &str) -> MaskBooleanMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "subtract" => MaskBooleanMode::Subtract,
        "intersect" => MaskBooleanMode::Intersect,
        "difference" => MaskBooleanMode::Difference,
        _ => MaskBooleanMode::Add,
    }
}

fn parse_track_matte(raw: &str) -> Option<TrackMatteMode> {
    TrackMatteMode::from_str_id(raw.trim())
}

fn parse_auto_orient(raw: &str) -> AutoOrientMode {
    match raw.trim() {
        "alongPath" => AutoOrientMode::AlongPath,
        "towardsCamera" => AutoOrientMode::TowardsCamera,
        "towardsPointOfInterest" => AutoOrientMode::TowardsPointOfInterest,
        _ => AutoOrientMode::Off,
    }
}

fn zero_ref(w: f64, h: f64) -> Reference {
    Reference {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
        rotation: 0.0,
        anchor_x: w * 0.5,
        anchor_y: h * 0.5,
        flip_horizontal: false,
        flip_vertical: false,
    }
}
