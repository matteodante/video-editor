#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The mixer's strip graph on generated multichannel files: channel mapping, buses, pre- and post-fader
//! sends, pan, sample-accurate automation, live fader moves, plan updates during playback, and a mix that
//! allocates nothing once it runs.
//!
//! Every file here is written by the test: DC (constant) channels, so each output sample can be checked
//! against the gains that should have touched it.

use editor_core::audio::mixer::pan_gains;
use editor_core::project::Project;
use editor_engine::audio_mixer::{AudioMixer, BLOCK_FRAMES};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Counts (with the `warn_debug` dev feature) every allocator call made inside `assert_no_alloc` on the
/// calling thread. Release test builds have no checker to install.
#[cfg(debug_assertions)]
#[global_allocator]
static ALLOCATIONS: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const RATE: u32 = 48_000;

/// A 16-bit 48 kHz WAV of `channels` channels where channel `k` holds `level(k)` at every frame.
fn write_dc_wav(path: &Path, channels: u16, seconds: f64, level: impl Fn(u16) -> f64) {
    let frames = (f64::from(RATE) * seconds) as usize;
    let data_bytes = (frames * channels as usize * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    let samples: Vec<i16> = (0..channels)
        .map(|k| (level(k) * 32767.0).round() as i16)
        .collect();
    for _ in 0..frames {
        for s in &samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
    }
    fs::write(path, out).unwrap();
}

/// What the decoder makes of `level` written as 16-bit PCM.
fn decoded(level: f64) -> f64 {
    f64::from((level * 32767.0).round() as i16) / 32768.0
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
    let dir = std::env::temp_dir().join(format!("audio_mixer_graph_{tag}_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut files = HashMap::new();
    let eight = dir.join("eight.wav");
    write_dc_wav(&eight, 8, 2.0, |k| 0.02 * f64::from(k + 1));
    files.insert("eight".to_string(), eight);
    let four = dir.join("four.wav");
    write_dc_wav(&four, 4, 2.0, |k| [0.3, 0.2, 0.1, 0.05][k as usize]);
    files.insert("four".to_string(), four);
    let dc = dir.join("dc.wav");
    write_dc_wav(&dc, 2, 2.0, |_| 0.5);
    files.insert("dc".to_string(), dc);
    Media { dir, files }
}

fn project(tracks: &str, items: &str, extra: &str) -> Project {
    Project::parse(&format!(
        r#"{{"schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
            "timeline": {{ "tracks": [{tracks}], "items": [{items}]{extra} }} }}"#
    ))
    .unwrap()
}

fn mixer(p: &Project, m: &Media) -> AudioMixer {
    AudioMixer::new(Arc::new(p.audio().unwrap()), m.files.clone())
}

/// Mixes `[start, start + frames)` in blocks of `block` frames.
fn render(mixer: &mut AudioMixer, start: u64, frames: usize, block: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; frames * 2];
    let mut at = 0;
    while at < frames {
        let n = block.min(frames - at);
        mixer.mix_block(
            start + at as u64,
            &mut out[at * 2..(at + n) * 2],
            1.0,
            false,
        );
        at += n;
    }
    out
}

fn db(v: f64) -> f64 {
    10f64.powf(v / 20.0)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 2e-6
}

