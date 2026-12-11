//! Sandboxed Wasmtime effect and generator plugin subsystem.
//!
//! All code in this module is 100% safe Rust. Every plugin executes inside a fuel-metered,
//! memory-capped Wasmtime instance with zero host imports (no WASI, no filesystem, no network).

pub mod abi;
pub mod builtin;
pub mod host;

pub use abi::{
    DEFAULT_MAX_FUEL_PER_FRAME, DEFAULT_MAX_MEMORY_BYTES, MAX_4K_MEMORY_BYTES, WASM_ABI_VERSION,
    WasmParamDescriptor, WasmParamType, WasmParamValue, WasmPluginDescriptor, WasmPluginError,
    WasmPluginKind, WasmPluginManifest, WasmRenderOutcome, WasmSandboxGuarantees,
    WasmSandboxLimits, pack_params_f32, wasm_effect_type_key, wasm_param_property_id,
};
pub use builtin::{
    BUILTIN_WASM_GRADIENT_ID, BUILTIN_WASM_NOOP_BENCH_ID, BUILTIN_WASM_TINT_GAIN_ID,
    builtin_gradient_generator_wasm, builtin_noop_bench_wasm, builtin_tint_gain_wasm,
};
pub use host::{
    CompiledWasmPlugin, WasmPluginInstance, WasmRuntime, sha256_hex, validate_wasm_plugin_bytes,
    validate_wasm_plugin_file,
};

