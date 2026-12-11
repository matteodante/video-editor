#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! Out-of-process OpenFX 1.5 worker integration tests:
//! 1. Full OpenFX 1.5 lifecycle + float32 RGBA pixel accuracy (`max_err < 1e-5`)
//! 2. Real OS crash (`SIGSEGV` / access violation) isolation, unmodified bypass, structured
//!    `OfxCrashEvent`, and one-click `reload()` recovery
//! 3. `#[ignore]` release benchmark measuring 4K (3840x2160) RGBA float32 shared-memory handoff.

use editor_plugins::ofx::params::OfxParamValue;
use editor_plugins::{
    BUILTIN_OFX_CRASHER_ID, BUILTIN_OFX_GAIN_ID, OfxInstanceConfig, OfxParamType, OfxRenderOutcome,
    OfxSlotState, OutOfProcessOfxSlot, builtin_ofx_descriptors,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

fn worker_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_editor-ofx-worker"))
}

fn make_config(
    instance_id: &str,
    plugin_id: &str,
    params: BTreeMap<String, OfxParamValue>,
) -> OfxInstanceConfig {
    OfxInstanceConfig {
        instance_id: instance_id.into(),
        layer_id: "layer-1".into(),
        plugin_id: plugin_id.into(),
        plugin_name: plugin_id.into(),
        bundle_path: String::new(),
        bypassed: false,
        parameters: params,
    }
}

#[test]
fn builtin_descriptors_expose_all_typed_ofx_parameters() {
    let list = builtin_ofx_descriptors();
    let gain = list
        .iter()
        .find(|d| d.id == BUILTIN_OFX_GAIN_ID)
        .expect("builtin gain descriptor");
    let types: Vec<OfxParamType> = gain.parameters.iter().map(|p| p.param_type).collect();
    for expected in [
        OfxParamType::Group,
        OfxParamType::Double,
        OfxParamType::Rgba,
        OfxParamType::Boolean,
        OfxParamType::Choice,
        OfxParamType::Int,
        OfxParamType::Rgb,
        OfxParamType::Double2D,
        OfxParamType::String,
    ] {
        assert!(
            types.contains(&expected),
            "missing expected parameter type {expected:?} in {types:?}"
        );
    }
}

#[test]
fn out_of_process_ofx_gain_and_tint_pixel_accuracy_under_1e5() {
    let mut params = BTreeMap::new();
    params.insert("gain".into(), OfxParamValue::Double(2.0));
    params.insert("tint".into(), OfxParamValue::Rgba([0.5, 0.75, 1.25, 1.0]));
    params.insert("lift".into(), OfxParamValue::Rgb([0.1, -0.05, 0.02]));

    let mut slot = OutOfProcessOfxSlot::spawn(
        make_config("fx-gain-1", BUILTIN_OFX_GAIN_ID, params),
        64,
        64,
        Some(worker_bin()),
    )
    .expect("spawn gain worker");

    let w = 32u32;
    let h = 16u32;
    let mut input = vec![0.0_f32; (w * h * 4) as usize];
    for i in 0..(w * h) as usize {
        input[i * 4] = 0.2 + (i % 17) as f32 * 0.03;
        input[i * 4 + 1] = 0.4 + (i % 13) as f32 * 0.02;
        input[i * 4 + 2] = 0.1 + (i % 11) as f32 * 0.05;
        input[i * 4 + 3] = 0.9;
    }
    let mut output = vec![0.0_f32; input.len()];
    let outcome = slot
        .render_rgba_f32(1.0, w, h, None, &input, &mut output)
        .expect("render gain");
    assert_eq!(outcome, OfxRenderOutcome::Rendered);

    let mut max_err = 0.0_f32;
    for (s, d) in input
        .as_chunks::<4>()
        .0
        .iter()
        .zip(output.as_chunks::<4>().0.iter())
    {
        let exp = [
            s[0] * 2.0 * 0.5 + 0.1,
            s[1] * 2.0 * 0.75 - 0.05,
            s[2] * 2.0 * 1.25 + 0.02,
            s[3],
        ];
        for c in 0..4 {
            max_err = max_err.max((d[c] - exp[c]).abs());
        }
    }
    assert!(
        max_err < 1e-5,
        "float32 OpenFX render max_err={max_err} exceeded 1e-5"
    );
}

