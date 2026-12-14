use super::recovery::{
    AudioOutputState, BackoffConfig, BuiltStream, LiveStream, PlayableStream, RecoveryEvent,
    activate_stream,
};
use super::*;
use crate::audio_ring::{RingConsumer, RingProducer, frame_ring};
use editor_core::time::Rate;
use std::sync::atomic::AtomicUsize;

fn push_sine_frames(
    prod: &mut RingProducer,
    epoch: u64,
    start_sample: u64,
    count: usize,
    freq: f64,
) {
    let frames: Vec<RingFrame> = (0..count)
        .map(|i| {
            let s = start_sample + i as u64;
            let phase = 2.0 * std::f64::consts::PI * freq * (s as f64) / (AUDIO_MIX_RATE as f64);
            let l = phase.sin() as f32;
            let r = (phase * 0.5).cos() as f32;
            RingFrame {
                epoch,
                next_sample: s + 1,
                l,
                r,
            }
        })
        .collect();
    assert_eq!(prod.push_slice(&frames), count);
}

#[test]
fn resampler_44100_96000_mono_and_surround_preserve_phase_and_clock() {
    let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
    let clock = Arc::new(AudioClock::new(30.0));
    clock.playing.store(true, Ordering::Release);
    let mut resampler = FallbackResampler::new(44_100, 2);
    push_sine_frames(&mut prod, 0, 0, 3_000, 440.0);

    let mut prev_l: Option<f32> = None;
    for _ in 0..4 {
        let mut out = vec![0.0_f32; 512 * 2];
        consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
        assert_eq!(clock.underruns.load(Ordering::Relaxed), 0);
        if let Some(pl) = prev_l {
            assert!(
                (out[0] - pl).abs() < 0.08,
                "callback boundary discontinuity: {pl} -> {}",
                out[0]
            );
        }
        prev_l = Some(out[511 * 2]);
    }
    assert_eq!(clock.telemetry().sample_position, 2229);

    let (mut prod96, mut cons96) = frame_ring(RING_CAPACITY_FRAMES);
    let clock96 = Arc::new(AudioClock::new(30.0));
    clock96.playing.store(true, Ordering::Release);
    let mut resampler96 = FallbackResampler::new(96_000, 2);
    push_sine_frames(&mut prod96, 0, 0, 1_024, 440.0);
    let mut out96 = vec![0.0_f32; 1024 * 2];
    consume_resampled(&mut cons96, &clock96, &mut resampler96, &mut out96);
    assert_eq!(clock96.underruns.load(Ordering::Relaxed), 0);
    assert_eq!(clock96.telemetry().sample_position, 512);

    let (mut prod_ch, mut cons_ch) = frame_ring(RING_CAPACITY_FRAMES);
    let clock_ch = Arc::new(AudioClock::new(30.0));
    clock_ch.playing.store(true, Ordering::Release);
    prod_ch.push_slice(&[
        RingFrame {
            epoch: 0,
            next_sample: 1,
            l: 0.4,
            r: -0.2,
        },
        RingFrame {
            epoch: 0,
            next_sample: 2,
            l: 0.8,
            r: 0.2,
        },
    ]);
    let mut mono_resampler = FallbackResampler::new(48_000, 1);
    let mut mono_out = vec![99.0_f32; 4];
    consume_resampled(&mut cons_ch, &clock_ch, &mut mono_resampler, &mut mono_out);
    assert!((mono_out[0] - 0.1).abs() < 1e-6);
    assert!((mono_out[1] - 0.5).abs() < 1e-6);
    assert_eq!(mono_out[2], 0.0, "short read tail must be zero-filled");
    assert_eq!(mono_out[3], 0.0);
    assert_eq!(clock_ch.underruns.load(Ordering::Relaxed), 1);

    let (mut prod_4ch, mut cons_4ch) = frame_ring(RING_CAPACITY_FRAMES);
    let clock_4ch = Arc::new(AudioClock::new(30.0));
    clock_4ch.playing.store(true, Ordering::Release);
    prod_4ch.push_slice(&[
        RingFrame {
            epoch: 0,
            next_sample: 1,
            l: 0.3,
            r: -0.7,
        },
        RingFrame {
            epoch: 0,
            next_sample: 2,
            l: 0.5,
            r: -0.1,
        },
        RingFrame {
            epoch: 0,
            next_sample: 3,
            l: 0.0,
            r: 0.0,
        },
    ]);
    let mut resampler_4ch = FallbackResampler::new(48_000, 4);
    let mut out_4ch = vec![99.0_f32; 2 * 4];
    consume_resampled(&mut cons_4ch, &clock_4ch, &mut resampler_4ch, &mut out_4ch);
    assert!((out_4ch[0] - 0.3).abs() < 1e-6);
    assert!((out_4ch[1] + 0.7).abs() < 1e-6);
    assert_eq!(out_4ch[2], 0.0);
    assert_eq!(out_4ch[3], 0.0);
    assert!((out_4ch[4] - 0.5).abs() < 1e-6);
    assert!((out_4ch[5] + 0.1).abs() < 1e-6);
    assert_eq!(out_4ch[6], 0.0);
    assert_eq!(out_4ch[7], 0.0);
}