/// Returns descriptors for the built-in sandboxed WASM reference plugins (Tint & Gain effect and
/// Animated Linear Gradient generator).
pub fn builtin_wasm_descriptors() -> Vec<WasmPluginDescriptor> {
    let Ok(runtime) = WasmRuntime::new() else {
        return Vec::new();
    };
    let limits = WasmSandboxLimits::default();
    let mut out = Vec::new();
    for bytes in [builtin_tint_gain_wasm(), builtin_gradient_generator_wasm()] {
        if let Ok(compiled) = runtime.compile_plugin(&bytes, limits, true) {
            out.push(compiled.descriptor().clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wasm::builtin::{
        malicious_infinite_loop_wasm, malicious_memory_bomb_grow_wasm,
        malicious_memory_bomb_initial_wasm, malicious_wasi_import_wasm,
    };
    use std::collections::BTreeMap;
    use std::time::Instant;

    #[test]
    fn wasm_tint_gain_effect_processes_rgba_f32_pixels_accurately() {
        let runtime = WasmRuntime::new().expect("wasmtime runtime");
        let wasm = builtin_tint_gain_wasm();
        let compiled = runtime
            .compile_plugin(&wasm, WasmSandboxLimits::default(), true)
            .expect("compile tint_gain");

        let desc = compiled.descriptor();
        assert_eq!(desc.manifest.id, BUILTIN_WASM_TINT_GAIN_ID);
        assert_eq!(desc.manifest.kind, WasmPluginKind::Effect);
        assert_eq!(desc.sha256.len(), 64);
        assert!(desc.sandbox.zero_filesystem);
        assert!(desc.sandbox.zero_network);
        assert!(desc.sandbox.zero_imports);

        let mut inst = compiled.instantiate(None).expect("instantiate tint_gain");
        let input = vec![
            0.25_f32, 0.50, 0.75, 0.80, // pixel 0
            0.40, 0.20, 0.10, 1.00, // pixel 1
            0.00, 1.00, 0.50, 0.50, // pixel 2
            1.00, 0.50, 0.25, 0.25, // pixel 3
        ];
        let mut output = vec![0.0_f32; input.len()];
        let mut params = BTreeMap::new();
        params.insert("gain".into(), WasmParamValue::Float(2.0));
        params.insert("tint".into(), WasmParamValue::Color([1.0, 0.5, 0.25, 1.0]));
        params.insert("mix".into(), WasmParamValue::Float(0.5));

        let fuel = inst
            .render_rgba_f32(2, 2, 0.0, &params, &input, &mut output)
            .expect("render tint_gain");
        assert!(fuel > 0);

        // Effective RGB scales: inv_mix + gain * tint * mix = 0.5 + 2.0 * tint * 0.5
        // R: 0.5 + 1.0 = 1.5; G: 0.5 + 0.5 = 1.0; B: 0.5 + 0.25 = 0.75; A: unchanged
        let expected = [
            0.25 * 1.5,
            0.50 * 1.0,
            0.75 * 0.75,
            0.80,
            0.40 * 1.5,
            0.20 * 1.0,
            0.10 * 0.75,
            1.00,
            0.00 * 1.5,
            1.00 * 1.0,
            0.50 * 0.75,
            0.50,
            1.00 * 1.5,
            0.50 * 1.0,
            0.25 * 0.75,
            0.25,
        ];
        for (idx, (got, want)) in output.iter().zip(expected.iter()).enumerate() {
            assert!(
                (got - want).abs() < 1e-5,
                "lane {idx}: got {got}, expected {want}"
            );
        }
    }

    #[test]
    fn wasm_gradient_generator_synthesizes_animated_rgba_f32() {
        let runtime = WasmRuntime::new().expect("wasmtime runtime");
        let compiled = runtime
            .compile_plugin(
                &builtin_gradient_generator_wasm(),
                WasmSandboxLimits::default(),
                true,
            )
            .expect("compile gradient");
        assert_eq!(
            compiled.descriptor().manifest.kind,
            WasmPluginKind::Generator
        );

        let mut inst = compiled.instantiate(None).expect("instantiate gradient");
        let mut params = BTreeMap::new();
        params.insert("speed".into(), WasmParamValue::Float(0.5));
        params.insert("colorA".into(), WasmParamValue::Color([0.0, 0.0, 1.0, 1.0]));
        params.insert("colorB".into(), WasmParamValue::Color([1.0, 0.0, 0.0, 1.0]));

        let mut out_t0 = vec![0.0_f32; 5 * 2 * 4];
        inst.render_rgba_f32(5, 2, 0.0, &params, &[], &mut out_t0)
            .expect("render t=0");
        // At t=0, x=0 => phase=0.0 => colorA [0, 0, 1, 1]
        assert!((out_t0[0] - 0.0).abs() < 1e-5);
        assert!((out_t0[2] - 1.0).abs() < 1e-5);
        // At t=0, x=2 (midpoint of 0..=4) => phase=0.5 => [0.5, 0, 0.5, 1]
        assert!((out_t0[2 * 4] - 0.5).abs() < 1e-5);
        assert!((out_t0[2 * 4 + 2] - 0.5).abs() < 1e-5);

        // At t=1.0 with speed=0.5, phase shifts by +0.5 => x=0 is now [0.5, 0, 0.5, 1]
        let mut out_t1 = vec![0.0_f32; 5 * 2 * 4];
        inst.render_rgba_f32(5, 2, 1.0, &params, &[], &mut out_t1)
            .expect("render t=1");
        assert!((out_t1[0] - 0.5).abs() < 1e-5);
        assert!((out_t1[2] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn wasm_infinite_loop_traps_cleanly_with_fuel_exhaustion() {
        let runtime = WasmRuntime::new().expect("wasmtime runtime");
        let limits = WasmSandboxLimits {
            max_fuel_per_frame: 250_000,
            ..WasmSandboxLimits::default()
        };
        let compiled = runtime
            .compile_plugin(&malicious_infinite_loop_wasm(), limits, false)
            .expect("infinite loop compiles cleanly");
        let mut inst = compiled.instantiate(Some(limits)).expect("instantiate");
        let input = vec![0.5_f32; 16 * 16 * 4];
        let mut output = vec![0.0_f32; input.len()];

        let started = Instant::now();
        let err = inst
            .render_rgba_f32(16, 16, 0.0, &BTreeMap::new(), &input, &mut output)
            .expect_err("infinite loop must trap on fuel exhaustion");
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(
            err,
            WasmPluginError::FuelExhausted {
                fuel_limit: 250_000
            }
        );
        assert!(!inst.is_healthy());
        assert!(
            elapsed_ms < 500.0,
            "fuel exhaustion should terminate rapidly, took {elapsed_ms:.2} ms"
        );
    }

    #[test]
    fn wasm_memory_bomb_is_rejected_at_runtime_and_instantiation() {
        let runtime = WasmRuntime::new().expect("wasmtime runtime");
        let cap_8mib = WasmSandboxLimits {
            max_memory_bytes: 8 * 1024 * 1024,
            ..WasmSandboxLimits::default()
        };

        // 1) Runtime `memory.grow(512)` = 32 MiB > 8 MiB cap.
        let grow_bomb = runtime
            .compile_plugin(&malicious_memory_bomb_grow_wasm(512), cap_8mib, false)
            .expect("grow bomb compiles");
        let mut inst = grow_bomb.instantiate(Some(cap_8mib)).expect("instantiate");
        let input = vec![0.0_f32; 4 * 4 * 4];
        let mut output = vec![0.0_f32; input.len()];
        let err = inst
            .render_rgba_f32(4, 4, 0.0, &BTreeMap::new(), &input, &mut output)
            .expect_err("memory.grow past cap must fail");
        assert!(
            matches!(err, WasmPluginError::MemoryLimitExceeded { .. }),
            "expected MemoryLimitExceeded, got {err:?}"
        );

        // 2) Initial linear memory declaration of 512 pages (32 MiB) > 8 MiB cap.
        let err_init = runtime
            .compile_plugin(&malicious_memory_bomb_initial_wasm(512), cap_8mib, false)
            .err()
            .expect("initial memory bomb must fail");
        assert!(
            matches!(err_init, WasmPluginError::MemoryLimitExceeded { .. }),
            "expected MemoryLimitExceeded, got {err_init:?}"
        );
    }

    #[test]
    fn wasm_forbidden_wasi_import_is_rejected_before_instantiation() {
        let err = validate_wasm_plugin_bytes(
            &malicious_wasi_import_wasm(),
            WasmSandboxLimits::default(),
            false,
        )
        .expect_err("WASI import must be rejected");
        assert_eq!(
            err,
            WasmPluginError::ForbiddenImport {
                module: "wasi_snapshot_preview1".into(),
                name: "fd_write".into(),
            }
        );
    }

    #[test]
    fn wasm_malformed_and_truncated_corpus_never_panics() {
        let runtime = WasmRuntime::new().expect("wasmtime runtime");
        let limits = WasmSandboxLimits {
            max_memory_bytes: 4 * 1024 * 1024,
            max_fuel_per_frame: 100_000,
            ..WasmSandboxLimits::default()
        };
        let valid = builtin_tint_gain_wasm();

        // Every truncated prefix of a valid WASM binary must fail gracefully without panicking.
        for cut in (0..valid.len()).step_by(7) {
            let _ = runtime.compile_plugin(&valid[..cut], limits, false);
        }

        // Single-byte mutations and adversarial headers / garbage inputs.
        let mut corpus: Vec<Vec<u8>> = vec![
            vec![],
            vec![0x00],
            vec![0x00, 0x61, 0x73, 0x6d],
            vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00],
            vec![0x00, 0x61, 0x73, 0x6d, 0x99, 0x00, 0x00, 0x00],
            vec![0xff; 256],
            b"not a wasm file at all".to_vec(),
        ];
        // Deterministic pseudo-random bit flips across the valid binary.
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..64 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let mut mutated = valid.clone();
            let pos = (seed as usize) % mutated.len();
            mutated[pos] ^= ((seed >> 16) as u8).max(1);
            corpus.push(mutated);
        }

        for sample in &corpus {
            if let Ok(compiled) = runtime.compile_plugin(sample, limits, false)
                && let Ok(mut inst) = compiled.instantiate(Some(limits))
            {
                let input = vec![0.5_f32; 4 * 4 * 4];
                let mut output = vec![0.0_f32; input.len()];
                let _ = inst.render_rgba_f32(4, 4, 0.0, &BTreeMap::new(), &input, &mut output);
            }
        }
    }

    #[test]
    #[ignore = "needs --release and an uncontended machine"]
    fn bench_wasmtime_host_call_overhead_1080p_and_4k() {
        let runtime = WasmRuntime::new().expect("wasmtime runtime");
        let limits = WasmSandboxLimits::for_4k();
        let compiled_noop = runtime
            .compile_plugin(&builtin_noop_bench_wasm(), limits, true)
            .expect("compile noop_bench");
        let compiled_tint = runtime
            .compile_plugin(&builtin_tint_gain_wasm(), limits, true)
            .expect("compile tint_gain");

        for (label, width, height) in [("1080p", 1920u32, 1080u32), ("4K", 3840u32, 2160u32)] {
            // 1) Pure pooled Wasmtime host-call overhead (prepare_frame_layout + fuel refill +
            //    TypedFunc::call on pre-allocated guest linear memory, zero extra memcpy).
            let mut noop_inst = compiled_noop
                .instantiate(Some(limits))
                .expect("instantiate noop");
            let mut params = BTreeMap::new();
            params.insert("gain".into(), WasmParamValue::Float(1.0));
            // Warmup (ensures linear memory is grown and JIT pages are hot).
            let (p_ptr, p_len, rgba_ptr, _rgba_bytes) = noop_inst
                .prepare_frame_layout(width, height, &params)
                .expect("prepare warmup");
            noop_inst
                .invoke_in_place(width, height, 0.0, p_ptr, p_len, rgba_ptr)
                .expect("warmup call");

            let iters = 2000u32;
            let mut samples_us = Vec::with_capacity(iters as usize);
            for i in 0..iters {
                let t0 = Instant::now();
                let (pp, pl, rp, _) = noop_inst
                    .prepare_frame_layout(width, height, &params)
                    .expect("prepare");
                let _fuel = noop_inst
                    .invoke_in_place(width, height, i as f32 / 60.0, pp, pl, rp)
                    .expect("invoke");
                samples_us.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
            }
            samples_us.sort_by(|a, b| a.total_cmp(b));
            let p50_ms = samples_us[samples_us.len() / 2] / 1000.0;
            let p95_ms = samples_us[(samples_us.len() * 95) / 100] / 1000.0;
            let mean_ms = (samples_us.iter().sum::<f64>() / samples_us.len() as f64) / 1000.0;

            // 2) Full in-place Tint & Gain pixel kernel over all pixels in guest linear memory.
            let mut tint_inst = compiled_tint
                .instantiate(Some(limits))
                .expect("instantiate tint");
            let mut tint_params = BTreeMap::new();
            tint_params.insert("gain".into(), WasmParamValue::Float(1.25));
            tint_params.insert("tint".into(), WasmParamValue::Color([1.0, 0.95, 0.9, 1.0]));
            tint_params.insert("mix".into(), WasmParamValue::Float(0.75));
            let (tp, tl, trp, _) = tint_inst
                .prepare_frame_layout(width, height, &tint_params)
                .expect("prepare tint");
            tint_inst
                .invoke_in_place(width, height, 0.0, tp, tl, trp)
                .expect("warmup tint");
            let kernel_iters = 20u32;
            let tk0 = Instant::now();
            for i in 0..kernel_iters {
                let (pp, pl, rp, _) = tint_inst
                    .prepare_frame_layout(width, height, &tint_params)
                    .expect("prepare tint");
                let _ = tint_inst
                    .invoke_in_place(width, height, i as f32 / 60.0, pp, pl, rp)
                    .expect("invoke tint");
            }
            let kernel_mean_ms = tk0.elapsed().as_secs_f64() * 1000.0 / kernel_iters as f64;

            println!(
                "wasmtime_bench {label} ({width}x{height}): host_call mean={mean_ms:.4} ms p50={p50_ms:.4} ms p95={p95_ms:.4} ms (target <= 0.5000 ms) | full_pixel_tint_gain mean={kernel_mean_ms:.3} ms"
            );
            assert!(
                p50_ms <= 0.5,
                "{label} Wasmtime host call p50 {p50_ms:.4} ms exceeded 0.5 ms target"
            );
        }
    }
}
