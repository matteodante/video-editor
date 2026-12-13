//! Atomic undoable Session command (`applyCameraSolve`) that creates or updates a solved
//! `PR-28` `Camera3D` with per-frame position & orientation keyframes and optionally spawns a
//! ground-plane 3D Null, 3D Text, or Shadow Catcher layer in a single undo/redo step.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::keyframes::{Easing, ItemKeyframes, KeyframeLane, UnifiedKeyframe};
use crate::project::{
    AutoOrientMode, Camera3D, CameraNodeMode, Content, Layer, MaskShapeKind, MetadataValue,
    Project, Transform3D,
};
use crate::shape::ShapeStyle;
use crate::text::{Font, HAlign, Span, TextStyle, VAlign};
use crate::transforms::TransformProperties;
use editor_types::property::{PropertyId, PropertyValue};
use editor_types::text::{StrokeCap, StrokeJoin};

fn default_3d_text() -> String {
    "3D Text".to_owned()
}
fn default_font_size() -> f64 {
    72.0
}
fn default_font_family() -> String {
    "Inter".to_owned()
}
fn default_catcher_size() -> f64 {
    600.0
}
fn default_catcher_opacity() -> f64 {
    0.45
}
fn default_scale_100() -> [f64; 3] {
    [100.0, 100.0, 100.0]
}

/// One solved per-frame 3D camera keyframe ready to bake into a `PR-28` `Camera3D`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolvedCameraKeyframe {
    pub frame: i64,
    pub position: [f64; 3],
    pub orientation: [f64; 3],
    #[serde(default)]
    pub zoom_px: Option<f64>,
}

/// Optional 3D target layer spawned on the solved ground plane alongside the camera.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GroundPlaneSpawnKind {
    Null,
    Text {
        #[serde(default = "default_3d_text")]
        text: String,
        #[serde(default = "default_font_size", rename = "fontSize")]
        font_size: f64,
        #[serde(default = "default_font_family", rename = "fontFamily")]
        font_family: String,
    },
    ShadowCatcher {
        #[serde(default = "default_catcher_size")]
        width: f64,
        #[serde(default = "default_catcher_size")]
        height: f64,
        #[serde(default = "default_catcher_opacity")]
        opacity: f64,
    },
}

/// Specification of a ground-plane 3D Null, 3D Text, or Shadow Catcher layer to spawn atomically.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroundPlaneSpawnSpec {
    pub id: String,
    #[serde(default)]
    pub track_id: Option<String>,
    pub kind: GroundPlaneSpawnKind,
    pub position: [f64; 3],
    pub orientation: [f64; 3],
    #[serde(default = "default_scale_100")]
    pub scale: [f64; 3],
}

/// Complete undo snapshot for [`Command::ApplyCameraSolve`].
#[derive(Clone, Debug)]
pub(crate) struct CameraSolveUndoSnapshot {
    pub composition_id: Option<String>,
    pub camera_id: String,
    pub old_camera: Option<Camera3D>,
    pub old_camera_keyframes: Option<ItemKeyframes>,
    pub added_layer_id: Option<String>,
    pub old_last_end: i64,
}

fn check_vec3_finite(v: [f64; 3], field: &str) -> Result<(), SessionError> {
    if v.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(SessionError::Invalid {
            reason: format!("`{field}` must contain only finite numbers"),
        })
    }
}

fn replace_lane(
    entry: &mut ItemKeyframes,
    property: PropertyId,
    mut keyframes: Vec<UnifiedKeyframe>,
) {
    keyframes.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    if let Some(lane) = entry.lanes.iter_mut().find(|l| l.property == property) {
        lane.keyframes = keyframes;
    } else if !keyframes.is_empty() {
        entry.lanes.push(KeyframeLane {
            property,
            keyframes,
        });
    }
}