#[test]
fn an_eight_channel_recording_maps_through_tracks_buses_and_pans() {
    let m = media("eight");
    let tracks: Vec<String> = (0..8)
        .map(|k| {
            let (pan, bus) = match k {
                0 => (-1.0, "dialogue"),
                1 => (1.0, "dialogue"),
                2..=3 => (0.0, "dialogue"),
                _ => (0.5, "effects"),
            };
            format!(r#"{{"id": "t{k}", "order": {k}, "pan": {pan}, "outputBusId": "{bus}", "volume": -{k}}}"#)
        })
        .chain([r#"{"id": "pair", "order": 8}"#.to_string()])
        .collect();
    let items: Vec<String> = (0..8)
        .map(|k| {
            format!(r#"{{"id": "c{k}", "trackId": "t{k}", "from": 0, "durationInFrames": 60, "type": "audio",
                         "mediaId": "eight", "audioChannelMap": [{k}]}}"#)
        })
        .chain([r#"{"id": "cp", "trackId": "pair", "from": 0, "durationInFrames": 60, "type": "audio",
                    "mediaId": "eight", "audioChannelMap": [6, 7]}"#.to_string()])
        .collect();
    let p = project(
        &tracks.join(","),
        &items.join(","),
        r#", "audioBuses": [{"id": "dialogue", "volume": -3, "outputBusId": "stems"},
                            {"id": "effects", "volume": 0, "outputBusId": "stems", "pan": -0.5},
                            {"id": "stems", "volume": 0}]"#,
    );
    let plan = p.audio().unwrap();
    let mut mixer = mixer(&p, &m);
    let out = render(&mut mixer, 0, BLOCK_FRAMES * 4, BLOCK_FRAMES);
    let meters = mixer.strip_meters().to_vec();

    // Each track holds exactly its channel, after its fader and pan.
    let mut dialogue = [0.0; 2];
    let mut effects = [0.0; 2];
    for k in 0..8u16 {
        let s = plan
            .strips
            .iter()
            .position(|s| s.id == format!("t{k}"))
            .unwrap();
        let v = decoded(0.02 * f64::from(k + 1)) * db(-f64::from(k));
        let (pl, pr) = pan_gains(plan.strips[s].pan);
        assert!(
            close(f64::from(meters[s].peak_l), v * pl),
            "t{k} L {}",
            meters[s].peak_l
        );
        assert!(
            close(f64::from(meters[s].peak_r), v * pr),
            "t{k} R {}",
            meters[s].peak_r
        );
        let bus = if k < 4 { &mut dialogue } else { &mut effects };
        bus[0] += v * pl;
        bus[1] += v * pr;
    }
    let pair = plan.strips.iter().position(|s| s.id == "pair").unwrap();
    assert!(close(f64::from(meters[pair].peak_l), decoded(0.14)));
    assert!(close(f64::from(meters[pair].peak_r), decoded(0.16)));

    let strip = |id: &str| plan.strips.iter().position(|s| s.id == id).unwrap();
    let (dl, dr) = (dialogue[0] * db(-3.0), dialogue[1] * db(-3.0));
    assert!(close(f64::from(meters[strip("dialogue")].peak_l), dl));
    assert!(close(f64::from(meters[strip("dialogue")].peak_r), dr));
    let (fl, fr) = pan_gains(-0.5);
    let (el, er) = (effects[0] * fl, effects[1] * fr);
    assert!(close(f64::from(meters[strip("effects")].peak_l), el));
    assert!(close(f64::from(meters[strip("effects")].peak_r), er));
    assert!(close(f64::from(meters[strip("stems")].peak_l), dl + el));

    let last = out.len() - 2;
    assert!(
        close(f64::from(out[last]), dl + el + decoded(0.14)),
        "master L {}",
        out[last]
    );
    assert!(
        close(f64::from(out[last + 1]), dr + er + decoded(0.16)),
        "master R"
    );
}

#[test]
fn automation_is_sample_accurate_and_the_same_for_any_block_size() {
    let m = media("auto");
    let p = project(
        r#"{"id": "a", "order": 0, "automation": {
              "volume": [{"frame": 0, "value": -20, "easing": "linear"}, {"frame": 10, "value": 0, "easing": "linear"}],
              "pan": [{"frame": 5, "value": -1, "easing": "linear"}, {"frame": 15, "value": 1, "easing": "linear"}]}}"#,
        r#"{"id": "c", "trackId": "a", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "dc"}"#,
        "",
    );
    let frames = 30_000;
    let reference = render(&mut mixer(&p, &m), 0, frames, BLOCK_FRAMES);
    for block in [1, 333, 1600, 4800] {
        let other = render(&mut mixer(&p, &m), 0, frames, block);
        let worst = reference
            .iter()
            .zip(&other)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(worst < 1e-6, "block {block}: off by {worst}");
    }
    let q = decoded(0.5);
    for s in [480usize, 4_000, 8_001, 15_999, 16_000, 20_001, 29_999] {
        let frame = s as f64 * 30.0 / 48_000.0;
        let volume = if frame < 10.0 {
            -20.0 + 2.0 * frame
        } else {
            0.0
        };
        let pan = (-1.0 + 0.2 * (frame - 5.0)).clamp(-1.0, 1.0);
        let (pl, pr) = pan_gains(pan);
        let g = db(volume);
        assert!(close(f64::from(reference[s * 2]), q * g * pl), "L at {s}");
        assert!(
            close(f64::from(reference[s * 2 + 1]), q * g * pr),
            "R at {s}"
        );
    }
    // The meters report the fader and pan the lanes played at the block's last sample.
    let mut m2 = mixer(&p, &m);
    render(&mut m2, 0, 12_000, 4_000);
    let frame = 11_999.0 * 30.0 / 48_000.0;
    let meter = m2.strip_meters()[0];
    assert!(
        (meter.volume_db - (-20.0 + 2.0 * frame)).abs() < 1e-9,
        "{meter:?}"
    );
    assert!(
        (meter.pan - (-1.0 + 0.2 * (frame - 5.0))).abs() < 1e-9,
        "{meter:?}"
    );
}