/// The test binary's allocator: counts (with the `warn_debug` dev feature) every allocator call made
/// inside `assert_no_alloc` on the calling thread. Release test builds have no checker to install.
#[cfg(debug_assertions)]
#[global_allocator]
static ALLOCATIONS: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

#[cfg(debug_assertions)]
#[test]
fn the_device_callbacks_never_call_the_allocator() {
    assert_no_alloc::reset_violation_count();
    let boxed = assert_no_alloc::assert_no_alloc(|| std::hint::black_box(vec![1u8; 64]));
    assert!(
        assert_no_alloc::violation_count() > 0,
        "the allocation checker is not installed"
    );
    drop(boxed);

    let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
    let clock = Arc::new(AudioClock::new(30.0));
    clock.playing.store(true, Ordering::Release);
    let mut out = vec![0.0_f32; 512 * 2];
    let (mut prod_rs, mut cons_rs) = frame_ring(RING_CAPACITY_FRAMES);
    let clock_rs = Arc::new(AudioClock::new(30.0));
    clock_rs.playing.store(true, Ordering::Release);
    let mut resampler = FallbackResampler::new(44_100, 6);
    let mut out_rs = vec![0.0_f32; 470 * 6];

    assert_no_alloc::reset_violation_count();
    push_sine_frames(&mut prod, 0, 0, 1_024, 440.0);
    push_sine_frames(&mut prod_rs, 0, 0, 1_024, 440.0);
    let before = assert_no_alloc::violation_count();
    device_callback_48k_stereo(&mut cons, &clock, &mut out);
    device_callback_resampled(&mut cons_rs, &clock_rs, &mut resampler, &mut out_rs);
    assert_eq!(assert_no_alloc::violation_count(), before);

    let epoch = clock.set_sample_position_and_bump_epoch(96_000);
    let epoch_rs = clock_rs.set_sample_position_and_bump_epoch(96_000);
    push_sine_frames(&mut prod, epoch, 96_000, 700, 440.0);
    push_sine_frames(&mut prod_rs, epoch_rs, 96_000, 700, 440.0);
    let before = assert_no_alloc::violation_count();
    for _ in 0..3 {
        device_callback_48k_stereo(&mut cons, &clock, &mut out);
        device_callback_resampled(&mut cons_rs, &clock_rs, &mut resampler, &mut out_rs);
    }
    clock.playing.store(false, Ordering::Release);
    clock_rs.playing.store(false, Ordering::Release);
    device_callback_48k_stereo(&mut cons, &clock, &mut out);
    device_callback_resampled(&mut cons_rs, &clock_rs, &mut resampler, &mut out_rs);
    assert_eq!(
        assert_no_alloc::violation_count(),
        before,
        "a device callback called the allocator"
    );
    assert!(
        clock.underruns.load(Ordering::Relaxed) > 0,
        "the underrun path did not run"
    );
    assert!(clock_rs.underruns.load(Ordering::Relaxed) > 0);
}