fn build_spawned_layer(
    spec: &GroundPlaneSpawnSpec,
    track_id: String,
    from: i64,
    duration_in_frames: i64,
) -> Layer {
    let t3 = Transform3D {
        is_3d: true,
        position: spec.position,
        scale: spec.scale,
        anchor: [0.0, 0.0, 0.0],
        rotation: [0.0, 0.0, 0.0],
        orientation: spec.orientation,
    };

    let (content, transform, blend_mode, metadata) = match &spec.kind {
        GroundPlaneSpawnKind::Null => (Content::Null, None, 0u32, None),
        GroundPlaneSpawnKind::Text {
            text,
            font_size,
            font_family,
        } => {
            let safe_size = font_size.clamp(4.0, 1024.0);
            let font = Font {
                family: font_family.clone(),
                size: safe_size,
                weight: 600,
                italic: false,
            };
            let style = TextStyle {
                text: text.clone(),
                font_size: safe_size,
                font_family: font_family.clone(),
                font_weight: 600,
                color: [255, 255, 255],
                letter_spacing: 0.0,
                line_height: 1.2,
                align: HAlign::Center,
                vertical: VAlign::Middle,
                padding: 16.0,
                background: None,
                background_radius: 0.0,
                underline: false,
                stroke: None,
                shadow: None,
                spans: vec![Span {
                    text: text.clone(),
                    font,
                    letter_spacing: 0.0,
                    color: [255, 255, 255],
                    underline: false,
                    own_size: false,
                }],
                inline: false,
                preset: false,
                preset_id: None,
                motion: None,
                animators: Vec::new(),
                path: None,
                text_role: None,
                caption_source: None,
            };
            (Content::Text(style), None, 0u32, None)
        }
        GroundPlaneSpawnKind::ShadowCatcher {
            width,
            height,
            opacity,
        } => {
            let shape = ShapeStyle {
                shape: MaskShapeKind::Rectangle,
                corner_radius: 0.0,
                aspect_locked: false,
                path_closed: true,
                fill_enabled: true,
                fill_color: Some([0, 0, 0]),
                fill_gradient: None,
                stroke_enabled: false,
                stroke_color: None,
                stroke_width: 0.0,
                stroke_cap: StrokeCap::Butt,
                stroke_join: StrokeJoin::Miter,
                stroke_miter_limit: 4.0,
                trim_start: 0.0,
                trim_end: 1.0,
                trim_offset: 0.0,
                taper_start_width: 0.0,
                taper_end_width: 0.0,
                taper_start_length: 0.0,
                taper_end_length: 0.0,
                live_path_vertices: None,
            };
            let tr = TransformProperties {
                width: Some(width.max(1.0)),
                height: Some(height.max(1.0)),
                opacity: Some(opacity.clamp(0.0, 1.0)),
                ..TransformProperties::default()
            };
            let mut meta = BTreeMap::new();
            meta.insert("shadowCatcher".to_owned(), MetadataValue::Bool(true));
            (
                Content::Shape(Box::new(shape)),
                Some(tr),
                1u32, // Multiply blend mode for ground shadow catching
                Some(MetadataValue::Object(meta)),
            )
        }
    };

    Layer {
        id: spec.id.clone(),
        track_id,
        from,
        duration_in_frames,
        content,
        source_size: None,
        transform,
        transform_3d: t3,
        collapse_transformations: false,
        crop: None,
        blend_mode,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: false,
        auto_orient: AutoOrientMode::Off,
        time_remap: None,
        parent: None,
        motion_layers: Vec::new(),
        motion_modifiers: Vec::new(),
        pin: None,
        live: None,
        live_effects: None,
        fade_in_seconds: 0.0,
        fade_out_seconds: 0.0,
        metadata,
        track_matte: None,
        control_overrides: BTreeMap::new(),
        linked_group_id: None,
        origin_id: None,
    }
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let Command::ApplyCameraSolve {
        composition_id,
        camera_id,
        camera_name,
        track_id,
        from,
        duration_in_frames,
        focal_length_mm,
        film_size_mm,
        zoom_px,
        keyframes,
        spawn_target,
        timeline_frames,
    } = cmd
    else {
        return Err(SessionError::Invalid {
            reason: "unexpected command routed to camera_track executor".into(),
        });
    };

    if camera_id.is_empty() {
        return Err(SessionError::Invalid {
            reason: "`cameraId` must be non-empty".into(),
        });
    }
    if *duration_in_frames < 1 {
        return Err(SessionError::Invalid {
            reason: "`durationInFrames` must be >= 1".into(),
        });
    }
    if !focal_length_mm.is_finite() || *focal_length_mm <= 0.0 {
        return Err(SessionError::Invalid {
            reason: "`focalLengthMm` must be finite and > 0".into(),
        });
    }
    let resolved_film_size = film_size_mm.unwrap_or(36.0);
    if !resolved_film_size.is_finite() || resolved_film_size <= 0.0 {
        return Err(SessionError::Invalid {
            reason: "`filmSizeMm` must be finite and > 0".into(),
        });
    }
    if let Some(z) = zoom_px
        && (!z.is_finite() || *z <= 0.0)
    {
        return Err(SessionError::Invalid {
            reason: "`zoomPx` must be finite and > 0".into(),
        });
    }
    if keyframes.is_empty() {
        return Err(SessionError::Invalid {
            reason: "`keyframes` must contain at least one solved camera pose".into(),
        });
    }
    for kf in keyframes {
        check_vec3_finite(kf.position, "keyframes[].position")?;
        check_vec3_finite(kf.orientation, "keyframes[].orientation")?;
        if let Some(z) = kf.zoom_px
            && (!z.is_finite() || z <= 0.0)
        {
            return Err(SessionError::Invalid {
                reason: "`keyframes[].zoomPx` must be finite and > 0".into(),
            });
        }
    }

    if let Some(spec) = spawn_target {
        if spec.id.is_empty() {
            return Err(SessionError::Invalid {
                reason: "`spawnTarget.id` must be non-empty".into(),
            });
        }
        check_vec3_finite(spec.position, "spawnTarget.position")?;
        check_vec3_finite(spec.orientation, "spawnTarget.orientation")?;
        check_vec3_finite(spec.scale, "spawnTarget.scale")?;
    }

    let canvas_width = match composition_id.as_deref() {
        None => f64::from(project.width),
        Some(cid) => project
            .compositions
            .get(cid)
            .map(|c| c.width)
            .ok_or_else(|| SessionError::NotFound {
                what: format!("composition `{cid}`"),
            })?,
    };

    let tl = timeline_mut(project, composition_id.as_deref())?;

    // Validate camera and spawn target IDs before mutating timeline.
    let existing_is_camera = tl.cameras.iter().any(|c| c.id == *camera_id);
    if !existing_is_camera && super::timeline::has_item_id(tl, camera_id) {
        return Err(SessionError::Invalid {
            reason: format!("item `{camera_id}` already exists as a non-camera item"),
        });
    }
    if let Some(tid) = track_id
        && !tl.tracks.iter().any(|t| t.id == *tid)
    {
        return Err(SessionError::NotFound {
            what: format!("track `{tid}`"),
        });
    }
    let resolved_spawn_track = if let Some(spec) = spawn_target {
        if spec.id == *camera_id || super::timeline::has_item_id(tl, &spec.id) {
            return Err(SessionError::Invalid {
                reason: format!("spawn target item `{}` already exists", spec.id),
            });
        }
        let target_tid = spec
            .track_id
            .as_deref()
            .or(track_id.as_deref())
            .or_else(|| tl.tracks.first().map(|t| t.id.as_str()))
            .ok_or_else(|| SessionError::NotFound {
                what: "track for spawned ground-plane layer".into(),
            })?;
        if !tl.tracks.iter().any(|t| t.id == target_tid) {
            return Err(SessionError::NotFound {
                what: format!("track `{target_tid}`"),
            });
        }
        Some(target_tid.to_owned())
    } else {
        None
    };

    let old_last_end = tl.last_end;
    let old_camera = tl.cameras.iter().find(|c| c.id == *camera_id).cloned();
    let old_camera_keyframes = tl.keyframes.get(camera_id).cloned();

    let first_kf = &keyframes[0];
    let cam_track = track_id
        .clone()
        .or_else(|| old_camera.as_ref().map(|c| c.track_id.clone()))
        .or_else(|| tl.tracks.first().map(|t| t.id.clone()))
        .unwrap_or_default();

    let mut cam = old_camera.clone().unwrap_or_else(|| {
        Camera3D::with_defaults(
            camera_id.clone(),
            cam_track.clone(),
            *from,
            *duration_in_frames,
            canvas_width,
        )
    });
    if let Some(name) = camera_name {
        cam.name = name.clone();
    } else if old_camera.is_none() {
        cam.name = "3D Tracker Camera".to_owned();
    }
    cam.track_id = cam_track;
    cam.from = *from;
    cam.duration_in_frames = *duration_in_frames;
    cam.mode = CameraNodeMode::OneNode;
    cam.position = first_kf.position;
    cam.orientation = first_kf.orientation;
    cam.rotation = [0.0, 0.0, 0.0];
    cam.focal_length_mm = *focal_length_mm;
    cam.film_size_mm = resolved_film_size;
    cam.zoom_px = *zoom_px;
    cam.enabled = true;

    if let Some(existing) = tl.cameras.iter_mut().find(|c| c.id == *camera_id) {
        *existing = cam;
    } else {
        tl.cameras.push(cam);
    }

    // Bake per-frame X, Y, Z, Orientation (Vec3), and optional CameraZoom keyframes.
    let mut x_kfs = Vec::with_capacity(keyframes.len());
    let mut y_kfs = Vec::with_capacity(keyframes.len());
    let mut z_kfs = Vec::with_capacity(keyframes.len());
    let mut orient_kfs = Vec::with_capacity(keyframes.len());
    let mut zoom_kfs = Vec::new();

    for kf in keyframes {
        let local_frame = if *timeline_frames {
            (kf.frame - *from) as f64
        } else {
            kf.frame as f64
        };
        x_kfs.push(UnifiedKeyframe::scalar(
            local_frame,
            kf.position[0],
            Easing::Linear,
            None,
        ));
        y_kfs.push(UnifiedKeyframe::scalar(
            local_frame,
            kf.position[1],
            Easing::Linear,
            None,
        ));
        z_kfs.push(UnifiedKeyframe::scalar(
            local_frame,
            kf.position[2],
            Easing::Linear,
            None,
        ));
        orient_kfs.push(UnifiedKeyframe {
            id: None,
            frame: local_frame,
            value: PropertyValue::Vec3(kf.orientation),
            easing: Easing::Linear,
            config: None,
            ease_in: None,
            ease_out: None,
            spatial: None,
            source: None,
        });
        if let Some(z) = kf.zoom_px {
            zoom_kfs.push(UnifiedKeyframe::scalar(
                local_frame,
                z,
                Easing::Linear,
                None,
            ));
        }
    }

    let entry = tl.keyframes.entry(camera_id.clone()).or_default();
    replace_lane(entry, PropertyId::X, x_kfs);
    replace_lane(entry, PropertyId::Y, y_kfs);
    replace_lane(entry, PropertyId::Z, z_kfs);
    replace_lane(entry, PropertyId::Orientation, orient_kfs);
    if !zoom_kfs.is_empty() {
        replace_lane(entry, PropertyId::CameraZoom, zoom_kfs);
    }

    let mut added_layer_id = None;
    if let (Some(spec), Some(spawn_tid)) = (spawn_target, resolved_spawn_track) {
        let layer = build_spawned_layer(spec, spawn_tid, *from, *duration_in_frames);
        added_layer_id = Some(layer.id.clone());
        tl.layers.push(layer);
    }

    let end_frame = *from + *duration_in_frames;
    super::timeline::recompute_timeline_derived(tl);

    delta.changes.push(ChangeKind::Items);
    delta.changes.push(ChangeKind::Transforms);
    delta.changes.push(ChangeKind::Keyframes);
    delta.affected_item_ids.push(camera_id.clone());
    if let Some(lid) = &added_layer_id {
        delta.affected_item_ids.push(lid.clone());
    }
    delta.affected_frame_ranges.push((*from, end_frame));

    Ok(InverseOp::RestoreCameraSolve(Box::new(
        CameraSolveUndoSnapshot {
            composition_id: composition_id.clone(),
            camera_id: camera_id.clone(),
            old_camera,
            old_camera_keyframes,
            added_layer_id,
            old_last_end,
        },
    )))
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreCameraSolve(snap) = inv else {
        return Err(SessionError::Invalid {
            reason: "unexpected inverse routed to camera_track".into(),
        });
    };
    let tl = timeline_mut(project, snap.composition_id.as_deref())?;

    if let Some(old_cam) = &snap.old_camera {
        if let Some(existing) = tl.cameras.iter_mut().find(|c| c.id == snap.camera_id) {
            *existing = old_cam.clone();
        } else {
            tl.cameras.push(old_cam.clone());
        }
    } else {
        tl.cameras.retain(|c| c.id != snap.camera_id);
    }

    match &snap.old_camera_keyframes {
        Some(kf) => {
            tl.keyframes.insert(snap.camera_id.clone(), kf.clone());
        }
        None => {
            tl.keyframes.remove(&snap.camera_id);
        }
    }

    let mut affected = vec![snap.camera_id.clone()];
    if let Some(lid) = &snap.added_layer_id {
        tl.layers.retain(|l| l.id != *lid);
        affected.push(lid.clone());
    }
    tl.last_end = snap.old_last_end;

    Ok(SessionDelta {
        revision: 0,
        command: delta_command.to_owned(),
        composition_id: snap.composition_id.clone(),
        changes: vec![
            ChangeKind::Items,
            ChangeKind::Transforms,
            ChangeKind::Keyframes,
        ],
        affected_item_ids: affected,
        affected_frame_ranges: Vec::new(),
        transition_breakages: Vec::new(),
        split_origins: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{COMMAND_CATALOG, normalize_command_json};
    use crate::compose::Scene;
    use crate::project::{Project, SCHEMA_VERSION};
    use crate::scene3d::evaluate_camera_3d;
    use crate::session::Session;

    fn base_session() -> Session {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1920, "height": 1080, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        );
        let project = Project::parse(&json).expect("parse");
        Session::new(project, 0)
    }

    #[test]
    fn apply_camera_solve_creates_camera_keyframes_and_spawns_ground_target_atomically() {
        assert!(
            COMMAND_CATALOG.iter().any(|c| c.name == "applyCameraSolve"),
            "missing applyCameraSolve in COMMAND_CATALOG"
        );

        let mut session = base_session();
        let raw_json = r#"{
            "op": "applyCameraSolve",
            "cameraId": "cam-solved",
            "cameraName": "Orbit Cam",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 3,
            "focalLengthMm": 35.0,
            "filmSizeMm": 36.0,
            "zoomPx": 1866.67,
            "keyframes": [
                {"frame": 0, "position": [0.0, -300.0, -1000.0], "orientation": [16.0, 0.0, 0.0]},
                {"frame": 1, "position": [50.0, -300.0, -998.0], "orientation": [16.0, -3.0, 0.0]},
                {"frame": 2, "position": [100.0, -300.0, -994.0], "orientation": [16.0, -6.0, 0.0]}
            ],
            "spawnTarget": {
                "id": "ground-null",
                "trackId": "t0",
                "kind": {"kind": "null"},
                "position": [0.0, 0.0, 0.0],
                "orientation": [0.0, 0.0, 0.0],
                "scale": [100.0, 100.0, 100.0]
            },
            "timelineFrames": true
        }"#;

        let normalized = normalize_command_json(serde_json::from_str(raw_json).expect("json"));
        let cmd: Command =
            serde_json::from_value(normalized).expect("deserialize applyCameraSolve");
        let delta = session.apply(cmd, None).expect("applyCameraSolve");
        assert_eq!(delta.command, "applyCameraSolve");
        assert_eq!(session.project().timeline.cameras().len(), 1);
        assert_eq!(session.project().timeline.layers().len(), 1);

        let cam = &session.project().timeline.cameras()[0];
        assert_eq!(cam.id, "cam-solved");
        assert_eq!(cam.mode, CameraNodeMode::OneNode);
        assert!((cam.focal_length_mm - 35.0).abs() < 1e-6);

        // Verify evaluated camera moves along solved keyframes at frame 2.
        let scene = Scene::root(session.project());
        let state_f2 = evaluate_camera_3d(&scene, cam, 2);
        assert!((f64::from(state_f2.eye_world[0]) - 100.0).abs() < 1e-3);
        assert!((f64::from(state_f2.eye_world[2]) + 994.0).abs() < 1e-3);

        // Verify spawned 3D Null sits on the ground plane.
        let null_layer = session
            .project()
            .timeline
            .layer("ground-null")
            .expect("null");
        assert!(null_layer.transform_3d.is_3d);
        assert!(matches!(null_layer.content, Content::Null));

        // Project JSON round-trip preserves solved camera & keyframes.
        let saved = session.to_json().expect("serialize");
        let reparsed = Project::parse(&saved).expect("reparse");
        assert_eq!(reparsed.timeline.cameras().len(), 1);
        assert!(reparsed.timeline.keyframes("cam-solved").is_some());

        // Single undo removes BOTH the solved camera (with keyframes) AND the ground-plane Null.
        session.undo(None).expect("undo");
        assert!(session.project().timeline.cameras().is_empty());
        assert!(session.project().timeline.layers().is_empty());
        assert!(session.project().timeline.keyframes("cam-solved").is_none());

        // Single redo restores both cleanly.
        session.redo(None).expect("redo");
        assert_eq!(session.project().timeline.cameras().len(), 1);
        assert_eq!(session.project().timeline.layers().len(), 1);
    }

    #[test]
    fn apply_camera_solve_spawns_3d_text_and_shadow_catcher_variants() {
        let mut session = base_session();
        session
            .apply(
                Command::ApplyCameraSolve {
                    composition_id: None,
                    camera_id: "cam-1".into(),
                    camera_name: None,
                    track_id: Some("t0".into()),
                    from: 0,
                    duration_in_frames: 10,
                    focal_length_mm: 50.0,
                    film_size_mm: Some(36.0),
                    zoom_px: None,
                    keyframes: vec![SolvedCameraKeyframe {
                        frame: 0,
                        position: [0.0, -200.0, -1000.0],
                        orientation: [10.0, 0.0, 0.0],
                        zoom_px: None,
                    }],
                    spawn_target: Some(Box::new(GroundPlaneSpawnSpec {
                        id: "ground-text".into(),
                        track_id: Some("t0".into()),
                        kind: GroundPlaneSpawnKind::Text {
                            text: "TRACKED".into(),
                            font_size: 96.0,
                            font_family: "Inter".into(),
                        },
                        position: [0.0, 0.0, 0.0],
                        orientation: [0.0, 0.0, 0.0],
                        scale: [100.0, 100.0, 100.0],
                    })),
                    timeline_frames: true,
                },
                None,
            )
            .expect("spawn 3d text");
        let text_layer = session
            .project()
            .timeline
            .layer("ground-text")
            .expect("text");
        assert!(text_layer.transform_3d.is_3d);
        assert!(matches!(text_layer.content, Content::Text(_)));

        // Update existing camera and spawn a Shadow Catcher plane in one atomic step.
        session
            .apply(
                Command::ApplyCameraSolve {
                    composition_id: None,
                    camera_id: "cam-1".into(),
                    camera_name: Some("Updated Cam".into()),
                    track_id: Some("t0".into()),
                    from: 0,
                    duration_in_frames: 10,
                    focal_length_mm: 35.0,
                    film_size_mm: Some(36.0),
                    zoom_px: None,
                    keyframes: vec![SolvedCameraKeyframe {
                        frame: 0,
                        position: [10.0, -220.0, -900.0],
                        orientation: [12.0, 0.0, 0.0],
                        zoom_px: None,
                    }],
                    spawn_target: Some(Box::new(GroundPlaneSpawnSpec {
                        id: "ground-shadow".into(),
                        track_id: Some("t0".into()),
                        kind: GroundPlaneSpawnKind::ShadowCatcher {
                            width: 800.0,
                            height: 800.0,
                            opacity: 0.5,
                        },
                        position: [0.0, 0.0, 0.0],
                        orientation: [90.0, 0.0, 0.0],
                        scale: [100.0, 100.0, 100.0],
                    })),
                    timeline_frames: true,
                },
                None,
            )
            .expect("spawn shadow catcher");
        assert_eq!(session.project().timeline.cameras().len(), 1);
        assert!((session.project().timeline.cameras()[0].focal_length_mm - 35.0).abs() < 1e-6);
        let catcher = session
            .project()
            .timeline
            .layer("ground-shadow")
            .expect("catcher");
        assert!(catcher.transform_3d.is_3d);
        assert_eq!(catcher.transform_3d.orientation, [90.0, 0.0, 0.0]);
        assert!(matches!(catcher.content, Content::Shape(_)));

        // Undoing the second apply restores the original 50mm camera and removes only ground-shadow.
        session.undo(None).expect("undo second");
        assert!((session.project().timeline.cameras()[0].focal_length_mm - 50.0).abs() < 1e-6);
        assert!(session.project().timeline.layer("ground-shadow").is_none());
        assert!(session.project().timeline.layer("ground-text").is_some());
    }
}