#[test]
fn pre_fader_sends_ignore_the_fader_and_post_fader_sends_follow_it() {
    let m = media("sends");
    let at = |volume: f64| {
        let p = project(
            &format!(
                r#"{{"id": "src", "order": 0, "volume": {volume}, "outputBusId": "dry",
                    "sends": [{{"busId": "pre", "levelDb": -6, "preFader": true}}, {{"busId": "post", "levelDb": 0}}]}}"#
            ),
            r#"{"id": "c", "trackId": "src", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "dc"}"#,
            r#", "audioBuses": [{"id": "dry"}, {"id": "pre"}, {"id": "post"}]"#,
        );
        let plan = p.audio().unwrap();
        let mut mixer = mixer(&p, &m);
        render(&mut mixer, 0, BLOCK_FRAMES * 2, BLOCK_FRAMES);
        let peak = |id: &str| {
            let s = plan.strips.iter().position(|s| s.id == id).unwrap();
            f64::from(mixer.strip_meters()[s].peak_l)
        };
        (peak("pre"), peak("post"), peak("dry"))
    };
    let q = decoded(0.5);
    let (pre, post, dry) = at(-12.0);
    assert!(close(pre, q * db(-6.0)), "pre {pre}");
    assert!(close(post, q * db(-12.0)), "post {post}");
    assert!(close(dry, q * db(-12.0)));
    let (pre2, post2, _) = at(-24.0);
    assert!(
        close(pre2, pre),
        "the pre-fader send does not move with the fader"
    );
    assert!(close(post2, q * db(-24.0)));
}

#[test]
fn a_muted_bus_silences_what_it_receives_and_a_soloed_track_silences_the_others() {
    let m = media("mute");
    let p = project(
        r#"{"id": "a", "order": 0, "outputBusId": "b"}, {"id": "c", "order": 1, "solo": true}"#,
        r#"{"id": "x", "trackId": "a", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "four", "audioChannelMap": [0]},
           {"id": "y", "trackId": "c", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "four", "audioChannelMap": [3]}"#,
        r#", "audioBuses": [{"id": "b", "muted": true}]"#,
    );
    let out = render(&mut mixer(&p, &m), 0, BLOCK_FRAMES * 2, BLOCK_FRAMES);
    assert!(
        close(f64::from(out[out.len() - 2]), decoded(0.05)),
        "only the soloed track"
    );
}

#[test]
fn the_track_fader_reaches_clips_with_volume_keyframes() {
    let m = media("keyed");
    let p = project(
        r#"{"id": "a", "order": 0, "volume": -6}"#,
        r#"{"id": "c", "trackId": "a", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "dc"}"#,
        r#", "keyframes": [{"itemId": "c", "lanes": [{"property": "volume", "keyframes": [
              {"id": "k", "frame": 0, "value": -3, "easing": "linear"}]}]}]"#,
    );
    let out = render(&mut mixer(&p, &m), 0, BLOCK_FRAMES * 2, BLOCK_FRAMES);
    assert!(close(
        f64::from(out[out.len() - 2]),
        decoded(0.5) * db(-9.0)
    ));
}

