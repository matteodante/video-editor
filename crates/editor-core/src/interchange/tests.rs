use std::time::Instant;

use super::*;
use crate::audio::mixer::Routing;
use crate::effects::{Effect, Param};
use crate::project::types::{AudioItem, Content, EmbeddedAudio, Layer, Project, Timeline, Track};
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;
use crate::transitions::{Timing, Transition, resolve_windows};
use std::collections::{BTreeMap, HashMap};

fn sample_multitrack_project() -> (Project, InterchangeOptions) {
    let mut media = HashMap::new();
    media.insert("m_vid_a".to_owned(), "/Volumes/SSD/clip0.mp4".to_owned());
    media.insert("m_vid_b".to_owned(), "/Volumes/SSD/clip1.mp4".to_owned());
    media.insert(
        "m_vid_ovl".to_owned(),
        "/Volumes/SSD/overlay.mov".to_owned(),
    );
    media.insert(
        "m_aud_vo".to_owned(),
        "/Volumes/SSD/dialogue.wav".to_owned(),
    );
    media.insert("m_aud_mx".to_owned(), "/Volumes/SSD/music.wav".to_owned());

    let tracks = vec![
        Track {
            id: "track-v1".to_owned(),
            order: 0.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "track-v2".to_owned(),
            order: 1.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "track-a1".to_owned(),
            order: 10.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "track-a2".to_owned(),
            order: 11.0,
            visible: true,
            solo: false,
            muted: false,
            volume: -2.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
    ];

    let make_video = |id: &str,
                      track: &str,
                      media_id: &str,
                      from: i64,
                      dur: i64,
                      src_start: f64,
                      speed: f64,
                      effects: Vec<Effect>|
     -> Layer {
        Layer {
            id: id.to_owned(),
            track_id: track.to_owned(),
            from,
            duration_in_frames: dur,
            content: Content::Video {
                media_id: media_id.to_owned(),
                clip: VideoClip {
                    timing: ClipTiming {
                        curve_kind: true,
                        source_start: Some(src_start),
                        source_end: None,
                        source_rate: Some(to_rate(30.0)),
                        speed: Some(speed),
                        speed_curve: None,
                        remainder: None,
                        reversed: false,
                        duration_in_frames: Some(dur as f64),
                    },
                    from,
                    span_from: from,
                    span_source_start: src_start,
                    duration_in_frames: dur as f64,
                    source_fps: Some(30.0),
                    source_duration: Some(600.0),
                },
                speaks: false,
                embedded_audio: Box::new(EmbeddedAudio {
                    muted: true,
                    has_src: false,
                    volume: 0.0,
                    fade_in: (0.0, 0.0, 0.52),
                    fade_out: (0.0, 0.0, 0.52),
                    speed,
                    is_reversed: false,
                    pitch_semitones: 0.0,
                    pitch_cents: 0.0,
                    source_start_exact: src_start,
                    source_fps: Some(30.0),
                    eq: None,
                    ducking: None,
                    channel_map: None,
                }),
                input_color: None,
                look: None,
                stabilization: None,
                motion_blur: None,
                shadow_pieces: Vec::new(),
                shadow_ranges: Vec::new(),
                fit: None,
            },
            source_size: Some((1920.0, 1080.0)),
            transform: None,
            transform_3d: Default::default(),
            material_3d: None,
            crop: None,
            blend_mode: 0,
            effects,
            layer_styles: Vec::new(),
            is_guide: false,
            enabled: true,
            collapse_transformations: false,
            auto_orient: Default::default(),
            time_remap: None,
            parent: None,
            motion_layers: Vec::new(),
            motion_modifiers: Vec::new(),
            pin: None,
            live: None,
            live_effects: None,
            fade_in_seconds: 0.0,
            fade_out_seconds: 0.0,
            metadata: None,
            track_matte: None,
            control_overrides: BTreeMap::new(),
            linked_group_id: None,
            origin_id: None,
        }
    };

    let mut glow_params = BTreeMap::new();
    glow_params.insert("amount".to_owned(), Param::Number(0.5));
    let gpu_effect = Effect {
        id: "fx-1".to_owned(),
        kind: "gpu-glow".to_owned(),
        enabled: true,
        params: glow_params,
    };

    let layers = vec![
        // Clip 1 at frame 15 (15-frame leading gap), duration 90, source_start 30, 1.0x
        make_video(
            "v1",
            "track-v1",
            "m_vid_a",
            15,
            90,
            30.0,
            1.0,
            vec![gpu_effect],
        ),
        // Clip 2 immediately adjacent at frame 105 (with 24-frame dissolve from v1), duration 60, speed 2.0x
        make_video("v2", "track-v1", "m_vid_b", 105, 60, 45.0, 2.0, Vec::new()),
        // Gap of 30 frames (165..195), then Clip 3 at frame 195, duration 75, speed 0.5x
        make_video("v3", "track-v1", "m_vid_a", 195, 75, 10.0, 0.5, Vec::new()),
        // Secondary video track overlay clip at frame 45, duration 60
        make_video(
            "v_ovl",
            "track-v2",
            "m_vid_ovl",
            45,
            60,
            12.0,
            1.0,
            Vec::new(),
        ),
    ];

    let audio = vec![
        AudioItem {
            id: "a1".to_owned(),
            track_id: "track-a1".to_owned(),
            media_id: "m_aud_vo".to_owned(),
            composition_id: None,
            from: 15,
            duration_in_frames: 120,
            source_start: 60,
            source_start_exact: 60.0,
            source_fps: Some(30.0),
            volume: -3.0,
            fade_in: (0.5, 0.0, 0.52),
            fade_out: (0.25, 0.0, 0.52),
            speed: 1.0,
            is_reversed: false,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
            enabled: true,
        },
        AudioItem {
            id: "a2".to_owned(),
            track_id: "track-a1".to_owned(),
            media_id: "m_aud_vo".to_owned(),
            composition_id: None,
            from: 165,
            duration_in_frames: 90,
            source_start: 200,
            source_start_exact: 200.0,
            source_fps: Some(30.0),
            volume: 2.5,
            fade_in: (0.0, 0.0, 0.52),
            fade_out: (0.5, 0.0, 0.52),
            speed: 1.0,
            is_reversed: false,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
            enabled: true,
        },
        AudioItem {
            id: "a_mx".to_owned(),
            track_id: "track-a2".to_owned(),
            media_id: "m_aud_mx".to_owned(),
            composition_id: None,
            from: 0,
            duration_in_frames: 270,
            source_start: 0,
            source_start_exact: 0.0,
            source_fps: Some(30.0),
            volume: -6.0,
            fade_in: (1.0, 0.0, 0.52),
            fade_out: (1.5, 0.0, 0.52),
            speed: 1.0,
            is_reversed: false,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
            enabled: true,
        },
    ];

    let transitions = vec![Transition {
        id: "tr-1".to_owned(),
        presentation: "dissolve".to_owned(),
        timing: Timing::Linear,
        left_clip_id: "v1".to_owned(),
        right_clip_id: "v2".to_owned(),
        track_id: "track-v1".to_owned(),
        duration_in_frames: 24.0,
        direction: 0,
        alignment: Some(0.5),
        properties: BTreeMap::new(),
    }];
    let windows = resolve_windows(&transitions, &|id| {
        layers
            .iter()
            .find(|l| l.id == id)
            .map(|l| (l.from as f64, l.duration_in_frames as f64))
    });

    let timeline = Timeline {
        tracks,
        layers,
        masks: Vec::new(),
        controllers: Vec::new(),
        keyframes: HashMap::new(),
        transitions,
        windows,
        adjustments: Vec::new(),
        audio,
        last_end: 270,
        audio_buses: Vec::new(),
        cameras: Vec::new(),
        lights: Vec::new(),
        extrusions: BTreeMap::new(),
        scene_3d: Default::default(),
        markers: Vec::new(),
    };
    let project = Project {
        width: 1920,
        height: 1080,
        fps: 30.0,
        master_bus_db: 0.0,
        bus_audio_eq: None,
        background: [0, 0, 0],
        working_format: WorkingFormat::Float16,
        color_management: None,
        timeline,
        compositions: HashMap::new(),
        media,
        warnings: Vec::new(),
    };

    let options = InterchangeOptions {
        name: Some("Editorial Test Cut".to_owned()),
        markers: vec![
            TimelineMarker {
                id: "mk-1".to_owned(),
                frame: 30,
                duration: 0,
                label: "Intro Beat".to_owned(),
                color: "#ef4444".to_owned(),
                comment: "Cut on snare".to_owned(),
            },
            TimelineMarker {
                id: "mk-2".to_owned(),
                frame: 195,
                duration: 0,
                label: "Slow-mo start".to_owned(),
                color: "#22c55e".to_owned(),
                comment: String::new(),
            },
        ],
        ..Default::default()
    };

    (project, options)
}

#[test]
fn otio_frame_exact_round_trip() {
    let (project, options) = sample_multitrack_project();
    let exported = otio::export_otio(&project, &options).expect("otio export");

    // Verify GPU effect produced a structured non-fatal warning
    assert!(
        exported
            .warnings
            .iter()
            .any(|w| w.code == "unsupported_effect" && w.clip_id.as_deref() == Some("v1")),
        "expected unsupported_effect warning for gpu-glow, got {:?}",
        exported.warnings
    );

    // Verify OTIO_SCHEMA tokens exist in serialized JSON
    for schema in [
        "Timeline.1",
        "Stack.1",
        "Track.1",
        "Clip.2",
        "Gap.1",
        "Transition.1",
        "Marker.2",
        "ExternalReference.1",
        "LinearTimeWarp.1",
        "RationalTime.1",
        "TimeRange.1",
    ] {
        assert!(
            exported.value.contains(schema),
            "OTIO output missing schema `{schema}`"
        );
    }

    let imported =
        otio::import_otio(&exported.value, &InterchangeOptions::default()).expect("otio import");
    let p = &imported.value.project;

    assert_eq!(imported.value.name, "Editorial Test Cut");
    assert_eq!((p.width, p.height), (1920, 1080));
    assert!((p.fps - 30.0).abs() < 1e-9);
    assert_eq!(p.timeline.layers.len(), 4);
    assert_eq!(p.timeline.audio.len(), 3);
    assert_eq!(p.timeline.transitions.len(), 1);
    assert_eq!(imported.value.markers.len(), 2);

    // Check exact video frames, source starts, and speeds
    let v1 = p.timeline.layers.iter().find(|l| l.id == "v1").expect("v1");
    assert_eq!((v1.from, v1.duration_in_frames), (15, 90));
    let v2 = p.timeline.layers.iter().find(|l| l.id == "v2").expect("v2");
    assert_eq!((v2.from, v2.duration_in_frames), (105, 60));
    let v3 = p.timeline.layers.iter().find(|l| l.id == "v3").expect("v3");
    assert_eq!((v3.from, v3.duration_in_frames), (195, 75));
    let v_ovl = p
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "v_ovl")
        .expect("v_ovl");
    assert_eq!((v_ovl.from, v_ovl.duration_in_frames), (45, 60));

    if let Content::Video { clip, .. } = &v2.content {
        assert_eq!(clip.span_source_start.round() as i64, 45);
        assert!((clip.timing.speed.unwrap_or(1.0) - 2.0).abs() < 1e-6);
    } else {
        panic!("v2 should be Video");
    }
    if let Content::Video { clip, .. } = &v3.content {
        assert_eq!(clip.span_source_start.round() as i64, 10);
        assert!((clip.timing.speed.unwrap_or(1.0) - 0.5).abs() < 1e-6);
    } else {
        panic!("v3 should be Video");
    }

    // Check transition
    let tr = &p.timeline.transitions[0];
    assert_eq!(tr.left_clip_id, "v1");
    assert_eq!(tr.right_clip_id, "v2");
    assert_eq!(tr.duration_in_frames.round() as i64, 24);

    // Check audio clips & gain/fades
    let a1 = p.timeline.audio.iter().find(|a| a.id == "a1").expect("a1");
    assert_eq!(
        (a1.from, a1.duration_in_frames, a1.source_start),
        (15, 120, 60)
    );
    assert!((a1.volume - (-3.0)).abs() < 1e-4);
    assert!((a1.fade_in.0 - 0.5).abs() < 1e-4);
    assert!((a1.fade_out.0 - 0.25).abs() < 1e-4);

    // Check markers
    assert_eq!(imported.value.markers[0].frame, 30);
    assert_eq!(imported.value.markers[0].label, "Intro Beat");
    assert_eq!(imported.value.markers[1].frame, 195);

    // Verify re-serialized schema 2.1 JSON parses cleanly through Project::parse
    let json_out = imported_project_to_json(&imported.value, InterchangeFormat::Otio)
        .expect("to schema 2.1 json");
    let reparsed = Project::parse(&json_out).expect("Project::parse round-trip");
    assert_eq!(reparsed.timeline.layers.len(), 4);
    assert_eq!(reparsed.timeline.audio.len(), 3);
}