#[test]
fn flush_epoch_discards_only_pre_seek_frames_and_keeps_post_seek_blocks() {
    let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
    let clock = Arc::new(AudioClock::new(30.0));
    clock.playing.store(true, Ordering::Release);

    let stale: Vec<RingFrame> = (0..256)
        .map(|i| RingFrame {
            epoch: 0,
            next_sample: i + 1,
            l: -1.0,
            r: -1.0,
        })
        .collect();
    prod.push_slice(&stale);

    let new_epoch = clock.set_sample_position_and_bump_epoch(48_000);
    let post_seek: Vec<RingFrame> = (0..512)
        .map(|i| RingFrame {
            epoch: new_epoch,
            next_sample: 48_000 + i + 1,
            l: 0.25,
            r: 0.75,
        })
        .collect();
    prod.push_slice(&post_seek);

    let mut out = vec![0.0_f32; 512 * 2];
    consume_48k_stereo(&mut cons, &clock, &mut out);
    assert_eq!(clock.underruns.load(Ordering::Relaxed), 0);
    assert!((out[0] - 0.25).abs() < 1e-6);
    assert!((out[1] - 0.75).abs() < 1e-6);
    assert!((out[511 * 2] - 0.25).abs() < 1e-6);
    assert_eq!(clock.telemetry().sample_position, 48_512);
}

fn frames(epoch: u64, from: u64, n: u64) -> Vec<RingFrame> {
    (0..n)
        .map(|i| RingFrame {
            epoch,
            next_sample: from + i + 1,
            l: 0.1,
            r: 0.1,
        })
        .collect()
}

#[test]
fn only_a_ring_that_runs_dry_in_the_middle_of_a_span_counts_as_an_underrun() {
    let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
    let clock = Arc::new(AudioClock::new(30.0));
    clock.playing.store(true, Ordering::Release);
    let underruns = || clock.underruns.load(Ordering::Relaxed);
    let mut out = vec![0.0_f32; 512 * 2];
    let e1 = clock.set_sample_position_and_bump_epoch(0);

    consume_48k_stereo(&mut cons, &clock, &mut out);
    assert_eq!(underruns(), 0, "waiting for the first frames");

    prod.push_slice(&frames(e1, 0, 256));
    prod.push_slice(&frames(e1 + 1, 48_000, 512));
    consume_48k_stereo(&mut cons, &clock, &mut out);
    assert_eq!(underruns(), 0, "a span boundary inside the buffer");
    assert_eq!(out[255 * 2], 0.1);
    assert_eq!(out[256 * 2], 0.0);

    let e2 = clock.set_sample_position_and_bump_epoch(48_000);
    assert_eq!(e2, e1 + 1);
    consume_48k_stereo(&mut cons, &clock, &mut out);
    assert_eq!(underruns(), 0);
    consume_48k_stereo(&mut cons, &clock, &mut out);
    assert_eq!(underruns(), 1, "the ring ran dry while playing");

    prod.push_slice(&frames(e2, 48_512, 100));
    clock.span_end_epoch.store(e2, Ordering::Release);
    consume_48k_stereo(&mut cons, &clock, &mut out);
    consume_48k_stereo(&mut cons, &clock, &mut out);
    assert_eq!(underruns(), 1, "the span ended");
}

#[test]
fn the_resampling_callback_counts_underruns_the_same_way() {
    let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
    let clock = Arc::new(AudioClock::new(30.0));
    clock.playing.store(true, Ordering::Release);
    let underruns = || clock.underruns.load(Ordering::Relaxed);
    let mut resampler = FallbackResampler::new(44_100, 2);
    let mut out = vec![0.0_f32; 441 * 2];
    let e1 = clock.set_sample_position_and_bump_epoch(0);

    consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
    assert_eq!(underruns(), 0, "waiting for the first frames");

    prod.push_slice(&frames(e1, 0, 2_000));
    for _ in 0..3 {
        consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
    }
    assert_eq!(underruns(), 0);
    for _ in 0..3 {
        consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
    }
    assert!(underruns() >= 1, "the ring ran dry while playing");

    let before = underruns();
    let e2 = clock.set_sample_position_and_bump_epoch(96_000);
    prod.push_slice(&frames(e2, 96_000, 700));
    clock.span_end_epoch.store(e2, Ordering::Release);
    for _ in 0..4 {
        consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
    }
    assert_eq!(underruns(), before, "the span ended");
}