#[test]
fn a_fader_change_mid_playback_neither_ramps_nor_restarts_and_a_live_move_hands_over_cleanly() {
    let m = media("update");
    let at = |volume: f64| {
        project(
            &format!(r#"{{"id": "a", "order": 0, "volume": {volume}}}"#),
            r#"{"id": "c", "trackId": "a", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "dc", "speed": 0.5}"#,
            "",
        )
    };
    let q = decoded(0.5);
    let mut mx = mixer(&at(0.0), &m);
    render(&mut mx, 0, BLOCK_FRAMES * 8, BLOCK_FRAMES);
    mx.update(Arc::new(at(-6.0).audio().unwrap()), m.files.clone());
    let next = render(&mut mx, BLOCK_FRAMES as u64 * 8, BLOCK_FRAMES, BLOCK_FRAMES);
    // No ramp from silence: the first sample after the update already plays at the new level.
    assert!(
        (f64::from(next[0]) - q * db(-6.0)).abs() < 0.02,
        "first sample {}",
        next[0]
    );

    // A live move to -20 dB, then the release and the plan that commits -20 dB: no jump back to -6 dB.
    let mut pos = BLOCK_FRAMES as u64 * 9;
    mx.set_live("a", Some(-20.0), None);
    let moving = render(&mut mx, pos, 4_800, BLOCK_FRAMES);
    pos += 4_800;
    assert!((f64::from(moving[moving.len() - 2]) - q * db(-20.0)).abs() < 0.01);
    mx.release_live("a");
    let held = render(&mut mx, pos, 2_400, BLOCK_FRAMES);
    pos += 2_400;
    mx.update(Arc::new(at(-20.0).audio().unwrap()), m.files.clone());
    let after = render(&mut mx, pos, 4_800, BLOCK_FRAMES);
    for (i, v) in held.iter().chain(&after).enumerate().step_by(2) {
        assert!(
            (f64::from(*v) - q * db(-20.0)).abs() < 0.01,
            "sample {i} left -20 dB: {v}"
        );
    }
}

#[cfg(debug_assertions)]
#[test]
fn mixing_allocates_nothing_once_the_decoders_are_open() {
    // Negative control: the checker sees an allocation made inside the scope.
    assert_no_alloc::reset_violation_count();
    let boxed = assert_no_alloc::assert_no_alloc(|| std::hint::black_box(vec![1u8; 64]));
    assert!(
        assert_no_alloc::violation_count() > 0,
        "the allocation checker is not installed"
    );
    drop(boxed);

    let m = media("alloc");
    let tracks: Vec<String> = (0..6)
        .map(|k| format!(r#"{{"id": "t{k}", "order": {k}, "outputBusId": "b{}", "sends": [{{"busId": "fx", "levelDb": -10}}],
                            "automation": {{"volume": [{{"frame": 0, "value": -10, "easing": "linear"}}, {{"frame": 50, "value": 0, "easing": "linear"}}]}}}}"#, k % 2))
        .collect();
    let items: Vec<String> = (0..6)
        .map(|k| format!(r#"{{"id": "c{k}", "trackId": "t{k}", "from": 0, "durationInFrames": 60, "type": "audio",
                             "mediaId": "eight", "audioChannelMap": [{k}], "speed": {},
                             "audioEqLowCutEnabled": {}, "audioEqLowCutFrequencyHz": 100,
                             "audioDucking": {{"enabled": {}, "triggerTrackIds": ["t0"]}}}}"#, match k { 3 => 0.5, 4 => 1.7, _ => 1.0 }, k % 2 == 0, k == 5))
        .collect();
    let p = project(
        &tracks.join(","),
        &items.join(","),
        r#", "audioBuses": [{"id": "b0", "outputBusId": "fx"}, {"id": "b1"}, {"id": "fx", "pan": 0.2}],
            "busAudioEq": {"enabled": true, "highCutEnabled": true, "highCutFrequencyHz": 8000}"#,
    );
    // Configured as the playback worker is: decoders open on the opener thread and playback holds
    // until clips under the playhead are ready.
    let mut mx = mixer(&p, &m);
    mx.enable_open_ahead();
    assert!(
        mx.wait_ready_at(0, BLOCK_FRAMES, Duration::from_secs(5)),
        "initial decoders arrived from opener"
    );
    let mut out = vec![0.0_f32; BLOCK_FRAMES * 2];
    for b in 0..8 {
        mx.mix_block((b * BLOCK_FRAMES) as u64, &mut out, 1.0, false);
    }
    assert_eq!(
        mx.inline_opens(),
        0,
        "no inline opens when opener is active"
    );
    mx.set_live("t3", Some(-4.0), Some(0.3));
    assert_no_alloc::reset_violation_count();
    for b in 8..120 {
        assert_no_alloc::assert_no_alloc(|| {
            mx.mix_block((b * BLOCK_FRAMES) as u64, &mut out, 1.0, false);
        });
    }
    assert_eq!(
        assert_no_alloc::violation_count(),
        0,
        "allocations while mixing"
    );
    // The odd tracks skip the low cut, so their DC reaches the master.
    assert!(out.iter().any(|v| v.abs() > 0.01), "the mix is not silent");
}

#[test]
fn open_ahead_opens_the_next_clip_off_the_mixing_thread() {
    let m = media("ahead");
    let p = project(
        r#"{"id": "a", "order": 0}, {"id": "b", "order": 1}"#,
        r#"{"id": "c0", "trackId": "a", "from": 0, "durationInFrames": 30, "type": "audio", "mediaId": "dc"},
           {"id": "c1", "trackId": "b", "from": 45, "durationInFrames": 30, "type": "audio", "mediaId": "four",
            "audioChannelMap": [0]}"#,
        "",
    );
    // Mixed at a few times real time, as a worker that runs ahead of the device would.
    let play = |ahead: bool| {
        let mut mixer = mixer(&p, &m);
        if ahead {
            mixer.enable_open_ahead();
            assert!(
                mixer.wait_ready_at(0, BLOCK_FRAMES, Duration::from_secs(5)),
                "clip under playhead opened off-thread"
            );
        }
        let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
        let mut at = 0_u64;
        let mut late_peak = 0.0_f32;
        while at < 48_000 * 2 {
            mixer.mix_block(at, &mut block, 1.0, false);
            if at >= 72_000 + 4_800 {
                late_peak = late_peak.max(block.iter().fold(0.0_f32, |a, s| a.max(s.abs())));
            }
            at += BLOCK_FRAMES as u64;
            std::thread::sleep(Duration::from_millis(3));
        }
        (mixer.inline_opens(), late_peak)
    };
    let (inline, peak) = play(true);
    assert_eq!(
        inline, 0,
        "neither the initial clip nor the upcoming clip opens on the mixing thread"
    );
    let quarter = decoded(0.3) as f32 * pan_gains(0.0).0 as f32;
    assert!(
        (peak - quarter).abs() < 1e-3,
        "the second clip plays: {peak}"
    );
    assert_eq!(play(false).0, 2, "without open-ahead both open inline");
}

#[test]
fn decoders_opened_ahead_for_clips_never_reached_age_out_instead_of_evicting_playing_ones() {
    let m = media("aging");
    // 30 short clips on one track, each starting 1 s after the last, then two overlapping clips at 40 s.
    let mut items: Vec<String> = (0..30)
        .map(|k| {
            format!(
                r#"{{"id": "s{k}", "trackId": "a", "from": {}, "durationInFrames": 3, "type": "audio", "mediaId": "dc"}}"#,
                k * 30 + 15
            )
        })
        .collect();
    items.push(r#"{"id": "x", "trackId": "b", "from": 1200, "durationInFrames": 60, "type": "audio", "mediaId": "dc"}"#.into());
    items.push(r#"{"id": "y", "trackId": "c", "from": 1200, "durationInFrames": 60, "type": "audio", "mediaId": "four"}"#.into());
    let p = project(
        r#"{"id": "a", "order": 0}, {"id": "b", "order": 1}, {"id": "c", "order": 2}"#,
        &items.join(","),
        "",
    );
    let mut mixer = mixer(&p, &m);
    mixer.enable_open_ahead();
    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    // Approach each short clip without reaching it (jump past it: a seek, which plays nothing of it),
    // letting the opener deliver its decoder.
    for k in 0..30_u64 {
        let before = (k * 30 + 15) * 1_600 - 24_000;
        mixer.seek(before);
        mixer.mix_block(before, &mut block, 1.0, false);
        std::thread::sleep(Duration::from_millis(60));
        mixer.mix_block(before + BLOCK_FRAMES as u64, &mut block, 1.0, false);
    }
    let start = 1_200 * 1_600;
    mixer.seek(start);
    assert!(
        mixer.wait_ready_at(start, BLOCK_FRAMES, Duration::from_secs(5)),
        "clips x and y opened off-thread"
    );
    mixer.mix_block(start, &mut block, 1.0, false);
    let reqs_after_first = mixer.opens_requested();
    for b in 1..10_u64 {
        mixer.mix_block(start + b * BLOCK_FRAMES as u64, &mut block, 1.0, false);
    }
    assert_eq!(mixer.inline_opens(), 0, "no inline opens");
    assert_eq!(
        mixer.opens_requested(),
        reqs_after_first,
        "the playing clips keep their decoders without re-opening"
    );
    assert!(
        block.iter().any(|v| v.abs() > 0.01),
        "the playing clips produce audio"
    );
}

#[test]
fn seeking_again_and_again_before_a_cut_asks_for_each_decoder_once() {
    let m = media("reseek");
    // Sixteen clips starting together at 1.5 s; the play head is parked 1 s before them and seeked
    // there over and over, faster than files open (a scrub held near a cut).
    let tracks: Vec<String> = (0..16)
        .map(|k| format!(r#"{{"id": "t{k}", "order": {k}}}"#))
        .collect();
    let items: Vec<String> = (0..16)
        .map(|k| format!(r#"{{"id": "c{k}", "trackId": "t{k}", "from": 45, "durationInFrames": 30, "type": "audio", "mediaId": "dc"}}"#))
        .collect();
    let p = project(&tracks.join(","), &items.join(","), "");
    let mut mixer = mixer(&p, &m);
    mixer.enable_open_ahead();
    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    for _ in 0..200 {
        mixer.seek(24_000);
        mixer.mix_block(24_000, &mut block, 1.0, false);
    }
    assert_eq!(mixer.opens_requested(), 16, "one request per upcoming clip");
    // They arrive, and playback reaches the cut without opening a file itself.
    assert!(
        mixer.wait_ready_at(72_000, BLOCK_FRAMES, Duration::from_secs(5)),
        "all 16 clips arrived from opener"
    );
    let mut at = 24_000_u64;
    while at < 72_000 + 4_800 {
        mixer.mix_block(at, &mut block, 1.0, false);
        at += BLOCK_FRAMES as u64;
    }
    assert_eq!(mixer.inline_opens(), 0);
    assert_eq!(mixer.opens_requested(), 16);
}

#[test]
fn opener_prevents_inline_opens_on_play_seek_and_mid_play_edits_and_offloads_closes() {
    let m = media("no_inline");
    let make_project = |c2_media: &str, c2_map: &str| {
        project(
            r#"{"id": "t0", "order": 0}, {"id": "t1", "order": 1}"#,
            &format!(
                r#"{{"id": "c0", "trackId": "t0", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "dc"}},
                   {{"id": "c1", "trackId": "t1", "from": 0, "durationInFrames": 60, "type": "audio", "mediaId": "four", "audioChannelMap": [0]}},
                   {{"id": "c2", "trackId": "t0", "from": 300, "durationInFrames": 60, "type": "audio", "mediaId": "{c2_media}"{c2_map}}}"#
            ),
            "",
        )
    };

    let p0 = make_project("four", r#", "audioChannelMap": [0]"#);
    let mut mx = mixer(&p0, &m);
    mx.enable_open_ahead();

    // 1. Play from 0 with two clips already under the playhead: never opens inline.
    mx.seek(0);
    assert!(mx.wait_ready_at(0, BLOCK_FRAMES, Duration::from_secs(5)));
    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    mx.mix_block(0, &mut block, 1.0, false);
    assert_eq!(mx.inline_opens(), 0, "play start must not open inline");
    let expected_start = decoded(0.5) + decoded(0.3);
    assert!(
        close(f64::from(block[block.len() - 2]), expected_start),
        "both initial clips decoded cleanly: {}",
        block[block.len() - 2]
    );

    // 2. Seek into the middle of an uncached clip at 10 s (frame 300 = sample 480_000):
    //    no inline open even if mix_block runs before wait, and real audio once ready.
    let seek_pos = 300 * 1_600 + 2_048;
    mx.seek(seek_pos);
    mx.mix_block(seek_pos, &mut block, 1.0, false);
    assert_eq!(
        mx.inline_opens(),
        0,
        "seek must never open decoders inline on the mix thread"
    );
    assert!(mx.wait_ready_at(seek_pos, BLOCK_FRAMES, Duration::from_secs(5)));
    mx.mix_block(seek_pos + BLOCK_FRAMES as u64, &mut block, 1.0, false);
    assert_eq!(mx.inline_opens(), 0);
    assert!(
        close(f64::from(block[block.len() - 2]), decoded(0.3)),
        "c2 channel 0 plays after seek: {}",
        block[block.len() - 2]
    );

    // 3. Mid-play channel map edit on c2 ([0] -> [1]): retires old decoder through the opener,
    //    never opens the replacement inline, and plays channel 1 once the opener delivers it.
    let closes_before_map = mx.closes_offloaded();
    let p1 = make_project("four", r#", "audioChannelMap": [1]"#);
    mx.update(Arc::new(p1.audio().unwrap()), m.files.clone());
    assert!(
        mx.closes_offloaded() > closes_before_map,
        "retired decoder on channel map edit must close on the opener thread"
    );
    let edit_pos = seek_pos + 2 * BLOCK_FRAMES as u64;
    mx.prepare_at(edit_pos);
    mx.mix_block(edit_pos, &mut block, 1.0, false);
    assert_eq!(
        mx.inline_opens(),
        0,
        "channel map edit mid-play must not open inline"
    );
    assert!(mx.wait_ready_at(edit_pos, BLOCK_FRAMES, Duration::from_secs(5)));
    mx.mix_block(edit_pos + BLOCK_FRAMES as u64, &mut block, 1.0, false);
    assert_eq!(mx.inline_opens(), 0);
    assert!(
        close(f64::from(block[block.len() - 2]), decoded(0.2)),
        "c2 channel 1 plays after edit: {}",
        block[block.len() - 2]
    );

    // 4. Mid-play file/media edit on c2 (four -> dc): retires old decoder through opener,
    //    never opens inline, and plays the new file once delivered.
    let closes_before_file = mx.closes_offloaded();
    let p2 = make_project("dc", "");
    mx.update(Arc::new(p2.audio().unwrap()), m.files.clone());
    assert!(
        mx.closes_offloaded() > closes_before_file,
        "retired decoder on file edit must close on the opener thread"
    );
    let file_pos = edit_pos + 2 * BLOCK_FRAMES as u64;
    mx.prepare_at(file_pos);
    mx.mix_block(file_pos, &mut block, 1.0, false);
    assert_eq!(
        mx.inline_opens(),
        0,
        "file edit mid-play must not open inline"
    );
    assert!(mx.wait_ready_at(file_pos, BLOCK_FRAMES, Duration::from_secs(5)));
    mx.mix_block(file_pos + BLOCK_FRAMES as u64, &mut block, 1.0, false);
    assert_eq!(mx.inline_opens(), 0);
    assert!(
        close(f64::from(block[block.len() - 2]), decoded(0.5)),
        "c2 new file plays after edit: {}",
        block[block.len() - 2]
    );
}