#[test]
fn fcpxml_110_frame_exact_round_trip() {
    let (project, options) = sample_multitrack_project();
    let exported = fcpxml::export_fcpxml(&project, &options).expect("fcpxml export");

    assert!(exported.value.contains("<fcpxml version=\"1.10\">"));
    assert!(exported.value.contains("<resources>"));
    assert!(exported.value.contains("<spine>"));
    assert!(exported.value.contains("<timeMap>"));
    assert!(exported.value.contains("<transition"));
    assert!(exported.value.contains("<marker"));

    let imported = fcpxml::import_fcpxml(&exported.value, &InterchangeOptions::default())
        .expect("fcpxml import");
    let p = &imported.value.project;

    assert_eq!(imported.value.name, "Editorial Test Cut");
    assert_eq!((p.width, p.height), (1920, 1080));
    assert!((p.fps - 30.0).abs() < 1e-9);
    assert_eq!(p.timeline.layers.len(), 4);
    assert_eq!(p.timeline.audio.len(), 3);
    assert_eq!(p.timeline.transitions.len(), 1);
    assert_eq!(imported.value.markers.len(), 2);

    let v1 = p.timeline.layers.iter().find(|l| l.id == "v1").expect("v1");
    assert_eq!((v1.from, v1.duration_in_frames), (15, 90));
    let v2 = p.timeline.layers.iter().find(|l| l.id == "v2").expect("v2");
    assert_eq!((v2.from, v2.duration_in_frames), (105, 60));
    if let Content::Video { clip, .. } = &v2.content {
        assert!((clip.timing.speed.unwrap_or(1.0) - 2.0).abs() < 1e-4);
        assert_eq!(clip.span_source_start.round() as i64, 45);
    } else {
        panic!("v2 should be Video");
    }
    let v_ovl = p
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "v_ovl")
        .expect("v_ovl");
    assert_eq!((v_ovl.from, v_ovl.duration_in_frames), (45, 60));

    let a1 = p.timeline.audio.iter().find(|a| a.id == "a1").expect("a1");
    assert_eq!(
        (a1.from, a1.duration_in_frames, a1.source_start),
        (15, 120, 60)
    );
    assert!((a1.volume - (-3.0)).abs() < 1e-2);
    assert!((a1.fade_in.0 - 0.5).abs() < 0.05);
    assert!((a1.fade_out.0 - 0.25).abs() < 0.05);

    assert_eq!(imported.value.markers[0].frame, 30);
    assert_eq!(imported.value.markers[1].frame, 195);

    let json_out = imported_project_to_json(&imported.value, InterchangeFormat::Fcpxml)
        .expect("to schema 2.1 json");
    Project::parse(&json_out).expect("Project::parse fcpxml");
}

#[test]
fn edl_cmx3600_round_trip_and_drop_frame_smpte() {
    // Verify SMPTE ST 12-1 Drop-Frame bijectivity at 29.97 fps and 59.94 fps
    for fps in [29.97, 59.94] {
        for frame in [0, 1, 29, 1797, 1798, 1799, 17981, 17982, 17983, 107_892] {
            let tc = edl::frames_to_smpte(frame, fps, true);
            assert!(tc.contains(';'), "drop frame tc must contain `;`: {tc}");
            let back = edl::parse_smpte(&tc, fps, true).expect("parse DF tc");
            assert_eq!(back, frame, "DF round-trip mismatch at fps={fps} tc={tc}");
        }
    }

    let (project, options) = sample_multitrack_project();
    let exported = edl::export_edl(&project, &options).expect("edl export");

    assert!(exported.value.contains("TITLE: Editorial Test Cut"));
    assert!(exported.value.contains("FCM: NON-DROP FRAME"));
    assert!(exported.value.contains("* FROM CLIP NAME: v1"));
    assert!(exported.value.contains("M2 "));
    assert!(exported.value.contains("* LOC: "));
    // Secondary video track should produce a structured flattening warning
    assert!(
        exported
            .warnings
            .iter()
            .any(|w| w.code == "edl_video_track_flattened")
    );

    let imported = edl::import_edl(
        &exported.value,
        &InterchangeOptions {
            default_fps: Some(30.0),
            ..Default::default()
        },
    )
    .expect("edl import");
    let p = &imported.value.project;

    assert_eq!(imported.value.name, "Editorial Test Cut");
    // Primary video track has 3 clips (v1, v2, v3)
    assert_eq!(p.timeline.layers.len(), 3);
    assert_eq!(p.timeline.audio.len(), 3);
    assert_eq!(p.timeline.transitions.len(), 1);
    assert_eq!(imported.value.markers.len(), 2);

    assert_eq!(
        (
            p.timeline.layers[0].from,
            p.timeline.layers[0].duration_in_frames
        ),
        (15, 90)
    );
    assert_eq!(
        (
            p.timeline.layers[1].from,
            p.timeline.layers[1].duration_in_frames
        ),
        (105, 60)
    );
    assert_eq!(
        (
            p.timeline.layers[2].from,
            p.timeline.layers[2].duration_in_frames
        ),
        (195, 75)
    );
    if let Content::Video { clip, .. } = &p.timeline.layers[1].content {
        assert!((clip.timing.speed.unwrap_or(1.0) - 2.0).abs() < 0.01);
        assert_eq!(clip.span_source_start.round() as i64, 45);
    } else {
        panic!("expected Video");
    }
    assert_eq!(
        p.timeline.transitions[0].duration_in_frames.round() as i64,
        24
    );
    assert_eq!(imported.value.markers[0].frame, 30);
    assert_eq!(imported.value.markers[1].frame, 195);

    let json_out = imported_project_to_json(&imported.value, InterchangeFormat::Edl)
        .expect("to schema 2.1 json");
    Project::parse(&json_out).expect("Project::parse edl");
}