#[test]
fn out_of_process_ofx_segfault_is_isolated_bypasses_and_recovers_on_reload() {
    let mut params = BTreeMap::new();
    params.insert("gain".into(), OfxParamValue::Double(1.5));

    let mut slot = OutOfProcessOfxSlot::spawn(
        make_config("fx-crash-1", BUILTIN_OFX_CRASHER_ID, params),
        64,
        64,
        Some(worker_bin()),
    )
    .expect("spawn crasher worker");

    let w = 16u32;
    let h = 16u32;
    let input = vec![0.4_f32; (w * h * 4) as usize];
    let mut output = vec![0.0_f32; input.len()];

    // Normal render succeeds before crash.
    let ok = slot
        .render_rgba_f32(0.0, w, h, None, &input, &mut output)
        .expect("initial render");
    assert_eq!(ok, OfxRenderOutcome::Rendered);
    assert!((output[0] - 0.6).abs() < 1e-5);

    // Trigger genuine OS-level crash (`SIGSEGV` / `STATUS_ACCESS_VIOLATION`) inside worker render.
    let mut crash_override = BTreeMap::new();
    crash_override.insert("triggerCrash".into(), OfxParamValue::Boolean(true));
    let mut crashed_out = vec![0.0_f32; input.len()];
    let outcome = slot
        .render_rgba_f32(1.0, w, h, Some(&crash_override), &input, &mut crashed_out)
        .expect("crashed render must not return fatal error");
    assert_eq!(outcome, OfxRenderOutcome::CrashedAndBypassed);
    assert_eq!(
        crashed_out, input,
        "crashed effect must bypass cleanly with exact unmodified input frame"
    );
    assert!(matches!(
        slot.state(),
        OfxSlotState::Crashed { crash_count: 1, .. }
    ));

    let events = slot.drain_crash_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].instance_id, "fx-crash-1");
    assert_eq!(events[0].plugin_id, BUILTIN_OFX_CRASHER_ID);
    assert_eq!(events[0].crash_count, 1);

    // Subsequent frames while crashed stay bypassed with zero delay.
    let mut bypassed_out = vec![0.0_f32; input.len()];
    let bypass = slot
        .render_rgba_f32(2.0, w, h, None, &input, &mut bypassed_out)
        .expect("bypassed render");
    assert_eq!(bypass, OfxRenderOutcome::Bypassed);
    assert_eq!(bypassed_out, input);

    // One-click reload respawns clean isolated worker and restores gain = 1.5.
    slot.reload().expect("reload after crash");
    assert_eq!(slot.state(), &OfxSlotState::Ready);
    let mut recovered_out = vec![0.0_f32; input.len()];
    let recovered = slot
        .render_rgba_f32(3.0, w, h, None, &input, &mut recovered_out)
        .expect("render after reload");
    assert_eq!(recovered, OfxRenderOutcome::Rendered);
    assert!((recovered_out[0] - 0.6).abs() < 1e-5);
}

