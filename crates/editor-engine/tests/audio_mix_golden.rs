#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pins what the mixer makes of a project without buses, sends, panning or automation lanes: track volume,
//! mute and solo, fades, clip volume keyframes, an EQ'd clip, ducking triggered by another track, a
//! crossfade, the master bus EQ and the master level. The fingerprint in `goldens/audio_mix.json` was
//! captured from the mixer as it was before buses existed; the bus graph must keep reproducing it.
//! The keyframed clip sits on a 0 dB track: the old mixer let a clip's volume keyframes replace its
//! track's volume too, which the bus graph fixes (the track fader reaches keyframed clips), so that one
//! case is pinned by its own test rather than here.
//! Run with `UPDATE_GOLDENS=1` to capture it again (only when a change of sound is intended).

use editor_core::project::Project;
use editor_engine::audio_mixer::{AudioMixer, BLOCK_FRAMES};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const RATE: u32 = 48_000;
const SECONDS: f64 = 4.0;
const TOLERANCE: f64 = 2e-5;

/// (frequency, amplitude) pairs summed into one channel.
type Tones = &'static [(f64, f64)];

/// A 16-bit stereo WAV whose left and right channels are sums of the given (frequency, amplitude) tones.
fn write_wav(path: &Path, left: &[(f64, f64)], right: &[(f64, f64)]) {
    let frames = (f64::from(RATE) * SECONDS) as usize;
    let data_bytes = (frames * 4) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    let tone = |tones: &[(f64, f64)], i: usize| -> i16 {
        let t = i as f64 / f64::from(RATE);
        let v: f64 = tones.iter().map(|(f, a)| a * (TAU * f * t).sin()).sum();
        (v * 32767.0).round().clamp(-32768.0, 32767.0) as i16
    };
    for i in 0..frames {
        out.extend_from_slice(&tone(left, i).to_le_bytes());
        out.extend_from_slice(&tone(right, i).to_le_bytes());
    }
    fs::write(path, out).unwrap();
}

struct Media {
    dir: PathBuf,
    files: HashMap<String, PathBuf>,
}

impl Drop for Media {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn media(tag: &str) -> Media {
    let dir = std::env::temp_dir().join(format!("audio_mix_golden_{tag}_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let specs: [(&str, Tones, Tones); 4] = [
        ("m0", &[(440.0, 0.5)], &[(440.0, 0.25)]),
        ("m1", &[(660.0, 0.4)], &[(990.0, 0.4)]),
        ("m2", &[(220.0, 0.3), (1320.0, 0.2)], &[(330.0, 0.3)]),
        ("m3", &[(550.0, 0.45)], &[(550.0, 0.45)]),
    ];
    let mut files = HashMap::new();
    for (id, l, r) in specs {
        let path = dir.join(format!("{id}.wav"));
        write_wav(&path, l, r);
        files.insert(id.to_string(), path);
    }
    Media { dir, files }
}

fn project(solo_dialogue: bool) -> Project {
    let json = format!(
        r#"{{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
        "timeline": {{
            "masterBusDb": -3.0,
            "busAudioEq": {{ "enabled": true, "highCutEnabled": true, "highCutFrequencyHz": 6000 }},
            "tracks": [
                {{ "id": "t0", "order": 0, "muted": false, "solo": {solo_dialogue}, "volume": -6 }},
                {{ "id": "t1", "order": 1, "muted": false, "solo": false, "volume": 0 }},
                {{ "id": "t2", "order": 2, "muted": true, "solo": false, "volume": 0 }},
                {{ "id": "t3", "order": 3, "muted": false, "solo": false, "volume": 2 }}
            ],
            "items": [
                {{ "id": "a0", "trackId": "t0", "from": 6, "durationInFrames": 84, "type": "audio",
                   "mediaId": "m0", "volume": 0, "audioFadeIn": 0.5, "audioFadeOut": 0.4,
                   "audioEqLowCutEnabled": true, "audioEqLowCutFrequencyHz": 300 }},
                {{ "id": "a1", "trackId": "t1", "from": 0, "durationInFrames": 120, "type": "audio",
                   "mediaId": "m1", "volume": -2,
                   "audioDucking": {{ "enabled": true, "triggerTrackIds": ["t0"], "targetGainDb": -12,
                                      "thresholdDb": -40, "attackMs": 20, "releaseMs": 200 }} }},
                {{ "id": "a2", "trackId": "t2", "from": 0, "durationInFrames": 120, "type": "audio",
                   "mediaId": "m2", "volume": 0 }},
                {{ "id": "a3", "trackId": "t3", "from": 0, "durationInFrames": 60, "type": "audio",
                   "mediaId": "m2", "sourceStart": 0, "volume": -4 }},
                {{ "id": "a4", "trackId": "t3", "from": 60, "durationInFrames": 60, "type": "audio",
                   "mediaId": "m3", "sourceStart": 30, "volume": -4 }}
            ],
            "transitions": [{{
                "id": "tr0", "type": "crossfade", "presentation": "dissolve", "timing": "linear",
                "leftClipId": "a3", "rightClipId": "a4", "trackId": "t3", "durationInFrames": 20
            }}],
            "keyframes": [{{
                "itemId": "a1",
                "lanes": [{{ "property": "volume", "keyframes": [
                    {{ "id": "k0", "frame": 0, "value": -12.0, "easing": "linear" }},
                    {{ "id": "k1", "frame": 45, "value": 0.0, "easing": "linear" }}
                ] }}]
            }}]
        }}
    }}"#
    );
    Project::parse(&json).unwrap()
}