#[test]
fn aaf_audio_stem_binary_cfb_round_trip() {
    let (project, options) = sample_multitrack_project();
    let exported = aaf::export_aaf(&project, &options).expect("aaf export");

    // Verify OLE2 / MS-CFB magic signature
    assert!(exported.value.len() >= 1024);
    assert_eq!(
        &exported.value[0..8],
        &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]
    );
    assert!(
        exported
            .warnings
            .iter()
            .any(|w| w.code == "aaf_audio_stems_only")
    );

    let imported =
        aaf::import_aaf(&exported.value, &InterchangeOptions::default()).expect("aaf import");
    let p = &imported.value.project;

    assert_eq!(imported.value.name, "Editorial Test Cut");
    assert!((p.fps - 30.0).abs() < 1e-6);
    assert_eq!(p.timeline.audio.len(), 3);
    assert_eq!(imported.value.markers.len(), 2);

    // Track A1 clips (with leading gap 15, middle gap 30, gain & linear fades)
    let a1_track: Vec<_> = p
        .timeline
        .audio
        .iter()
        .filter(|a| a.track_id == "track-a1")
        .collect();
    assert_eq!(a1_track.len(), 2);
    assert_eq!(
        (
            a1_track[0].from,
            a1_track[0].duration_in_frames,
            a1_track[0].source_start
        ),
        (15, 120, 60)
    );
    assert!((a1_track[0].volume - (-3.0)).abs() < 0.05);
    assert!((a1_track[0].fade_in.0 - 0.5).abs() < 0.02);
    assert!((a1_track[0].fade_out.0 - 0.25).abs() < 0.02);

    assert_eq!(
        (
            a1_track[1].from,
            a1_track[1].duration_in_frames,
            a1_track[1].source_start
        ),
        (165, 90, 200)
    );
    assert!((a1_track[1].volume - 2.5).abs() < 0.05);
    assert!((a1_track[1].fade_out.0 - 0.5).abs() < 0.02);

    // Track A2 clip
    let a2_track: Vec<_> = p
        .timeline
        .audio
        .iter()
        .filter(|a| a.track_id == "track-a2")
        .collect();
    assert_eq!(a2_track.len(), 1);
    assert_eq!((a2_track[0].from, a2_track[0].duration_in_frames), (0, 270));
    assert!((a2_track[0].volume - (-6.0)).abs() < 0.05);
    assert!((a2_track[0].fade_in.0 - 1.0).abs() < 0.02);
    assert!((a2_track[0].fade_out.0 - 1.5).abs() < 0.02);

    // Media locator URLs round-tripped
    assert!(p.media.values().any(|v| v == "/Volumes/SSD/dialogue.wav"));
    assert!(p.media.values().any(|v| v == "/Volumes/SSD/music.wav"));

    // Markers round-tripped
    assert_eq!(imported.value.markers[0].frame, 30);
    assert_eq!(imported.value.markers[1].frame, 195);

    let json_out = imported_project_to_json(&imported.value, InterchangeFormat::Aaf)
        .expect("to schema 2.1 json");
    Project::parse(&json_out).expect("Project::parse aaf");
}

#[test]
fn unsupported_third_party_effects_emit_non_fatal_warnings() {
    // 1. OTIO with unknown third-party effect & extreme speed rate & MissingReference
    let otio_json = r#"{
        "OTIO_SCHEMA": "Timeline.1",
        "name": "ThirdParty",
        "global_start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0.0, "rate": 24.0 },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "children": [{
                "OTIO_SCHEMA": "Track.1",
                "name": "V1",
                "kind": "Video",
                "children": [{
                    "OTIO_SCHEMA": "Clip.2",
                    "name": "ShotA",
                    "source_range": {
                        "OTIO_SCHEMA": "TimeRange.1",
                        "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0.0, "rate": 24.0 },
                        "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 48.0, "rate": 24.0 }
                    },
                    "media_reference": { "OTIO_SCHEMA": "MissingReference.1", "name": "Offline" },
                    "effects": [
                        { "OTIO_SCHEMA": "Effect.1", "effect_name": "SapphireLensFlare" },
                        { "OTIO_SCHEMA": "LinearTimeWarp.1", "time_scalar": 99.0 }
                    ]
                }]
            }]
        }
    }"#;
    let res = otio::import_otio(otio_json, &InterchangeOptions::default()).expect("import otio");
    assert_eq!(res.value.project.timeline.layers.len(), 1);
    assert!(res.warnings.iter().any(|w| w.code == "unsupported_effect"));
    assert!(res.warnings.iter().any(|w| w.code == "clamped_speed_rate"));
    assert!(
        res.warnings
            .iter()
            .any(|w| w.code == "missing_media_reference")
    );

    // 2. FCPXML with third-party <filter-video> and unknown spine node
    let fcpxml_str = r#"<?xml version="1.0" encoding="UTF-8"?>
    <fcpxml version="1.9">
      <resources>
        <format id="r1" frameDuration="1/24s" width="1920" height="1080"/>
        <asset id="r2" name="shot.mov" start="0s" duration="240/24s" hasVideo="1" format="r1">
          <media-rep kind="original-media" src="file:///Volumes/SSD/shot.mov"/>
        </asset>
      </resources>
      <library><event name="E"><project name="P"><sequence format="r1" duration="48/24s">
        <spine>
          <asset-clip name="Clip1" ref="r2" offset="0s" duration="48/24s" start="0s">
            <filter-video ref="r99" name="FilmConvertNitrate"/>
          </asset-clip>
          <unknown-widget foo="bar"/>
        </spine>
      </sequence></project></event></library>
    </fcpxml>"#;
    let res =
        fcpxml::import_fcpxml(fcpxml_str, &InterchangeOptions::default()).expect("import fcpxml");
    assert_eq!(res.value.project.timeline.layers.len(), 1);
    assert!(res.warnings.iter().any(|w| w.code == "fcpxml_version"));
    assert!(res.warnings.iter().any(|w| w.code == "unsupported_effect"));
    assert!(
        res.warnings
            .iter()
            .any(|w| w.code == "unsupported_fcpxml_node")
    );
}