#[test]
#[ignore = "needs --release and an uncontended machine"]
fn bench_4k_rgba_f32_shared_memory_handoff() {
    let w = 3840u32;
    let h = 2160u32;
    let mut params = BTreeMap::new();
    params.insert("gain".into(), OfxParamValue::Double(1.0));

    let mut slot = OutOfProcessOfxSlot::spawn(
        make_config("fx-4k-bench", BUILTIN_OFX_GAIN_ID, params),
        w,
        h,
        Some(worker_bin()),
    )
    .expect("spawn 4K worker");

    // Pre-populate mapped shared input buffer once so benchmark measures pure 4K handoff + IPC +
    // worker identity copy (132.7 MB RGBA float32 frame).
    let warmup = slot
        .render_zero_copy(
            0.0,
            w,
            h,
            None,
            |dst| {
                for (i, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    px[0] = (i & 255) as f32 * (1.0 / 255.0);
                    px[1] = 0.5;
                    px[2] = 0.25;
                    px[3] = 1.0;
                }
            },
            |out| {
                assert!((out[1] - 0.5).abs() < 1e-5);
            },
        )
        .expect("warmup 4K");
    assert_eq!(warmup, OfxRenderOutcome::Rendered);

    // Warm up page tables and worker caches.
    for _ in 0..3 {
        let _ = slot
            .render_zero_copy(0.0, w, h, None, |_| {}, |_| {})
            .expect("warmup");
    }

    let iters = 20usize;
    let mut samples_ms = Vec::with_capacity(iters);
    for i in 0..iters {
        let t0 = Instant::now();
        let outcome = slot
            .render_zero_copy(
                i as f64,
                w,
                h,
                None,
                |_| {},
                |out| {
                    std::hint::black_box(out[0]);
                },
            )
            .expect("bench iter");
        assert_eq!(outcome, OfxRenderOutcome::Rendered);
        samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    samples_ms.sort_by(f64::total_cmp);
    let min_ms = samples_ms[0];
    let p50_ms = samples_ms[iters / 2];
    let p95_ms = samples_ms[(iters * 95) / 100];
    let mean_ms = samples_ms.iter().sum::<f64>() / iters as f64;
    println!(
        "ofx_4k_shm_handoff (3840x2160 RGBA f32 = {:.1} MB, zero-copy SHM IPC): min={min_ms:.3} ms, p50={p50_ms:.3} ms, p95={p95_ms:.3} ms, mean={mean_ms:.3} ms",
        (w as f64 * h as f64 * 16.0) / (1024.0 * 1024.0)
    );
}

#[test]
fn concurrent_ofx_spawns_with_colliding_instance_prefixes_never_collide_on_shm() {
    let worker = worker_bin();
    let handles: Vec<_> = (0..6)
        .map(|i| {
            let w = worker.clone();
            std::thread::spawn(move || {
                let mut params = BTreeMap::new();
                let gain = 1.0 + i as f64;
                params.insert("gain".into(), OfxParamValue::Double(gain));
                // Intentionally share identical 6-char prefix (`effect`) across all slots.
                let mut slot = OutOfProcessOfxSlot::spawn(
                    make_config(&format!("effect-{i}"), BUILTIN_OFX_GAIN_ID, params),
                    16,
                    16,
                    Some(w),
                )
                .expect("spawn concurrent OFX worker without SHM collision");
                let input = vec![0.25_f32; 16 * 16 * 4];
                let mut output = vec![0.0_f32; input.len()];
                let outcome = slot
                    .render_rgba_f32(0.0, 16, 16, None, &input, &mut output)
                    .expect("render concurrent OFX slot");
                assert_eq!(outcome, OfxRenderOutcome::Rendered);
                let expected = 0.25 * gain as f32;
                assert!(
                    (output[0] - expected).abs() < 1e-5,
                    "slot {i}: expected {expected}, got {}",
                    output[0]
                );
            })
        })
        .collect();
    for h in handles {
        h.join().expect("OFX worker thread panicked");
    }
}

#[test]
fn ofx_worker_exits_cleanly_on_parent_stdin_eof_without_shutdown_command() {
    use editor_plugins::ofx::shm::HostFrameChannel;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let shm_name = format!("ed_ofx_eof_{}", std::process::id());
    let channel = HostFrameChannel::create(&shm_name, 16, 16, Duration::from_secs(2))
        .expect("create host frame channel");
    let mut child = Command::new(worker_bin())
        .args([
            "--shm",
            &shm_name,
            "--plugin-id",
            BUILTIN_OFX_GAIN_ID,
            "--max-width",
            "16",
            "--max-height",
            "16",
            "--watch-parent-stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn ofx worker");
    let stdin_guard = child.stdin.take().expect("piped stdin");
    channel
        .wait_worker_ready(&mut child, Duration::from_secs(5))
        .expect("ofx worker ready");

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
    assert!(exited, "OFX worker must exit promptly on parent stdin EOF");
}
