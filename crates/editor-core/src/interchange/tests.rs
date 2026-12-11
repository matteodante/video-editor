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
            },
            source_size: Some((1920.0, 1080.0)),
            transform: None,
            transform_3d: Default::default(),
            crop: None,
            blend_mode: 0,
            effects,
            layer_styles: Vec::new(),
            is_guide: false,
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
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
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
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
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
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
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
            },
            source_size: Some((1920.0, 1080.0)),
            transform: None,
            transform_3d: Default::default(),
            crop: None,
            blend_mode: 0,
            effects: Vec::new(),
            layer_styles: Vec::new(),
            is_guide: false,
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
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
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