#[test]
fn malformed_and_adversarial_inputs_fail_gracefully_without_panicking() {
    let opts = InterchangeOptions::default();

    // Malformed OTIO
    let deep_json = format!(
        "{}{}",
        "{\"a\":".repeat(256),
        "1".to_owned() + &"}".repeat(256)
    );
    for bad in [
        "",
        "not json",
        "{}",
        "{\"OTIO_SCHEMA\":\"Clip.2\"}",
        &deep_json,
    ] {
        assert!(otio::import_otio(bad, &opts).is_err(), "bad otio: {bad}");
    }

    // Malformed FCPXML
    let deep_xml = format!("{}{}", "<a>".repeat(120), "</a>".repeat(120));
    for bad in [
        "",
        "<fcpxml><unclosed>",
        "<fcpxml><a></b></fcpxml>",
        "<not-fcpxml/>",
        "<!-- unterminated comment",
        "<![CDATA[unterminated",
        "<?xml version=\"1.0\"",
        "<fcpxml attr=unquoted/>",
        &deep_xml,
    ] {
        assert!(
            fcpxml::import_fcpxml(bad, &opts).is_err(),
            "bad fcpxml should return Err"
        );
    }

    // Malformed EDL
    for bad in [
        "",
        "   \n\n",
        "random garbage text without header or events",
    ] {
        assert!(edl::import_edl(bad, &opts).is_err(), "bad edl: {bad}");
    }

    // Malformed / adversarial binary AAF / CFB
    assert!(aaf::import_aaf(&[], &opts).is_err());
    assert!(aaf::import_aaf(&[0u8; 512], &opts).is_err());

    // Valid magic but huge FAT sector count (OOM trap check)
    let mut oom_cfb = vec![0u8; 1024];
    oom_cfb[0..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    oom_cfb[26..28].copy_from_slice(&3u16.to_le_bytes());
    oom_cfb[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    oom_cfb[30..32].copy_from_slice(&9u16.to_le_bytes());
    oom_cfb[32..34].copy_from_slice(&6u16.to_le_bytes());
    oom_cfb[44..48].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // huge FAT count
    assert!(aaf::import_aaf(&oom_cfb, &opts).is_err());

    // Valid magic with cyclic FAT chain (infinite loop trap check)
    let mut cyclic_cfb = vec![0u8; 2048];
    cyclic_cfb[0..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    cyclic_cfb[26..28].copy_from_slice(&3u16.to_le_bytes());
    cyclic_cfb[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    cyclic_cfb[30..32].copy_from_slice(&9u16.to_le_bytes());
    cyclic_cfb[32..34].copy_from_slice(&6u16.to_le_bytes());
    cyclic_cfb[44..48].copy_from_slice(&1u32.to_le_bytes()); // 1 FAT sector
    cyclic_cfb[48..52].copy_from_slice(&1u32.to_le_bytes()); // dir starts at sector 1
    cyclic_cfb[76..80].copy_from_slice(&0u32.to_le_bytes()); // FAT at sector 0
    // Sector 0 (offset 512): FAT[1] = 1 (self-cycle!)
    cyclic_cfb[512 + 4..512 + 8].copy_from_slice(&1u32.to_le_bytes());
    assert!(aaf::import_aaf(&cyclic_cfb, &opts).is_err());
}

#[test]
fn interchange_500_clip_perf() {
    // Build a 500-clip multi-track timeline (250 video clips across 2 tracks + 250 audio clips across 2 tracks)
    let mut media = HashMap::new();
    for i in 0..10 {
        media.insert(format!("m{i}"), format!("/Volumes/SSD/reel_{i:02}.mov"));
        media.insert(format!("a{i}"), format!("/Volumes/SSD/stem_{i:02}.wav"));
    }
    let tracks = vec![
        Track {
            id: "v1".to_owned(),
            order: 0.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "v2".to_owned(),
            order: 1.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "a1".to_owned(),
            order: 10.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "a2".to_owned(),
            order: 11.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
    ];

    let mut layers = Vec::with_capacity(250);
    let mut cursor_v1 = 0i64;
    let mut cursor_v2 = 0i64;
    for i in 0..250 {
        let on_v1 = i % 2 == 0;
        let track_id = if on_v1 { "v1" } else { "v2" };
        let from = if on_v1 { cursor_v1 } else { cursor_v2 };
        let dur = 30 + (i % 4) as i64 * 15;
        let speed = if i % 10 == 0 { 1.5 } else { 1.0 };
        let src_start = ((i * 12) % 300) as f64;
        layers.push(Layer {
            id: format!("vc-{i:03}"),
            track_id: track_id.to_owned(),
            from,
            duration_in_frames: dur,
            content: Content::Video {
                media_id: format!("m{}", i % 10),
                clip: VideoClip {
                    timing: ClipTiming {
                        curve_kind: true,
                        source_start: Some(src_start),
                        source_end: None,
                        source_rate: Some(to_rate(30.0)),
                        speed: Some(speed),
                        speed_curve: None,
                        remainder: None,
                        reversed: false,
                        duration_in_frames: Some(dur as f64),
                    },
                    from,
                    span_from: from,
                    span_source_start: src_start,
                    duration_in_frames: dur as f64,
                    source_fps: Some(30.0),
                    source_duration: Some(1800.0),
                },
                speaks: false,
                embedded_audio: Box::new(EmbeddedAudio {
                    muted: true,
                    has_src: false,
                    volume: 0.0,
                    fade_in: (0.0, 0.0, 0.52),
                    fade_out: (0.0, 0.0, 0.52),
                    speed,
                    is_reversed: false,
                    pitch_semitones: 0.0,
                    pitch_cents: 0.0,
                    source_start_exact: src_start,
                    source_fps: Some(30.0),
                    eq: None,
                    ducking: None,
                    channel_map: None,
                }),
                input_color: None,
                look: None,
                stabilization: None,
                motion_blur: None,
                shadow_pieces: Vec::new(),
                shadow_ranges: Vec::new(),
                fit: None,
            },
            source_size: Some((1920.0, 1080.0)),
            transform: None,
            transform_3d: Default::default(),
            material_3d: None,
            crop: None,
            blend_mode: 0,
            effects: Vec::new(),
            layer_styles: Vec::new(),
            is_guide: false,
            enabled: true,
            collapse_transformations: false,
            auto_orient: Default::default(),
            time_remap: None,
            parent: None,
            motion_layers: Vec::new(),
            motion_modifiers: Vec::new(),
            pin: None,
            live: None,
            live_effects: None,
            fade_in_seconds: 0.0,
            fade_out_seconds: 0.0,
            metadata: None,
            track_matte: None,
            control_overrides: BTreeMap::new(),
            linked_group_id: None,
            origin_id: None,
        });
        let step = dur + if i % 7 == 0 { 10 } else { 0 };
        if on_v1 {
            cursor_v1 += step;
        } else {
            cursor_v2 += step;
        }
    }

    let mut audio = Vec::with_capacity(250);
    let mut cursor_a1 = 0i64;
    let mut cursor_a2 = 0i64;
    for i in 0..250 {
        let on_a1 = i % 2 == 0;
        let track_id = if on_a1 { "a1" } else { "a2" };
        let from = if on_a1 { cursor_a1 } else { cursor_a2 };
        let dur = 45 + (i % 3) as i64 * 15;
        audio.push(AudioItem {
            id: format!("ac-{i:03}"),
            track_id: track_id.to_owned(),
            media_id: format!("a{}", i % 10),
            composition_id: None,
            from,
            duration_in_frames: dur,
            source_start: (i as i64 * 5) % 200,
            source_start_exact: ((i * 5) % 200) as f64,
            source_fps: Some(30.0),
            volume: if i % 3 == 0 { -2.5 } else { 0.0 },
            fade_in: (if i % 4 == 0 { 0.2 } else { 0.0 }, 0.0, 0.52),
            fade_out: (if i % 5 == 0 { 0.2 } else { 0.0 }, 0.0, 0.52),
            speed: 1.0,
            is_reversed: false,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
            enabled: true,
        });
        let step = dur + if i % 6 == 0 { 15 } else { 0 };
        if on_a1 {
            cursor_a1 += step;
        } else {
            cursor_a2 += step;
        }
    }

    let last_end = cursor_v1.max(cursor_v2).max(cursor_a1).max(cursor_a2);
    let project = Project {
        width: 1920,
        height: 1080,
        fps: 30.0,
        master_bus_db: 0.0,
        bus_audio_eq: None,
        background: [0, 0, 0],
        working_format: WorkingFormat::Float16,
        color_management: None,
        timeline: Timeline {
            tracks,
            layers,
            masks: Vec::new(),
            controllers: Vec::new(),
            keyframes: HashMap::new(),
            transitions: Vec::new(),
            windows: Vec::new(),
            adjustments: Vec::new(),
            audio,
            last_end,
            audio_buses: Vec::new(),
            cameras: Vec::new(),
            lights: Vec::new(),
            extrusions: BTreeMap::new(),
            scene_3d: Default::default(),
            markers: Vec::new(),
        },
        compositions: HashMap::new(),
        media,
        warnings: Vec::new(),
    };
    let options = InterchangeOptions {
        name: Some("500-Clip Benchmark".to_owned()),
        markers: (0..20)
            .map(|i| TimelineMarker {
                id: format!("m-{i}"),
                frame: i * 120,
                duration: 0,
                label: format!("Cue {i}"),
                color: "#3b82f6".to_owned(),
                comment: String::new(),
            })
            .collect(),
        ..Default::default()
    };

    let t0 = Instant::now();
    let otio_out = otio::export_otio(&project, &options).expect("otio 500-clip");
    let otio_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = Instant::now();
    let fcpxml_out = fcpxml::export_fcpxml(&project, &options).expect("fcpxml 500-clip");
    let fcpxml_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let t2 = Instant::now();
    let edl_out = edl::export_edl(&project, &options).expect("edl 500-clip");
    let edl_ms = t2.elapsed().as_secs_f64() * 1000.0;

    let t3 = Instant::now();
    let aaf_out = aaf::export_aaf(&project, &options).expect("aaf 500-clip");
    let aaf_ms = t3.elapsed().as_secs_f64() * 1000.0;

    println!(
        "500-clip interchange export perf: OTIO={otio_ms:.2}ms ({} B), FCPXML={fcpxml_ms:.2}ms ({} B), EDL={edl_ms:.2}ms ({} B), AAF={aaf_ms:.2}ms ({} B)",
        otio_out.value.len(),
        fcpxml_out.value.len(),
        edl_out.value.len(),
        aaf_out.value.len()
    );

    // Verify all 500-clip exports also round-trip back cleanly
    assert_eq!(
        otio::import_otio(&otio_out.value, &InterchangeOptions::default())
            .expect("otio 500 import")
            .value
            .project
            .timeline
            .layers
            .len(),
        250
    );
    assert_eq!(
        fcpxml::import_fcpxml(&fcpxml_out.value, &InterchangeOptions::default())
            .expect("fcpxml 500 import")
            .value
            .project
            .timeline
            .layers
            .len(),
        250
    );
    assert_eq!(
        aaf::import_aaf(&aaf_out.value, &InterchangeOptions::default())
            .expect("aaf 500 import")
            .value
            .project
            .timeline
            .audio
            .len(),
        250
    );

    assert!(
        otio_ms < 500.0,
        "OTIO 500-clip export took {otio_ms:.2}ms (>= 500ms)"
    );
    assert!(
        fcpxml_ms < 500.0,
        "FCPXML 500-clip export took {fcpxml_ms:.2}ms (>= 500ms)"
    );
    assert!(
        aaf_ms < 500.0,
        "AAF 500-clip export took {aaf_ms:.2}ms (>= 500ms)"
    );
}

fn sample_project() -> Project {
    let mut project = sample_multitrack_project().0;
    project
        .media
        .insert("m1".to_owned(), "/Volumes/SSD/clip_m1.mp4".to_owned());
    project
        .media
        .insert("m2".to_owned(), "/Volumes/SSD/clip_m2.mp4".to_owned());
    project
        .media
        .insert("a1".to_owned(), "/Volumes/SSD/stem_a1.wav".to_owned());
    project
}

#[allow(clippy::too_many_arguments)]
fn make_video_layer(
    id: &str,
    track: &str,
    media_id: &str,
    from: i64,
    dur: i64,
    src_start: f64,
    src_fps: f64,
    speed: f64,
    volume_db: f64,
) -> Layer {
    Layer {
        id: id.to_owned(),
        track_id: track.to_owned(),
        from,
        duration_in_frames: dur,
        content: Content::Video {
            media_id: media_id.to_owned(),
            clip: VideoClip {
                timing: ClipTiming {
                    curve_kind: true,
                    source_start: Some(src_start),
                    source_end: None,
                    source_rate: Some(to_rate(src_fps)),
                    speed: Some(speed),
                    speed_curve: None,
                    remainder: None,
                    reversed: false,
                    duration_in_frames: Some(dur as f64),
                },
                from,
                span_from: from,
                span_source_start: src_start,
                duration_in_frames: dur as f64,
                source_fps: Some(src_fps),
                source_duration: Some(600.0),
            },
            speaks: false,
            embedded_audio: Box::new(EmbeddedAudio {
                muted: true,
                has_src: false,
                volume: volume_db,
                fade_in: (0.0, 0.0, 0.52),
                fade_out: (0.0, 0.0, 0.52),
                speed,
                is_reversed: false,
                pitch_semitones: 0.0,
                pitch_cents: 0.0,
                source_start_exact: src_start,
                source_fps: Some(src_fps),
                eq: None,
                ducking: None,
                channel_map: None,
            }),
            input_color: None,
            look: None,
            stabilization: None,
            motion_blur: None,
            shadow_pieces: Vec::new(),
            shadow_ranges: Vec::new(),
            fit: None,
        },
        source_size: Some((1920.0, 1080.0)),
        transform: None,
        transform_3d: Default::default(),
        material_3d: None,
        crop: None,
        blend_mode: 0,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: false,
        enabled: true,
        collapse_transformations: false,
        auto_orient: Default::default(),
        time_remap: None,
        parent: None,
        motion_layers: Vec::new(),
        motion_modifiers: Vec::new(),
        pin: None,
        live: None,
        live_effects: None,
        fade_in_seconds: 0.0,
        fade_out_seconds: 0.0,
        metadata: None,
        track_matte: None,
        control_overrides: BTreeMap::new(),
        linked_group_id: None,
        origin_id: None,
    }
}

#[test]
fn data08_fcpxml_extreme_rational_times_never_panic() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<fcpxml version="1.10">
  <resources>
    <format id="r1" frameDuration="1/9223372036854775808s" width="1920" height="1080"/>
    <format id="r2" frameDuration="9223372036854775808/1s" width="1920" height="1080"/>
    <asset id="r3" name="clip.mp4" uid="m1" start="0s" duration="10s" hasVideo="1" hasAudio="0" format="r2">
      <media-rep kind="original-media" src="file:///Volumes/SSD/clip.mp4"/>
    </asset>
  </resources>
  <library>
    <event name="E">
      <project name="Extreme">
        <sequence format="r1" duration="10s" tcStart="-170141183460469231731687303715884105728s">
          <spine>
            <gap name="BadGap" offset="-170141183460469231731687303715884105728s" duration="1s" start="-170141183460469231731687303715884105728/1s"/>
            <asset-clip name="c1" ref="r3" offset="1s" duration="2s" start="0s"/>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
    let res = fcpxml::import_fcpxml(xml, &InterchangeOptions::default())
        .expect("extreme FCPXML rational values must not panic");
    assert!((res.value.project.fps - 30.0).abs() < 1e-6);
    assert_eq!(res.value.project.timeline.layers.len(), 1);
}

#[test]
fn data30_otio_import_handles_48khz_audio_start_time_rate_and_cross_rate_markers() {
    let otio_json = r#"{
        "OTIO_SCHEMA": "Timeline.1",
        "name": "Audio 48kHz",
        "global_start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30 },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "children": [
                {
                    "OTIO_SCHEMA": "Track.1",
                    "name": "A1",
                    "kind": "Audio",
                    "children": [
                        {
                            "OTIO_SCHEMA": "Clip.2",
                            "name": "Voice48k",
                            "source_range": {
                                "OTIO_SCHEMA": "TimeRange.1",
                                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 48000, "rate": 48000 },
                                "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 96000, "rate": 48000 }
                            },
                            "media_reference": {
                                "OTIO_SCHEMA": "ExternalReference.1",
                                "target_url": "file:///Volumes/SSD/voice.wav",
                                "available_range": {
                                    "OTIO_SCHEMA": "TimeRange.1",
                                    "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 48000 },
                                    "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 480000, "rate": 48000 }
                                }
                            },
                            "markers": [
                                {
                                    "OTIO_SCHEMA": "Marker.2",
                                    "name": "Mark48k",
                                    "marked_range": {
                                        "OTIO_SCHEMA": "TimeRange.1",
                                        "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 72000, "rate": 48000 },
                                        "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 4800, "rate": 48000 }
                                    }
                                },
                                {
                                    "OTIO_SCHEMA": "Marker.2",
                                    "name": "Mark30fps",
                                    "marked_range": {
                                        "OTIO_SCHEMA": "TimeRange.1",
                                        "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 45, "rate": 30 },
                                        "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 3, "rate": 30 }
                                    }
                                }
                            ]
                        },
                        {
                            "OTIO_SCHEMA": "Clip.2",
                            "name": "MixedRateStart",
                            "source_range": {
                                "OTIO_SCHEMA": "TimeRange.1",
                                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 48000, "rate": 48000 },
                                "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 48, "rate": 24 }
                            },
                            "media_reference": {
                                "OTIO_SCHEMA": "ExternalReference.1",
                                "target_url": "file:///Volumes/SSD/stem2.wav"
                            }
                        }
                    ]
                }
            ]
        }
    }"#;
    let res = otio::import_otio(otio_json, &InterchangeOptions::default()).expect("import otio");
    let audio = &res.value.project.timeline.audio;
    assert_eq!(audio.len(), 2);

    // 96,000 samples @ 48 kHz = 2.0s = 60 frames @ 30fps (NOT 96,000 frames).
    assert_eq!(audio[0].duration_in_frames, 60);
    assert!((audio[0].source_start_exact - 30.0).abs() < 1e-3);

    // Second clip: start_time 48,000 @ 48 kHz (1.0s) converted to 24fps = 24.0; duration 48 @ 24fps = 60 @ 30fps.
    assert_eq!(audio[1].from, 60);
    assert_eq!(audio[1].duration_in_frames, 60);
    assert!((audio[1].source_start_exact - 24.0).abs() < 1e-3);
    assert_eq!(audio[1].source_fps, Some(24.0));

    // Both markers are at 1.5s source -> 0.5s into clip = frame 15 @ 30fps, duration 3 frames (0.1s).
    assert_eq!(res.value.markers.len(), 2);
    for m in &res.value.markers {
        assert_eq!(m.frame, 15, "marker `{}` landed at wrong frame", m.label);
        assert_eq!(m.duration, 3, "marker `{}` had wrong duration", m.label);
    }
}

