#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Out-of-process worker integration tests: exact latency delay processing, OS-level `SIGSEGV` /
//! access-violation crash isolation + one-click reload, and shared-memory IPC p99 latency perf.

use editor_audio_host::host::OutOfProcessPluginSlot;
use editor_audio_host::worker::{
    BUILTIN_CRASHER_ID, BUILTIN_DELAY_GAIN_ID, BUILTIN_GAIN_ID, PARAM_GAIN,
};
use editor_audio_host::{BLOCK_FRAMES, PluginFormat, PluginInstanceConfig, PluginSlotState};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

fn worker_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_editor-audio-worker"))
}

fn make_config(slot_id: &str, plugin_id: &str, latency: u32, gain: f64) -> PluginInstanceConfig {
    let mut parameters = BTreeMap::new();
    parameters.insert(PARAM_GAIN, gain);
    PluginInstanceConfig {
        strip_id: "track-0".into(),
        slot_id: slot_id.into(),
        plugin_id: plugin_id.into(),
        plugin_name: plugin_id.into(),
        format: PluginFormat::BuiltinTest,
        path: String::new(),
        bypassed: false,
        initial_latency_samples: latency,
        parameters,
    }
}

#[test]
fn out_of_process_gain_and_latency_delay_work_exact() {
    let mut slot = OutOfProcessPluginSlot::spawn(
        make_config("s0", BUILTIN_DELAY_GAIN_ID, 1024, 0.5),
        48_000,
        Some(worker_bin()),
    )
    .expect("spawn delay worker");
    assert_eq!(slot.active_latency_samples(), 1024);

    let mut buf = vec![0.0_f64; BLOCK_FRAMES * 2];
    buf[0] = 1.0;
    buf[1] = -1.0;
    assert!(!slot.process_interleaved_f64(&mut buf, BLOCK_FRAMES));
    assert_eq!(buf[0], 0.0, "delayed impulse not yet arrived in block 0");

    let mut buf1 = vec![0.0_f64; BLOCK_FRAMES * 2];
    assert!(!slot.process_interleaved_f64(&mut buf1, BLOCK_FRAMES));
    assert_eq!(buf1[0], 0.0, "delayed impulse not yet arrived in block 1");

    let mut buf2 = vec![0.0_f64; BLOCK_FRAMES * 2];
    assert!(!slot.process_interleaved_f64(&mut buf2, BLOCK_FRAMES));
    assert!((buf2[0] - 0.5).abs() < 1e-6, "got {}", buf2[0]);
    assert!((buf2[1] + 0.5).abs() < 1e-6, "got {}", buf2[1]);
}

#[test]
fn worker_segfault_is_isolated_bypasses_cleanly_and_recovers_on_reload() {
    let mut slot = OutOfProcessPluginSlot::spawn(
        make_config("crash-0", BUILTIN_CRASHER_ID, 0, 2.0),
        48_000,
        Some(worker_bin()),
    )
    .expect("spawn crasher worker");

    let mut audio = [0.25_f64; BLOCK_FRAMES * 2];
    assert!(!slot.process_interleaved_f64(&mut audio, BLOCK_FRAMES));
    assert!((audio[0] - 0.5).abs() < 1e-6);

    // Trigger real OS crash (SIGSEGV / access violation) inside worker subprocess.
    slot.trigger_test_crash();
    assert!(matches!(
        slot.state(),
        PluginSlotState::Crashed { crash_count: 1, .. }
    ));
    let events = slot.drain_crash_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].slot_id, "crash-0");
    assert_eq!(events[0].crash_count, 1);

    // Crashed slot passes dry audio through untouched with zero stall.
    let mut dry = [0.3_f64; BLOCK_FRAMES * 2];
    assert!(!slot.process_interleaved_f64(&mut dry, BLOCK_FRAMES));
    assert!((dry[0] - 0.3).abs() < 1e-9);

    // One-click reload respawns a clean worker and restores gain = 2.0.
    slot.reload().expect("reload worker after crash");
    assert_eq!(slot.state(), &PluginSlotState::Ready);
    let mut recovered = [0.25_f64; BLOCK_FRAMES * 2];
    assert!(!slot.process_interleaved_f64(&mut recovered, BLOCK_FRAMES));
    assert!((recovered[0] - 0.5).abs() < 1e-6);
}