#[test]
fn pdc_presentation_sample_subtracts_latency_and_clamps_cleanly() {
    assert_eq!(pdc_presentation_sample(0, 256, 0), 0);
    assert_eq!(pdc_presentation_sample(100, 256, 0), 0);
    assert_eq!(pdc_presentation_sample(256, 256, 0), 0);
    assert_eq!(pdc_presentation_sample(512, 256, 0), 256);
    assert_eq!(pdc_presentation_sample(48_100, 256, 48_000), 48_000);
    assert_eq!(pdc_presentation_sample(48_512, 256, 48_000), 48_256);
}

#[test]
fn headless_playback_compensates_audio_clock_for_mixer_pdc_latency() {
    use editor_core::audio::mixer::{MixStrip, StripKind};
    use editor_core::audio_dsp::ChannelStripDsp;

    let mut dsp = ChannelStripDsp::default();
    dsp.voice_isolation.enabled = true;
    dsp.voice_isolation.amount = 1.0;

    let plan = AudioPlan {
        fps: 30.0,
        rate: Rate::new(30, 1),
        duration_in_frames: 30,
        master_db: 0.0,
        bus_audio_eq: None,
        clips: Vec::new(),
        transitions: Vec::new(),
        strips: vec![MixStrip {
            id: "track-vi".into(),
            kind: StripKind::Track,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            output: None,
            sends: Vec::new(),
            volume_lane: Vec::new(),
            pan_lane: Vec::new(),
            dsp,
            sidechain_source: None,
            plugins: Vec::new(),
        }],
    };

    let output = AudioOutput::spawn_headless(Arc::new(plan), HashMap::new());
    let deadline = Instant::now() + Duration::from_secs(2);
    while output.clock().pdc_latency_samples() != 256 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(output.clock().pdc_latency_samples(), 256);

    output.play_span(&Span {
        from: 0,
        end: Some(1),
        rate: (1, 1),
        repeat: None,
    });
    let play_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < play_deadline {
        let t = output.telemetry();
        if !t.playing && t.sample_position >= 1_600 {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let tel = output.telemetry();
    assert_eq!(tel.sample_position, 1_600);
}

struct FakeStream {
    play_result: Result<(), String>,
    dropped: Arc<AtomicBool>,
}

impl PlayableStream for FakeStream {
    fn start(&self) -> Result<(), String> {
        self.play_result.clone()
    }
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

struct FakeStreamHandle {
    disconnected: Arc<AtomicBool>,
    dropped: Arc<AtomicBool>,
    cons: Mutex<RingConsumer>,
}

impl FakeStreamHandle {
    fn drain_frames(&self) -> usize {
        let mut cons = self.cons.lock().unwrap_or_else(|e| e.into_inner());
        let mut count = 0;
        while cons.try_pop().is_some() {
            count += 1;
        }
        count
    }
}

fn make_built_fake_stream(
    play_result: Result<(), String>,
) -> (BuiltStream<FakeStream>, Arc<FakeStreamHandle>) {
    let (prod, cons) = frame_ring(RING_CAPACITY_FRAMES);
    let disconnected = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let handle = Arc::new(FakeStreamHandle {
        disconnected: Arc::clone(&disconnected),
        dropped: Arc::clone(&dropped),
        cons: Mutex::new(cons),
    });
    let built = BuiltStream {
        stream: FakeStream {
            play_result,
            dropped,
        },
        prod,
        disconnected,
        rate: AUDIO_MIX_RATE,
        channels: 2,
    };
    (built, handle)
}

fn empty_plan(duration_in_frames: i64) -> Arc<AudioPlan> {
    Arc::new(AudioPlan {
        fps: 30.0,
        rate: Rate::new(30, 1),
        duration_in_frames,
        master_db: 0.0,
        bus_audio_eq: None,
        clips: Vec::new(),
        transitions: Vec::new(),
        strips: Vec::new(),
    })
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    pred()
}

#[test]
fn backoff_progresses_and_caps_at_two_seconds() {
    let cfg = BackoffConfig::default();
    assert_eq!(cfg.initial, Duration::from_millis(250));
    assert_eq!(cfg.max, Duration::from_millis(2_000));

    let clock = Arc::new(AudioClock::new(30.0));
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_cb = Arc::clone(&attempts);
    let mut opener = move |_c: &Arc<AudioClock>| -> Result<LiveStream<FakeStream>, String> {
        attempts_cb.fetch_add(1, Ordering::Relaxed);
        Err("no audio device".into())
    };

    let t0 = Instant::now();
    let mut state = AudioOutputState::initialize(false, &clock, &mut opener, cfg, t0);
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    assert!(matches!(
        state,
        AudioOutputState::DeviceLost {
            backoff,
            next_retry_at
        } if backoff == Duration::from_millis(250)
            && next_retry_at == t0 + Duration::from_millis(250)
    ));

    assert_eq!(
        state.poll_recovery(&clock, &mut opener, cfg, t0 + Duration::from_millis(249)),
        RecoveryEvent::Unchanged
    );
    assert_eq!(attempts.load(Ordering::Relaxed), 1);

    let expected = [
        Duration::from_millis(500),
        Duration::from_millis(1_000),
        Duration::from_millis(2_000),
        Duration::from_millis(2_000),
    ];
    let mut cursor = t0 + Duration::from_millis(250);
    for (idx, exp) in expected.iter().enumerate() {
        assert_eq!(
            state.poll_recovery(&clock, &mut opener, cfg, cursor),
            RecoveryEvent::Unchanged
        );
        assert_eq!(attempts.load(Ordering::Relaxed), idx + 2);
        match state {
            AudioOutputState::DeviceLost {
                backoff,
                next_retry_at,
            } => {
                assert_eq!(backoff, *exp);
                assert_eq!(next_retry_at, cursor + *exp);
            }
            _ => panic!("expected DeviceLost after failed retry"),
        }
        cursor += *exp;
    }
}

#[test]
fn flapping_stream_backs_off_instead_of_tight_looping() {
    let cfg = BackoffConfig::default();
    let clock = Arc::new(AudioClock::new(30.0));
    let attempts = Arc::new(AtomicUsize::new(0));
    let handles: Arc<Mutex<Vec<Arc<FakeStreamHandle>>>> = Arc::new(Mutex::new(Vec::new()));
    let attempts_cb = Arc::clone(&attempts);
    let handles_cb = Arc::clone(&handles);
    let t0 = Instant::now();

    let mut opener = move |c: &Arc<AudioClock>| -> Result<LiveStream<FakeStream>, String> {
        attempts_cb.fetch_add(1, Ordering::Relaxed);
        let (built, handle) = make_built_fake_stream(Ok(()));
        handles_cb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(handle);
        activate_stream(built, c, t0)
    };

    let mut state = AudioOutputState::initialize(false, &clock, &mut opener, cfg, t0);
    assert_eq!(attempts.load(Ordering::Relaxed), 1);

    // First disconnect attempts an immediate reopen.
    handles.lock().unwrap_or_else(|e| e.into_inner())[0]
        .disconnected
        .store(true, Ordering::Release);
    assert_eq!(
        state.poll_recovery(&clock, &mut opener, cfg, t0 + Duration::from_millis(10)),
        RecoveryEvent::ReplacedLive
    );
    assert_eq!(attempts.load(Ordering::Relaxed), 2);

    // Second disconnect within stable_reset enters DeviceLost with backoff instead of immediate reopen.
    handles.lock().unwrap_or_else(|e| e.into_inner())[1]
        .disconnected
        .store(true, Ordering::Release);
    assert_eq!(
        state.poll_recovery(&clock, &mut opener, cfg, t0 + Duration::from_millis(20)),
        RecoveryEvent::EnteredDeviceLost
    );
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    assert!(matches!(state, AudioOutputState::DeviceLost { .. }));
}

#[test]
fn first_reopen_failure_enters_device_lost_and_subsequent_retry_restores_live_playback() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let allow_recovery = Arc::new(AtomicBool::new(false));
    let handles: Arc<Mutex<Vec<Arc<FakeStreamHandle>>>> = Arc::new(Mutex::new(Vec::new()));
    let attempts_cb = Arc::clone(&attempts);
    let allow_recovery_cb = Arc::clone(&allow_recovery);
    let handles_cb = Arc::clone(&handles);

    let fast_backoff = BackoffConfig {
        initial: Duration::from_millis(25),
        max: Duration::from_millis(50),
        stable_reset: Duration::from_secs(1),
    };

    let output = AudioOutput::spawn_with_opener(
        empty_plan(3_000),
        HashMap::new(),
        false,
        fast_backoff,
        move |clock| {
            let n = attempts_cb.fetch_add(1, Ordering::AcqRel);
            if n == 0 || allow_recovery_cb.load(Ordering::Acquire) {
                let (built, handle) = make_built_fake_stream(Ok(()));
                handles_cb
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(handle);
                activate_stream(built, clock, Instant::now())
            } else {
                Err("audio device mid-switch".into())
            }
        },
    );

    assert!(wait_until(Duration::from_secs(2), || {
        let t = output.telemetry();
        !t.headless && t.output_rate == AUDIO_MIX_RATE && t.output_channels == 2
    }));
    assert_eq!(attempts.load(Ordering::Acquire), 1);

    output.play_from_frame(0);
    let first_handle = {
        let guard = handles.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(&guard[0])
    };
    let mut drained_first = 0usize;
    assert!(wait_until(Duration::from_secs(2), || {
        drained_first += first_handle.drain_frames();
        drained_first >= LIVE_START_PREFILL_FRAMES
    }));

    // Simulate unplug/switch: first reopen fails -> enters DeviceLost (NOT permanent headless),
    // keeps advancing clock in headless fallback, and retries on backoff.
    first_handle.disconnected.store(true, Ordering::Release);
    assert!(wait_until(Duration::from_secs(2), || {
        first_handle.dropped.load(Ordering::Acquire)
            && attempts.load(Ordering::Acquire) >= 3
            && output.telemetry().headless
            && output.telemetry().output_rate == 0
            && output.telemetry().sample_position > 0
    }));

    // Device becomes available again -> backoff retry restores Live and feeds the new stream.
    allow_recovery.store(true, Ordering::Release);
    assert!(wait_until(Duration::from_secs(2), || {
        let t = output.telemetry();
        !t.headless && t.output_rate == AUDIO_MIX_RATE && t.output_channels == 2
    }));

    let recovered_handle = {
        let guard = handles.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(guard.len(), 2);
        Arc::clone(&guard[1])
    };
    let mut drained_recovered = 0usize;
    assert!(
        wait_until(Duration::from_secs(2), || {
            drained_recovered += recovered_handle.drain_frames();
            drained_recovered >= LIVE_START_PREFILL_FRAMES && output.telemetry().playing
        }),
        "recovered live stream must receive freshly mixed audio blocks"
    );
}

#[test]
fn stream_play_error_drops_stream_enters_device_lost_and_recovers_on_backoff_or_seek() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let failed_dropped = Arc::new(AtomicBool::new(false));
    let attempts_cb = Arc::clone(&attempts);
    let failed_dropped_cb = Arc::clone(&failed_dropped);

    let long_backoff = BackoffConfig {
        initial: Duration::from_secs(60),
        max: Duration::from_secs(60),
        stable_reset: Duration::from_secs(1),
    };

    let output = AudioOutput::spawn_with_opener(
        empty_plan(3_000),
        HashMap::new(),
        false,
        long_backoff,
        move |clock| {
            let n = attempts_cb.fetch_add(1, Ordering::AcqRel);
            if n == 0 {
                let (built, handle) =
                    make_built_fake_stream(Err("cpal stream.play() failed".into()));
                let res = activate_stream(built, clock, Instant::now());
                failed_dropped_cb.store(handle.dropped.load(Ordering::Acquire), Ordering::Release);
                res
            } else {
                let (built, _handle) = make_built_fake_stream(Ok(()));
                activate_stream(built, clock, Instant::now())
            }
        },
    );

    assert!(wait_until(Duration::from_secs(2), || {
        attempts.load(Ordering::Acquire) == 1
    }));
    assert!(
        failed_dropped.load(Ordering::Acquire),
        "failed stream must be dropped immediately when play() fails"
    );
    let tel = output.telemetry();
    assert!(tel.headless, "failed play() must not claim live output");
    assert_eq!(tel.output_rate, 0);
    assert_eq!(tel.output_channels, 0);

    output.seek_frame(10);
    assert!(wait_until(Duration::from_secs(2), || {
        let t = output.telemetry();
        attempts.load(Ordering::Acquire) == 2
            && !t.headless
            && t.output_rate == AUDIO_MIX_RATE
            && t.output_channels == 2
    }));
}

#[test]
fn stream_play_error_during_reconnect_triggers_device_lost_recovery() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let handles: Arc<Mutex<Vec<Arc<FakeStreamHandle>>>> = Arc::new(Mutex::new(Vec::new()));
    let attempts_cb = Arc::clone(&attempts);
    let handles_cb = Arc::clone(&handles);

    let fast_backoff = BackoffConfig {
        initial: Duration::from_millis(25),
        max: Duration::from_millis(50),
        stable_reset: Duration::from_secs(1),
    };

    let output = AudioOutput::spawn_with_opener(
        empty_plan(3_000),
        HashMap::new(),
        false,
        fast_backoff,
        move |clock| {
            let n = attempts_cb.fetch_add(1, Ordering::AcqRel);
            let play_res = if n == 1 {
                Err("reopened stream.play() failed".into())
            } else {
                Ok(())
            };
            let (built, handle) = make_built_fake_stream(play_res);
            handles_cb
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(handle);
            activate_stream(built, clock, Instant::now())
        },
    );

    assert!(wait_until(Duration::from_secs(2), || {
        !output.telemetry().headless && attempts.load(Ordering::Acquire) == 1
    }));
    output.play_from_frame(0);
    assert!(wait_until(Duration::from_secs(2), || {
        output.telemetry().playing
    }));

    let first_handle = {
        let guard = handles.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(&guard[0])
    };
    first_handle.disconnected.store(true, Ordering::Release);

    assert!(wait_until(Duration::from_secs(2), || {
        attempts.load(Ordering::Acquire) >= 3
            && !output.telemetry().headless
            && output.telemetry().output_rate == AUDIO_MIX_RATE
    }));
    let guard = handles.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        guard[1].dropped.load(Ordering::Acquire),
        "reopened stream whose play() failed must be dropped cleanly"
    );
    assert!(
        !guard[2].dropped.load(Ordering::Acquire),
        "subsequent recovered stream must remain active"
    );
}