#[test]
fn data31_fcpxml_import_honors_sequence_tc_start() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<fcpxml version="1.10">
  <resources>
    <format id="r1" frameDuration="1/30s" width="1920" height="1080"/>
    <asset id="r2" name="clip.mp4" uid="m1" start="0s" duration="300/30s" hasVideo="1" hasAudio="1" format="r1">
      <media-rep kind="original-media" src="file:///Volumes/SSD/clip.mp4"/>
    </asset>
    <asset id="r3" name="bed.wav" uid="a1" start="0s" duration="300/30s" hasVideo="0" hasAudio="1" format="r1">
      <media-rep kind="original-media" src="file:///Volumes/SSD/bed.wav"/>
    </asset>
  </resources>
  <library>
    <event name="E">
      <project name="OneHourStart">
        <sequence format="r1" duration="120/30s" tcStart="3600s" tcFormat="NDF">
          <spine>
            <asset-clip name="First" ref="r2" offset="3600s" duration="60/30s" start="10/30s">
              <marker start="25/30s" duration="1/30s" value="Beat"/>
              <asset-clip name="Bed" ref="r3" lane="-1" offset="20/30s" duration="30/30s" start="0s"/>
            </asset-clip>
            <asset-clip name="Second" ref="r2" duration="60/30s" start="70/30s"/>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
    let res = fcpxml::import_fcpxml(xml, &InterchangeOptions::default()).expect("import tcStart");
    let layers = &res.value.project.timeline.layers;
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].from, 0, "tcStart must be subtracted from clip 1");
    assert_eq!(layers[1].from, 60, "implicit spine_cursor clip 2 at 60");
    assert_eq!(res.value.project.timeline.audio.len(), 1);
    assert_eq!(res.value.project.timeline.audio[0].from, 10);
    assert_eq!(res.value.markers.len(), 1);
    assert_eq!(res.value.markers[0].frame, 15);
}