#[test]
fn ipc_perf_four_active_plugins_under_1ms_p99() {
    let worker = worker_bin();
    let mut slots: Vec<OutOfProcessPluginSlot> = (0..4)
        .map(|i| {
            OutOfProcessPluginSlot::spawn(
                make_config(&format!("p{i}"), BUILTIN_GAIN_ID, 0, 1.0),
                48_000,
                Some(worker.clone()),
            )
            .expect("spawn perf worker")
        })
        .collect();

    let mut left = vec![0.25_f32; BLOCK_FRAMES];
    let mut right = vec![-0.25_f32; BLOCK_FRAMES];

    // Warm up caches and OS scheduling.
    for _ in 0..32 {
        for slot in &mut slots {
            assert!(!slot.process_planar_f32(&mut left, &mut right));
        }
    }

    let iterations = 400usize;
    let mut samples_us = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let t0 = Instant::now();
        for slot in &mut slots {
            assert!(!slot.process_planar_f32(&mut left, &mut right));
        }
        samples_us.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
    }
    samples_us.sort_by(f64::total_cmp);
    let p50_ms = samples_us[iterations / 2] / 1000.0;
    let p95_ms = samples_us[(iterations * 95) / 100] / 1000.0;
    let p99_ms = samples_us[(iterations * 99) / 100] / 1000.0;
    println!(
        "ipc_perf (4 active out-of-process plugins, BLOCK_FRAMES={BLOCK_FRAMES} @ 48 kHz): p50={p50_ms:.4} ms, p95={p95_ms:.4} ms, p99={p99_ms:.4} ms"
    );
    // Gate strictly in release mode (< 1.0 ms p99); allow generous headroom in debug builds.
    let budget_ms = if cfg!(debug_assertions) { 10.0 } else { 1.0 };
    assert!(
        p99_ms < budget_ms,
        "IPC p99 overhead {p99_ms:.4} ms exceeded {budget_ms:.2} ms budget"
    );
}

#[test]
fn concurrent_spawns_with_colliding_slot_ids_never_collide_on_shm() {
    let worker = worker_bin();
    let handles: Vec<_> = (0..6)
        .map(|i| {
            let w = worker.clone();
            std::thread::spawn(move || {
                // Intentionally share identical 8-char prefix (`effect12`) across all threads.
                let mut slot = OutOfProcessPluginSlot::spawn(
                    make_config(&format!("effect12_{i}"), BUILTIN_GAIN_ID, 0, 1.0 + i as f64),
                    48_000,
                    Some(w),
                )
                .expect("spawn concurrent worker without SHM collision");
                let mut buf = [0.5_f64; BLOCK_FRAMES * 2];
                assert!(!slot.process_interleaved_f64(&mut buf, BLOCK_FRAMES));
                let expected = 0.5 * (1.0 + i as f64);
                assert!(
                    (buf[0] - expected).abs() < 1e-5,
                    "slot {i}: expected {expected}, got {}",
                    buf[0]
                );
            })
        })
        .collect();
    for h in handles {
        h.join().expect("worker thread panicked");
    }
}

#[test]
fn worker_exits_cleanly_on_parent_stdin_eof_without_shutdown_command() {
    use editor_audio_host::ipc::HostAudioChannel;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let shm_name = format!("ed_ap_eof_{}", std::process::id());
    let channel = HostAudioChannel::create(&shm_name, Duration::from_millis(500))
        .expect("create host channel");
    let mut child = Command::new(worker_bin())
        .args([
            "--shm",
            &shm_name,
            "--format",
            "builtinTest",
            "--plugin-id",
            BUILTIN_GAIN_ID,
            "--plugin-path",
            "",
            "--sample-rate",
            "48000",
            "--latency",
            "0",
            "--watch-parent-stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn audio worker");
    let stdin_guard = child.stdin.take().expect("piped stdin");
    channel
        .wait_worker_ready(&mut child, Duration::from_secs(5))
        .expect("worker ready");

    // Simulate sudden host death closing the stdin pipe without sending CMD_SHUTDOWN.
    drop(stdin_guard);

    let deadline = Instant::now() + Duration::from_secs(3);
    let exited = loop {
        if matches!(child.try_wait(), Ok(Some(_))) {
            break true;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(
        exited,
        "audio worker must exit promptly on parent stdin EOF"
    );
}