/// Per 512-sample block: the meter's peaks and RMS, and the first and a middle output frame.
fn fingerprint(project: &Project, files: &HashMap<String, PathBuf>) -> Vec<[f64; 8]> {
    let plan = project.audio().unwrap();
    assert_eq!(plan.transitions.len(), 1, "the crossfade reaches the plan");
    let mut mixer = AudioMixer::new(Arc::new(plan), files.clone());
    let blocks = (SECONDS * f64::from(RATE)) as usize / BLOCK_FRAMES;
    let mut out = vec![0.0_f32; BLOCK_FRAMES * 2];
    (0..blocks)
        .map(|b| {
            let m = mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut out, 1.0, false);
            let mid = BLOCK_FRAMES / 2 * 2;
            [
                f64::from(m.peak_l),
                f64::from(m.peak_r),
                f64::from(m.rms_l),
                f64::from(m.rms_r),
                f64::from(out[0]),
                f64::from(out[1]),
                f64::from(out[mid]),
                f64::from(out[mid + 1]),
            ]
        })
        .collect()
}

#[test]
fn a_project_without_buses_mixes_as_it_did_before_the_bus_graph() {
    let media = media("mix");
    let mixed = fingerprint(&project(false), &media.files);
    let solo = fingerprint(&project(true), &media.files);
    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/audio_mix.json");
    if std::env::var("UPDATE_GOLDENS").as_deref() == Ok("1") {
        let round = |blocks: &[[f64; 8]]| -> Vec<[f64; 8]> {
            blocks
                .iter()
                .map(|b| b.map(|v| (v * 1e8).round() / 1e8))
                .collect()
        };
        let json = serde_json::json!({ "mixed": round(&mixed), "solo": round(&solo) });
        fs::write(&golden_path, serde_json::to_string(&json).unwrap() + "\n").unwrap();
    }
    let golden: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&golden_path).unwrap()).unwrap();
    for (name, actual) in [("mixed", &mixed), ("solo", &solo)] {
        let expected: Vec<[f64; 8]> = serde_json::from_value(golden[name].clone()).unwrap();
        assert_eq!(expected.len(), actual.len(), "{name}: block count");
        let audible = expected.iter().filter(|b| b[0] > 0.01).count();
        assert!(
            audible > expected.len() / 2,
            "{name}: the golden is mostly silence"
        );
        for (b, (e, a)) in expected.iter().zip(actual).enumerate() {
            for k in 0..8 {
                assert!(
                    (e[k] - a[k]).abs() <= TOLERANCE,
                    "{name}: block {b} value {k}: expected {}, got {}",
                    e[k],
                    a[k]
                );
            }
        }
    }
}