#[test]
fn data32_overlapping_clips_advance_export_cursor_monotonically_across_formats() {
    let mut project = sample_project();
    // Replace timeline with overlapping clips A(0..100), B(50..70), C(100..150) on both V1 and A1.
    let v_a = make_video_layer("va", "track-v1", "m1", 0, 100, 0.0, 30.0, 1.0, 0.0);
    let v_b = make_video_layer("vb", "track-v1", "m1", 50, 20, 0.0, 30.0, 1.0, 0.0);
    let v_c = make_video_layer("vc", "track-v1", "m1", 100, 50, 0.0, 30.0, 1.0, 0.0);
    project.timeline.layers = vec![v_a, v_b, v_c];
    project.timeline.transitions.clear();

    let mk_audio = |id: &str, from: i64, dur: i64| AudioItem {
        id: id.to_owned(),
        track_id: "track-a1".to_owned(),
        media_id: "a1".to_owned(),
        composition_id: None,
        from,
        duration_in_frames: dur,
        source_start: 0,
        source_start_exact: 0.0,
        source_fps: Some(30.0),
        volume: 0.0,
        fade_in: (0.0, 0.0, 0.52),
        fade_out: (0.0, 0.0, 0.52),
        speed: 1.0,
        is_reversed: false,
        pitch_semitones: 0.0,
        pitch_cents: 0.0,
        eq: None,
        ducking: None,
        metadata: None,
        channel_map: None,
        linked_group_id: None,
        origin_id: None,
        enabled: true,
    };
    project.timeline.audio = vec![
        mk_audio("aa", 0, 100),
        mk_audio("ab", 50, 20),
        mk_audio("ac", 100, 50),
    ];
    project.timeline.tracks = vec![
        Track {
            id: "track-v1".to_owned(),
            order: 0.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "track-a1".to_owned(),
            order: 1.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
    ];
    project.timeline.last_end = 150;

    let opts = InterchangeOptions::default();

    // OTIO
    let otio_out = otio::export_otio(&project, &opts).expect("otio export");
    assert!(
        otio_out
            .warnings
            .iter()
            .filter(|w| w.code == "overlapping_clips")
            .count()
            >= 2,
        "OTIO must warn on both video and audio overlaps"
    );
    let otio_in = otio::import_otio(&otio_out.value, &opts).expect("otio reimport");
    let v_starts: Vec<i64> = otio_in
        .value
        .project
        .timeline
        .layers
        .iter()
        .map(|l| l.from)
        .collect();
    let a_starts: Vec<i64> = otio_in
        .value
        .project
        .timeline
        .audio
        .iter()
        .map(|a| a.from)
        .collect();
    assert_eq!(v_starts, vec![0, 100, 120]);
    assert_eq!(a_starts, vec![0, 100, 120]);

    // FCPXML
    let fcpxml_out = fcpxml::export_fcpxml(&project, &opts).expect("fcpxml export");
    assert!(
        fcpxml_out
            .warnings
            .iter()
            .any(|w| w.code == "overlapping_clips"),
        "FCPXML must warn on overlapping spine clips"
    );
    let fcpxml_in = fcpxml::import_fcpxml(&fcpxml_out.value, &opts).expect("fcpxml reimport");
    let f_starts: Vec<i64> = fcpxml_in
        .value
        .project
        .timeline
        .layers
        .iter()
        .map(|l| l.from)
        .collect();
    assert_eq!(f_starts, vec![0, 100, 120]);

    // AAF
    let aaf_out = aaf::export_aaf(&project, &opts).expect("aaf export");
    assert!(
        aaf_out
            .warnings
            .iter()
            .any(|w| w.code == "overlapping_clips"),
        "AAF must warn on overlapping audio clips"
    );
    let aaf_in = aaf::import_aaf(&aaf_out.value, &opts).expect("aaf reimport");
    let aaf_starts: Vec<i64> = aaf_in
        .value
        .project
        .timeline
        .audio
        .iter()
        .map(|a| a.from)
        .collect();
    assert_eq!(aaf_starts, vec![0, 100, 120]);
}

#[test]
fn data33_duplicate_clip_names_deduplicate_across_layers_and_audio() {
    let otio_json = r#"{
        "OTIO_SCHEMA": "Timeline.1",
        "name": "DupNames",
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": [
                {
                    "OTIO_SCHEMA": "Track.1",
                    "name": "V1",
                    "kind": "Video",
                    "children": [
                        {
                            "OTIO_SCHEMA": "Clip.2",
                            "name": "ShotA",
                            "source_range": {
                                "OTIO_SCHEMA": "TimeRange.1",
                                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30 },
                                "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 30, "rate": 30 }
                            },
                            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///Volumes/SSD/a.mp4" }
                        },
                        {
                            "OTIO_SCHEMA": "Transition.1",
                            "name": "Dissolve",
                            "transition_type": "SMPTE_Dissolve",
                            "in_offset": { "OTIO_SCHEMA": "RationalTime.1", "value": 5, "rate": 30 },
                            "out_offset": { "OTIO_SCHEMA": "RationalTime.1", "value": 5, "rate": 30 }
                        },
                        {
                            "OTIO_SCHEMA": "Clip.2",
                            "name": "ShotA",
                            "source_range": {
                                "OTIO_SCHEMA": "TimeRange.1",
                                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 30, "rate": 30 },
                                "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 30, "rate": 30 }
                            },
                            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///Volumes/SSD/a.mp4" }
                        }
                    ]
                },
                {
                    "OTIO_SCHEMA": "Track.1",
                    "name": "A1",
                    "kind": "Audio",
                    "children": [
                        {
                            "OTIO_SCHEMA": "Clip.2",
                            "name": "ShotA",
                            "source_range": {
                                "OTIO_SCHEMA": "TimeRange.1",
                                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30 },
                                "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 60, "rate": 30 }
                            },
                            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "file:///Volumes/SSD/a.wav" }
                        }
                    ]
                }
            ]
        }
    }"#;
    let otio_res = otio::import_otio(otio_json, &InterchangeOptions::default()).expect("otio dup");
    let mut ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for l in &otio_res.value.project.timeline.layers {
        assert!(ids.insert(l.id.as_str()), "duplicate layer id: {}", l.id);
    }
    for a in &otio_res.value.project.timeline.audio {
        assert!(
            ids.insert(a.id.as_str()),
            "audio id collides with existing id: {}",
            a.id
        );
    }
    assert_eq!(otio_res.value.project.timeline.transitions.len(), 1);
    let tr = &otio_res.value.project.timeline.transitions[0];
    assert_ne!(tr.left_clip_id, tr.right_clip_id);

    let fcpxml_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<fcpxml version="1.10">
  <resources>
    <format id="r1" frameDuration="1/30s" width="1920" height="1080"/>
    <asset id="r2" name="a.mp4" uid="m1" start="0s" duration="300/30s" hasVideo="1" hasAudio="1" format="r1">
      <media-rep kind="original-media" src="file:///Volumes/SSD/a.mp4"/>
    </asset>
  </resources>
  <library><event name="E"><project name="DupFcp"><sequence format="r1" duration="60/30s" tcStart="0s">
    <spine>
      <asset-clip name="ShotA" ref="r2" offset="0s" duration="30/30s" start="0s">
        <asset-clip name="ShotA" ref="r2" lane="-1" offset="0s" duration="30/30s" start="0s"/>
      </asset-clip>
      <transition name="Cross Dissolve" offset="25/30s" duration="10/30s"/>
      <asset-clip name="ShotA" ref="r2" offset="30/30s" duration="30/30s" start="30/30s"/>
    </spine>
  </sequence></project></event></library>