#[test]
fn immediate_retry_on_play_restores_live_from_device_lost() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_cb = Arc::clone(&attempts);
    let long_backoff = BackoffConfig {
        initial: Duration::from_secs(60),
        max: Duration::from_secs(60),
        stable_reset: Duration::from_secs(1),
    };

    let output = AudioOutput::spawn_with_opener(
        empty_plan(3_000),
        HashMap::new(),
        false,
        long_backoff,
        move |clock| {
            let n = attempts_cb.fetch_add(1, Ordering::AcqRel);
            if n == 0 {
                Err("no audio output device at startup".into())
            } else {
                let (built, _handle) = make_built_fake_stream(Ok(()));
                activate_stream(built, clock, Instant::now())
            }
        },
    );

    assert!(wait_until(Duration::from_secs(2), || {
        attempts.load(Ordering::Acquire) == 1 && output.telemetry().headless
    }));

    output.play_from_frame(0);
    assert!(wait_until(Duration::from_secs(2), || {
        let t = output.telemetry();
        attempts.load(Ordering::Acquire) == 2
            && !t.headless
            && t.output_rate == AUDIO_MIX_RATE
            && t.playing
    }));
}

#[test]
fn intentional_headless_never_attempts_device_opens_or_reopens() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_cb = Arc::clone(&attempts);
    let fast_backoff = BackoffConfig {
        initial: Duration::from_millis(10),
        max: Duration::from_millis(20),
        stable_reset: Duration::from_millis(50),
    };

    let output = AudioOutput::spawn_with_opener(
        empty_plan(300),
        HashMap::new(),
        true,
        fast_backoff,
        move |clock| {
            attempts_cb.fetch_add(1, Ordering::AcqRel);
            let (built, _handle) = make_built_fake_stream(Ok(()));
            activate_stream(built, clock, Instant::now())
        },
    );

    output.play_from_frame(0);
    output.seek_frame(5);
    output.update(empty_plan(300), HashMap::new());
    thread::sleep(Duration::from_millis(60));
    output.pause();

    let tel = output.telemetry();
    assert!(tel.headless);
    assert_eq!(tel.output_rate, 0);
    assert_eq!(tel.output_channels, 0);
    assert_eq!(
        attempts.load(Ordering::Acquire),
        0,
        "intentional headless mode must never attempt to open a device"
    );
}