fn write_impulse_wav(path: &Path, impulse_sample: usize, total_samples: usize) {
    let data_bytes = (total_samples * 4) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..total_samples {
        let s: i16 = if i == impulse_sample { 26_214 } else { 0 };
        out.extend_from_slice(&s.to_le_bytes());
        out.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, out).unwrap();
}

fn mix_impulse_index(
    project: &Project,
    files: &HashMap<String, PathBuf>,
    total_samples: usize,
) -> usize {
    let plan = Arc::new(project.audio().expect("audio plan"));
    let mut mixer = AudioMixer::new(plan, files.clone());
    let mut best_sample = 0usize;
    let mut best_amp = 0.0f32;
    let mut cursor = 0usize;
    let mut buf = vec![0.0f32; BLOCK_FRAMES * 2];
    while cursor < total_samples {
        mixer.mix_block(cursor as u64, &mut buf, 1.0, false);
        let frames = BLOCK_FRAMES.min(total_samples - cursor);
        for i in 0..frames {
            let amp = buf[i * 2].abs();
            if amp > best_amp {
                best_amp = amp;
                best_sample = cursor + i;
            }
        }
        cursor += frames;
    }
    assert!(
        best_amp > 0.2,
        "missing impulse in mixed output: peak={best_amp}"
    );
    best_sample
}