</fcpxml>"#;
    let fcp_res =
        fcpxml::import_fcpxml(fcpxml_doc, &InterchangeOptions::default()).expect("fcpxml dup");
    let mut fcp_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for l in &fcp_res.value.project.timeline.layers {
        assert!(fcp_ids.insert(l.id.as_str()), "duplicate layer id {}", l.id);
    }
    for a in &fcp_res.value.project.timeline.audio {
        assert!(fcp_ids.insert(a.id.as_str()), "duplicate audio id {}", a.id);
    }
    assert_eq!(fcp_res.value.project.timeline.transitions.len(), 1);
    let ftr = &fcp_res.value.project.timeline.transitions[0];
    assert_ne!(ftr.left_clip_id, ftr.right_clip_id);
}

#[test]
fn data34_cross_fps_clips_preserve_source_timing_in_fcpxml_edl_and_aaf() {
    let mut project = sample_project();
    project.fps = 30.0;
    // 60fps video clip at source_start = 120 frames (2.0s), source_duration = 600 frames (10.0s), dur = 30 (1.0s).
    let mut v60 = make_video_layer("v60", "track-v1", "m1", 0, 30, 120.0, 60.0, 1.0, 0.0);
    if let Content::Video { clip, .. } = &mut v60.content {
        clip.source_duration = Some(600.0);
    }
    project.timeline.layers = vec![v60];
    project.timeline.transitions.clear();
    project.timeline.audio = vec![AudioItem {
        id: "a60".to_owned(),
        track_id: "track-a1".to_owned(),
        media_id: "a1".to_owned(),
        composition_id: None,
        from: 0,
        duration_in_frames: 30,
        source_start: 120,
        source_start_exact: 120.0,
        source_fps: Some(60.0),
        volume: 0.0,
        fade_in: (0.0, 0.0, 0.52),
        fade_out: (0.0, 0.0, 0.52),
        speed: 1.0,
        is_reversed: false,
        pitch_semitones: 0.0,
        pitch_cents: 0.0,
        eq: None,
        ducking: None,
        metadata: None,
        channel_map: None,
        linked_group_id: None,
        origin_id: None,
        enabled: true,
    }];
    project.timeline.tracks = vec![
        Track {
            id: "track-v1".to_owned(),
            order: 0.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
        Track {
            id: "track-a1".to_owned(),
            order: 1.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        },
    ];
    project.timeline.last_end = 30;
    let opts = InterchangeOptions::default();

    // 1. FCPXML emits a separate 60fps <format> resource and round-trips source_fps/source_start/source_duration.
    let fcp_out = fcpxml::export_fcpxml(&project, &opts).expect("fcpxml export 60in30");
    assert!(
        fcp_out.value.contains("frameDuration=\"1/60s\""),
        "expected per-rate 60fps <format> resource in FCPXML:\n{}",
        fcp_out.value
    );
    let fcp_in = fcpxml::import_fcpxml(&fcp_out.value, &opts).expect("fcpxml import 60in30");
    let Content::Video { clip, .. } = &fcp_in.value.project.timeline.layers[0].content else {
        panic!("expected video");
    };
    assert_eq!(clip.source_fps, Some(60.0));
    assert!((clip.span_source_start - 120.0).abs() < 1e-3);
    assert_eq!(clip.source_duration, Some(600.0));

    // 2. EDL converts 60fps source_start (120 frames = 2.0s) into 30fps SMPTE 00:00:02:00..00:00:03:00.
    let edl_out = edl::export_edl(&project, &opts).expect("edl export 60in30");
    assert!(
        edl_out.value.contains("00:00:02:00 00:00:03:00"),
        "expected 2.0s..3.0s source TC in EDL:\n{}",
        edl_out.value
    );
    let edl_in = edl::import_edl(&edl_out.value, &opts).expect("edl import 60in30");
    let Content::Video { clip: edl_clip, .. } = &edl_in.value.project.timeline.layers[0].content
    else {
        panic!("expected video");
    };
    let edl_sec = edl_clip.span_source_start / edl_clip.source_fps.unwrap_or(30.0);
    assert!((edl_sec - 2.0).abs() < 1e-3);
    let edl_a = &edl_in.value.project.timeline.audio[0];
    assert!((edl_a.source_start_exact / edl_a.source_fps.unwrap_or(30.0) - 2.0).abs() < 1e-3);

    // 3. AAF converts 60fps source_start (120 frames = 2.0s) into 30fps edit-rate (60 frames = 2.0s).
    let aaf_out = aaf::export_aaf(&project, &opts).expect("aaf export 60in30");
    let aaf_in = aaf::import_aaf(&aaf_out.value, &opts).expect("aaf import 60in30");
    let aaf_a = &aaf_in.value.project.timeline.audio[0];
    let aaf_sec = aaf_a.source_start_exact / aaf_a.source_fps.unwrap_or(30.0);
    assert!(
        (aaf_sec - 2.0).abs() < 1e-3,
        "expected AAF audio source start at 2.0s, got {aaf_sec}s"
    );
}

#[test]
fn data36_rfc8089_file_url_conversion_preserves_unc_localhost_and_relative_paths() {
    // Windows UNC paths
    assert_eq!(
        file_url_to_path("file://server/share/my%20clip.mp4"),
        "//server/share/my clip.mp4"
    );
    assert_eq!(
        path_to_file_url(r"\\server\share\my clip.mp4"),
        "file://server/share/my%20clip.mp4"
    );
    assert_eq!(
        path_to_file_url("//server/share/my clip.mp4"),
        "file://server/share/my%20clip.mp4"
    );
    assert_eq!(
        file_url_to_path(&path_to_file_url(r"\\fileserver\media\shot 01.mov")),
        "//fileserver/media/shot 01.mov"
    );

    // Case-insensitive localhost authority
    assert_eq!(
        file_url_to_path("file://LOCALHOST/Volumes/SSD/clip.mp4"),
        "/Volumes/SSD/clip.mp4"
    );
    assert_eq!(
        file_url_to_path("file://LocalHost/C:/media/clip%201.mp4"),
        "C:/media/clip 1.mp4"
    );

    // Relative collected paths must NOT get promoted to file:/// (absolute root)
    assert_eq!(path_to_file_url("media/clip.mp4"), "media/clip.mp4");
    assert_eq!(
        file_url_to_path(&path_to_file_url("media/clip.mp4")),
        "media/clip.mp4"
    );

    // Windows drive and POSIX absolute paths still round-trip cleanly
    assert_eq!(
        path_to_file_url(r"C:\media\clip 1.mp4"),
        "file:///C:/media/clip%201.mp4"
    );
    assert_eq!(
        file_url_to_path("file:///C:/media/clip%201.mp4"),
        "C:/media/clip 1.mp4"
    );
    assert_eq!(
        path_to_file_url("/Volumes/SSD/clip 1.mp4"),
        "file:///Volumes/SSD/clip%201.mp4"
    );
}

#[test]
fn data39_fcpxml_export_preserves_secondary_video_mute_and_warns_non_primary_transitions() {
    let mut project = sample_project();
    let v1 = make_video_layer("v1", "track-v1", "m1", 0, 90, 0.0, 30.0, 1.0, 0.0);
    let mut v2_a = make_video_layer("v2a", "track-v2", "m2", 0, 45, 0.0, 30.0, 1.0, 0.0);
    let mut v2_b = make_video_layer("v2b", "track-v2", "m2", 45, 45, 0.0, 30.0, 1.0, 0.0);
    // Explicitly mute secondary video clip with 0 dB volume (not -60 dB)
    if let Content::Video { embedded_audio, .. } = &mut v2_a.content {
        embedded_audio.muted = true;
        embedded_audio.volume = 0.0;
    }
    if let Content::Video { embedded_audio, .. } = &mut v2_b.content {
        embedded_audio.muted = false;
        embedded_audio.volume = -3.0;
    }
    project.timeline.layers = vec![v1, v2_a, v2_b];
    project.timeline.audio.clear();
    project.timeline.transitions = vec![Transition {
        id: "tr-v2".to_owned(),
        presentation: "dissolve".to_owned(),
        timing: Timing::Linear,
        left_clip_id: "v2a".to_owned(),
        right_clip_id: "v2b".to_owned(),
        track_id: "track-v2".to_owned(),
        duration_in_frames: 15.0,
        direction: 0,
        alignment: Some(0.5),
        properties: BTreeMap::new(),
    }];

    let out = fcpxml::export_fcpxml(&project, &InterchangeOptions::default()).expect("export");
    assert!(
        out.warnings.iter().any(
            |w| w.code == "unsupported_transition" && w.track_id.as_deref() == Some("track-v2")
        ),
        "expected warning for unexported secondary-track transition, got: {:?}",
        out.warnings
    );

    let reimported =
        fcpxml::import_fcpxml(&out.value, &InterchangeOptions::default()).expect("reimport");
    let v2a_in = reimported
        .value
        .project
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "v2a")
        .expect("v2a reimported");
    let Content::Video { embedded_audio, .. } = &v2a_in.content else {
        panic!("expected video");
    };
    assert!(
        embedded_audio.muted,
        "secondary video clip mute must survive FCPXML round-trip"
    );
}

