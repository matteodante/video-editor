use super::*;
use editor_plugins::{BUILTIN_WASM_GRADIENT_ID, BUILTIN_WASM_TINT_GAIN_ID};

#[test]
fn wasm_plugin_pool_renders_effect_and_generator_and_binds_property_registry() {
    let mut pool = WasmPluginPool::with_default_limits().expect("wasm pool");
    let plugins = pool.list_plugins();
    assert!(
        plugins
            .iter()
            .any(|p| p.manifest.id == BUILTIN_WASM_TINT_GAIN_ID)
    );
    assert!(
        plugins
            .iter()
            .any(|p| p.manifest.id == BUILTIN_WASM_GRADIENT_ID)
    );

    let (pid, key) = resolve_wasm_property_binding(BUILTIN_WASM_TINT_GAIN_ID, "fx-w1", "gain")
        .expect("canonical PropertyId");
    assert_eq!(key, "effect:wasm.org.editor.wasm.tint_gain:fx-w1:gain");
    assert_eq!(PropertyRegistry::parse_id(&key), Some(pid));

    let input = vec![0.2_f32, 0.4, 0.6, 1.0, 0.5, 0.5, 0.5, 1.0];
    let mut output = vec![0.0_f32; input.len()];
    let mut params = BTreeMap::new();
    params.insert("gain".into(), WasmParamValue::Float(2.0));
    let spec = WasmNodeRenderSpec {
        instance_id: "node-1".into(),
        plugin_id: BUILTIN_WASM_TINT_GAIN_ID.into(),
        bypassed: false,
        time_sec: 0.0,
        width: 2,
        height: 1,
        parameters: params,
    };
    let outcome = pool
        .apply_rgba_f32(&spec, &input, &mut output)
        .expect("apply wasm effect");
    assert!(matches!(outcome, WasmRenderOutcome::Rendered { fuel_consumed } if fuel_consumed > 0));
    assert!((output[0] - 0.4).abs() < 1e-5);
    assert!((output[1] - 0.8).abs() < 1e-5);
    assert!((output[3] - 1.0).abs() < 1e-5);

    let gen_spec = WasmNodeRenderSpec {
        instance_id: "node-gen".into(),
        plugin_id: BUILTIN_WASM_GRADIENT_ID.into(),
        bypassed: false,
        time_sec: 0.0,
        width: 2,
        height: 1,
        parameters: BTreeMap::new(),
    };
    let mut gen_out = vec![0.0_f32; 8];
    let gen_outcome = pool
        .apply_rgba_f32(&gen_spec, &[], &mut gen_out)
        .expect("apply wasm generator");
    assert!(matches!(gen_outcome, WasmRenderOutcome::Rendered { .. }));
    assert!((gen_out[3] - 1.0).abs() < 1e-5);
}

#[test]
fn ofx_spawn_failure_records_crash_and_bypasses_without_aborting_frame() {
    let mut pool = OfxPluginPool::with_default_limits(Some(PathBuf::from(
        "/nonexistent/missing-editor-ofx-worker",
    )));
    let spec = OfxNodeRenderSpec {
        instance_id: "layer-1:fx-missing".into(),
        layer_id: "layer-1".into(),
        plugin_id: "org.example.missing".into(),
        plugin_name: "Missing Plugin".into(),
        bundle_path: "/nonexistent/missing.ofx.bundle".into(),
        bypassed: false,
        time: 0.0,
        width: 2,
        height: 1,
        parameters: BTreeMap::new(),
    };
    let input = vec![0.1_f32, 0.2, 0.3, 1.0, 0.4, 0.5, 0.6, 1.0];
    let mut output = vec![0.0_f32; input.len()];

    let outcome = pool
        .apply_effect_rgba_f32(&spec, &input, &mut output)
        .expect("spawn failure must bypass instead of returning Err");
    assert_eq!(outcome, OfxRenderOutcome::CrashedAndBypassed);
    assert_eq!(output, input);
    assert_eq!(pool.stats().total_crashes, 1);
    assert!(matches!(
        pool.instance_state("layer-1:fx-missing"),
        Some(OfxSlotState::Crashed { crash_count: 1, .. })
    ));
    let events = pool.drain_crash_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].instance_id, "layer-1:fx-missing");
    assert_eq!(events[0].plugin_id, "org.example.missing");

    let mut output2 = vec![0.0_f32; input.len()];
    let outcome2 = pool
        .apply_effect_rgba_f32(&spec, &input, &mut output2)
        .expect("subsequent frame stays bypassed");
    assert_eq!(outcome2, OfxRenderOutcome::Bypassed);
    assert_eq!(output2, input);
    assert!(pool.crash_events().is_empty());

    let mut strict_out = vec![0.0_f32; input.len()];
    let strict_err = pool
        .apply_effect_rgba_f32_strict(&spec, &input, &mut strict_out)
        .expect_err("strict export must reject failed OFX plugin");
    assert!(strict_err.to_string().contains("failed"));

    let mut bypassed_spec = spec;
    bypassed_spec.bypassed = true;
    let bypassed_res = pool
        .apply_effect_rgba_f32_strict(&bypassed_spec, &input, &mut strict_out)
        .expect("disabled OFX plugin bypasses cleanly in strict export");
    assert_eq!(bypassed_res, OfxRenderOutcome::Bypassed);
}

#[test]
fn wasm_trap_bypasses_in_preview_but_fails_loudly_in_strict_export() {
    let limits = WasmPoolLimits {
        max_instances: 4,
        sandbox: WasmSandboxLimits {
            max_fuel_per_frame: 1_000,
            ..WasmSandboxLimits::for_4k()
        },
    };
    let mut pool = WasmPluginPool::new(limits).expect("wasm pool");
    let (w, h) = (64u32, 64u32);
    let input = vec![0.5_f32; (w * h * 4) as usize];
    let mut output = vec![0.0_f32; input.len()];
    let spec = WasmNodeRenderSpec {
        instance_id: "layer-1:wasm-trap".into(),
        plugin_id: BUILTIN_WASM_TINT_GAIN_ID.into(),
        bypassed: false,
        time_sec: 0.0,
        width: w,
        height: h,
        parameters: BTreeMap::new(),
    };

    let preview = pool
        .apply_rgba_f32(&spec, &input, &mut output)
        .expect("preview must bypass trap");
    assert!(matches!(
        preview,
        WasmRenderOutcome::TrappedAndBypassed { .. }
    ));
    assert_eq!(output, input);

    let mut strict_out = vec![0.0_f32; input.len()];
    let err = pool
        .apply_rgba_f32_strict(&spec, &input, &mut strict_out)
        .expect_err("strict export must fail on trapped WASM plugin");
    assert!(
        err.to_string().to_lowercase().contains("fuel")
            || err.to_string().to_lowercase().contains("trap")
    );

    let mut bypassed_spec = spec;
    bypassed_spec.bypassed = true;
    let bypassed = pool
        .apply_rgba_f32_strict(&bypassed_spec, &input, &mut strict_out)
        .expect("disabled WASM plugin bypasses cleanly in strict export");
    assert_eq!(bypassed, WasmRenderOutcome::Bypassed);
}