#[test]
fn fractional_split_preserves_embedded_and_linked_audio_impulse_sample() {
    use editor_core::commands::Command;
    use editor_core::session::Session;

    let dir = std::env::temp_dir().join(format!("audio_split_impulse_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let wav_path = dir.join("impulse.wav");
    write_impulse_wav(&wav_path, 48_000, 144_000);
    let mut files = HashMap::new();
    files.insert("m".to_string(), wav_path);

    let embedded_doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m": "impulse.wav" },
        "timeline": {
            "tracks": [{ "id": "v", "order": 0 }],
            "items": [{
                "id": "a", "trackId": "v", "from": 0, "durationInFrames": 60,
                "type": "video", "mediaId": "m", "src": "impulse.wav", "audioSrc": "embedded",
                "sourceWidth": 256, "sourceHeight": 144, "sourceStart": 0,
                "sourceDuration": 72, "sourceFps": 24, "embeddedAudioMuted": false
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    for cut in [0, 10, 11, 12] {
        let mut s = Session::from_json(embedded_doc, 1).expect("open");
        if cut > 0 {
            s.apply(
                Command::SplitClip {
                    composition_id: None,
                    item_id: "a".into(),
                    split_frame: cut,
                    new_item_id: "r".into(),
                },
                None,
            )
            .expect("split");
        }
        let saved = s.to_json().expect("save");
        let reopened = Project::parse(&saved).expect("reopen");
        let got = mix_impulse_index(&reopened, &files, 96_000);
        assert!(
            got.abs_diff(48_000) <= 1,
            "embedded cut {cut}: impulse shifted to sample {got} (expected 48000)"
        );
    }

    // Linked standalone audio item with fractional sourceStart (as the desktop UI split now writes).
    let linked_doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "a1", "order": 0, "kind": "audio" }],
            "items": [
                {
                    "id": "al", "trackId": "a1", "from": 0, "durationInFrames": 11,
                    "type": "audio", "mediaId": "m", "src": "impulse.wav",
                    "sourceStart": 0, "sourceEnd": 8.8, "sourceDuration": 72, "sourceFps": 24
                },
                {
                    "id": "ar", "trackId": "a1", "from": 11, "durationInFrames": 49,
                    "type": "audio", "mediaId": "m", "src": "impulse.wav",
                    "sourceStart": 8.8, "sourceEnd": 48, "sourceDuration": 72, "sourceFps": 24
                }
            ],
            "transitions": [], "keyframes": []
        }
    }"#;
    let linked = Project::parse(linked_doc).expect("linked audio");
    let got_linked = mix_impulse_index(&linked, &files, 96_000);
    assert!(
        got_linked.abs_diff(48_000) <= 1,
        "linked fractional split: impulse shifted to sample {got_linked} (expected 48000)"
    );

    let rev_wav_path = dir.join("impulse_rev.wav");
    write_impulse_wav(&rev_wav_path, 84_000, 144_000);
    let mut rev_files = HashMap::new();
    rev_files.insert("m".to_string(), rev_wav_path);

    let reversed_embedded = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m": "impulse_rev.wav" },
        "timeline": {
            "tracks": [{ "id": "v", "order": 0 }],
            "items": [{
                "id": "a", "trackId": "v", "from": 0, "durationInFrames": 60,
                "type": "video", "mediaId": "m", "src": "impulse_rev.wav", "audioSrc": "embedded",
                "sourceWidth": 256, "sourceHeight": 144, "sourceStart": 0, "sourceEnd": 48,
                "sourceDuration": 72, "sourceFps": 24, "isReversed": true, "embeddedAudioMuted": false
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let unsplit_rev_emb = mix_impulse_index(
        &Project::parse(reversed_embedded).expect("rev emb parse"),
        &rev_files,
        96_000,
    );
    for cut in [11, 29, 41] {
        let mut s = Session::from_json(reversed_embedded, 1).expect("open rev emb");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "a".into(),
                split_frame: cut,
                new_item_id: "r".into(),
            },
            None,
        )
        .expect("split rev emb");
        let reopened = Project::parse(&s.to_json().expect("save")).expect("reopen");
        let got = mix_impulse_index(&reopened, &rev_files, 96_000);
        assert!(
            got.abs_diff(unsplit_rev_emb) <= 2,
            "reversed embedded cut {cut}: impulse shifted to {got} (expected {unsplit_rev_emb})"
        );
    }

    let reversed_linked = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m": "impulse_rev.wav" },
        "timeline": {
            "tracks": [{ "id": "a1", "order": 0, "kind": "audio" }],
            "items": [{
                "id": "a", "trackId": "a1", "from": 0, "durationInFrames": 60,
                "type": "audio", "mediaId": "m", "src": "impulse_rev.wav",
                "sourceStart": 0, "sourceEnd": 48, "sourceDuration": 72,
                "sourceFps": 24, "isReversed": true
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let unsplit_rev_linked = mix_impulse_index(
        &Project::parse(reversed_linked).expect("rev linked parse"),
        &rev_files,
        96_000,
    );
    for cut in [11, 29, 41] {
        let mut s = Session::from_json(reversed_linked, 1).expect("open rev linked");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "a".into(),
                split_frame: cut,
                new_item_id: "r".into(),
            },
            None,
        )
        .expect("split rev linked");
        let reopened = Project::parse(&s.to_json().expect("save")).expect("reopen");
        let got = mix_impulse_index(&reopened, &rev_files, 96_000);
        assert!(
            got.abs_diff(unsplit_rev_linked) <= 2,
            "reversed linked cut {cut}: impulse shifted to {got} (expected {unsplit_rev_linked})"
        );
        s.undo(None).expect("undo rev linked split");
        let after_undo = Project::parse(&s.to_json().expect("save undo")).expect("reopen undo");
        let undo_plan = after_undo.audio().expect("undo audio plan");
        assert_eq!(undo_plan.clips.len(), 1);
        assert!(
            (undo_plan.clips[0].source_start_exact - 0.0).abs() < 1e-9,
            "undo must restore reversed audio source_start_exact"
        );
        let got_undo = mix_impulse_index(&after_undo, &rev_files, 96_000);
        assert!(
            got_undo.abs_diff(unsplit_rev_linked) <= 2,
            "reversed linked undo cut {cut}: impulse shifted to {got_undo} (expected {unsplit_rev_linked})"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