#[test]
fn wave4_interchange_polish_warnings_edl_reels_ae_easing_and_overlap_trim() {
    // 1. DATA-60: warn_unrepresented_project_features reports text/masks/3D.
    let mut proj = Project::parse(
        r#"{
            "schemaVersion": "2.1",
            "id": "p-w4",
            "name": "W4",
            "metadata": {"width": 1280, "height": 720, "fps": 30},
            "media": {
                "m1": "/tmp/long_prefix_take_alpha.mp4",
                "m2": "/tmp/long_prefix_take_beta.mp4"
            },
            "timeline": {
                "tracks": [
                    {"id": "v1", "kind": "video", "visible": true, "order": 0},
                    {"id": "a1", "kind": "audio", "visible": true, "order": 1}
                ],
                "items": [
                    {"id": "c1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "embeddedAudioMuted": true},
                    {"id": "c2", "type": "video", "trackId": "v1", "from": 40, "durationInFrames": 50, "mediaId": "m2", "sourceStart": 0, "sourceEnd": 50, "sourceFps": 30, "embeddedAudioMuted": true},
                    {"id": "t1", "type": "text", "trackId": "v1", "from": 0, "durationInFrames": 30, "text": "Title"},
                    {"id": "au1", "type": "audio", "trackId": "a1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceFps": 30},
                    {"id": "au2", "type": "audio", "trackId": "a1", "from": 40, "durationInFrames": 50, "mediaId": "m2", "sourceStart": 0, "sourceFps": 30}
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        }"#,
    )
    .expect("parse");
    proj.timeline
        .cameras
        .push(crate::project::Camera3D::with_defaults(
            "cam-1", "v1", 0, 30, 1280.0,
        ));

    let edl_out = edl::export_edl(&proj, &InterchangeOptions::default()).expect("edl");
    assert!(
        edl_out
            .warnings
            .iter()
            .any(|w| w.code == "unsupported_layer_kind"),
        "expected text layer warning: {:?}",
        edl_out.warnings
    );
    assert!(
        edl_out
            .warnings
            .iter()
            .any(|w| w.code == "unsupported_feature"),
        "expected 3D camera warning: {:?}",
        edl_out.warnings
    );
    // DATA-61: distinct media with identical 8-char prefix must get distinct EDL reel names.
    assert!(
        edl_out.value.contains("LONG_PRE") && edl_out.value.contains("LONG_PR2"),
        "expected deduplicated reel names in EDL:\n{}",
        edl_out.value
    );

    // DATA-64: FCPXML preserves overlapping clips monotonically (DATA-32) AND attaches secondary/audio
    // clips past the primary spine end to the last anchor (not anchor 0) with sanitized speeds.
    let mut fcp_proj = proj.clone();
    fcp_proj
        .timeline
        .audio
        .push(crate::project::types::AudioItem {
            id: "au-late".into(),
            track_id: "a1".into(),
            media_id: "m1".into(),
            composition_id: None,
            from: 200,
            duration_in_frames: 30,
            source_start: 0,
            source_start_exact: 0.0,
            source_fps: Some(30.0),
            volume: 0.0,
            fade_in: (0.0, 0.0, 0.52),
            fade_out: (0.0, 0.0, 0.52),
            speed: -2.0, // invalid negative speed must sanitize to 1.0 instead of broken timeMap
            is_reversed: false,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
            enabled: true,
        });
    let fcp_out = fcpxml::export_fcpxml(&fcp_proj, &InterchangeOptions::default()).expect("fcpxml");
    assert!(
        fcp_out
            .warnings
            .iter()
            .any(|w| w.code == "overlapping_clips"),
        "expected overlapping_clips warning in FCPXML"
    );
    let fcp_in = fcpxml::import_fcpxml(&fcp_out.value, &InterchangeOptions::default()).expect("in");
    assert_eq!(fcp_in.value.project.timeline.layers.len(), 2);
    let late_audio = fcp_in
        .value
        .project
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "au-late")
        .expect("late audio round-tripped");
    assert_eq!(late_audio.from, 200);
    assert!((late_audio.speed - 1.0).abs() < 1e-6);

    // DATA-65: AAF exports embedded audio with non-positive/NaN speed sanitized cleanly.
    let aaf_out = aaf::export_aaf(&proj, &InterchangeOptions::default()).expect("aaf");
    assert!(
        aaf_out
            .warnings
            .iter()
            .any(|w| w.code == "overlapping_clips"),
        "expected overlapping_clips warning in AAF"
    );
    let aaf_in = aaf::import_aaf(&aaf_out.value, &InterchangeOptions::default()).expect("aaf in");
    assert_eq!(aaf_in.value.project.timeline.audio.len(), 2);

    // DATA-62: AE easing sorts valid keyframes before pairing kf[i].out_ease with kf[i+1].in_ease
    // and emits mask fallback warning.
    let ae_json = r#"{
        "aeBridgeVersion": "1.0",
        "compositions": [{
            "id": "comp-1", "name": "AE", "width": 1280, "height": 720, "fps": 30, "duration": 2.0,
            "layers": [{
                "name": "Solid", "kind": "solid", "inPoint": 0, "outPoint": 2.0,
                "source": {"solidColor": [1, 0, 0], "width": 1280, "height": 720},
                "transform": {
                    "opacity": {
                        "value": 100,
                        "keyframes": [
                            {"time": 1.0, "value": 100, "inType": "bezier", "outType": "linear", "inEase": [{"speed": 0, "influence": 80}]},
                            {"time": 0.0, "value": 0, "inType": "linear", "outType": "bezier", "outEase": [{"speed": 0, "influence": 20}]}
                        ]
                    }
                },
                "masks": [{"mode": "add", "path": {"vertices": [[0, 0], [10, 10]]}}]
            }]
        }]
    }"#;
    let ae_res =
        ae_bridge::import_ae_bridge(ae_json, &InterchangeOptions::default()).expect("ae import");
    assert!(
        ae_res
            .warnings
            .iter()
            .any(|w| w.code == "mask_path_fallback"),
        "expected mask fallback warning: {:?}",
        ae_res.warnings
    );
    let kfs = ae_res
        .value
        .project
        .timeline
        .keyframes
        .values()
        .next()
        .expect("keyframes");
    let op_lane = kfs
        .lanes
        .iter()
        .find(|l| l.property == editor_types::property::PropertyId::Opacity)
        .expect("opacity lane");
    let bez = op_lane.keyframes[0]
        .config
        .and_then(|c| c.bezier)
        .expect("cubic bezier on kf 0");
    assert!((bez.x1 - 0.20).abs() < 1e-6);
    assert!(
        (bez.x2 - 0.20).abs() < 1e-6,
        "x2 must use kf[1].inEase (1 - 0.80 = 0.20), got {}",
        bez.x2
    );
}
