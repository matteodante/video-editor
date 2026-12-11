#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! End-to-end integration tests for the crash-isolated OpenFX 1.5 plugin host inside
//! `editor-engine`'s render-graph supervisor pool.

use editor_core::property_registry::PropertyRegistry;
use editor_engine::render_graph::plugins::{
    OfxNodeRenderSpec, OfxPluginPool, OfxPoolLimits, resolve_ofx_property_binding,
    resolve_ofx_worker_binary,
};
use editor_plugins::ofx::params::OfxParamValue;
use editor_plugins::{
    BUILTIN_OFX_CRASHER_ID, BUILTIN_OFX_GAIN_ID, OfxRenderOutcome, OfxSlotState,
    builtin_ofx_descriptors,
};
use std::collections::BTreeMap;

fn pool_with_resolved_worker(limits: OfxPoolLimits) -> OfxPluginPool {
    let bin = resolve_ofx_worker_binary(None).expect("resolve editor-ofx-worker binary");
    OfxPluginPool::new(limits, Some(bin))
}

#[test]
fn ofx_parameter_descriptors_round_trip_through_property_registry() {
    let descriptors = builtin_ofx_descriptors();
    let gain = descriptors
        .iter()
        .find(|d| d.id == BUILTIN_OFX_GAIN_ID)
        .expect("builtin gain descriptor");

    let mut bound_count = 0usize;
    for param in &gain.parameters {
        let binding = resolve_ofx_property_binding(&gain.id, "ofx-fx-1", param);
        if param.param_type == editor_plugins::OfxParamType::Group {
            assert!(binding.is_none(), "group container has no keyframe lane");
            continue;
        }
        let b = binding.expect("non-group OpenFX param binds cleanly onto PropertyRegistry");
        let canonical = PropertyRegistry::canonical_key(&b.property_id);
        assert_eq!(canonical, b.canonical_key);
        assert_eq!(PropertyRegistry::parse_id(&canonical), Some(b.property_id));
        assert!(
            PropertyRegistry::is_linkable(&canonical),
            "{canonical} must be linkable for keyframing & expressions"
        );
        bound_count += 1;
    }
    assert!(bound_count >= 8, "expected >= 8 bound OpenFX parameters");
}

#[test]
fn render_graph_ofx_pool_isolates_crash_from_unaffected_layers_and_recovers() {
    let mut pool = pool_with_resolved_worker(OfxPoolLimits::default());

    let w = 24u32;
    let h = 16u32;
    let pixels = (w * h * 4) as usize;
    let input_a = vec![0.3_f32; pixels];
    let input_b = vec![0.5_f32; pixels];

    let mut params_a = BTreeMap::new();
    params_a.insert("gain".into(), OfxParamValue::Double(2.0));
    let spec_a = OfxNodeRenderSpec {
        instance_id: "inst-layer-a".into(),
        layer_id: "layer-a".into(),
        plugin_id: BUILTIN_OFX_GAIN_ID.into(),
        plugin_name: "Reference Gain & Tint".into(),
        bundle_path: String::new(),
        bypassed: false,
        time: 0.0,
        width: w,
        height: h,
        parameters: params_a,
    };

    let mut params_b = BTreeMap::new();
    params_b.insert("gain".into(), OfxParamValue::Double(1.5));
    let mut spec_b = OfxNodeRenderSpec {
        instance_id: "inst-layer-b".into(),
        layer_id: "layer-b".into(),
        plugin_id: BUILTIN_OFX_CRASHER_ID.into(),
        plugin_name: "Reference Crasher".into(),
        bundle_path: String::new(),
        bypassed: false,
        time: 0.0,
        width: w,
        height: h,
        parameters: params_b,
    };

    // Both layers render accurately before crash.
    let mut out_a = vec![0.0_f32; pixels];
    let mut out_b = vec![0.0_f32; pixels];
    assert_eq!(
        pool.apply_effect_rgba_f32(&spec_a, &input_a, &mut out_a)
            .expect("layer A"),
        OfxRenderOutcome::Rendered
    );
    assert_eq!(
        pool.apply_effect_rgba_f32(&spec_b, &input_b, &mut out_b)
            .expect("layer B"),
        OfxRenderOutcome::Rendered
    );
    assert!((out_a[0] - 0.6).abs() < 1e-5);
    assert!((out_b[0] - 0.75).abs() < 1e-5);

    // Crash layer B with a genuine OS access violation / SIGSEGV.
    spec_b
        .parameters
        .insert("triggerCrash".into(), OfxParamValue::Boolean(true));
    let mut crashed_b = vec![0.0_f32; pixels];
    let crash_outcome = pool
        .apply_effect_rgba_f32(&spec_b, &input_b, &mut crashed_b)
        .expect("crash must be caught and bypassed");
    assert_eq!(crash_outcome, OfxRenderOutcome::CrashedAndBypassed);
    assert_eq!(
        crashed_b, input_b,
        "crashed layer must receive unmodified input frame"
    );
    assert!(matches!(
        pool.instance_state("inst-layer-b"),
        Some(OfxSlotState::Crashed { crash_count: 1, .. })
    ));

    // Layer A stays 100% healthy and unaffected.
    let mut out_a_after = vec![0.0_f32; pixels];
    assert_eq!(
        pool.apply_effect_rgba_f32(&spec_a, &input_a, &mut out_a_after)
            .expect("layer A unaffected by layer B crash"),
        OfxRenderOutcome::Rendered
    );
    assert!((out_a_after[0] - 0.6).abs() < 1e-5);

    let events = pool.drain_crash_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].layer_id, "layer-b");
    assert_eq!(events[0].instance_id, "inst-layer-b");
    assert_eq!(events[0].plugin_id, BUILTIN_OFX_CRASHER_ID);

    // One-click reload recovers layer B cleanly.
    spec_b.parameters.remove("triggerCrash");
    assert!(
        pool.reload_instance("inst-layer-b")
            .expect("reload crashed instance")
    );
    assert_eq!(
        pool.instance_state("inst-layer-b"),
        Some(&OfxSlotState::Ready)
    );
    let mut recovered_b = vec![0.0_f32; pixels];
    assert_eq!(
        pool.apply_effect_rgba_f32(&spec_b, &input_b, &mut recovered_b)
            .expect("render after reload"),
        OfxRenderOutcome::Rendered
    );
    assert!((recovered_b[0] - 0.75).abs() < 1e-5);
}

#[test]
fn render_graph_ofx_pool_enforces_bounded_worker_limit_and_clean_drop() {
    let mut pool = pool_with_resolved_worker(OfxPoolLimits {
        max_workers: 2,
        max_shm_bytes: 64 * 1024 * 1024,
    });
    let w = 16u32;
    let h = 16u32;
    let input = vec![0.25_f32; (w * h * 4) as usize];
    let mut output = vec![0.0_f32; input.len()];

    for i in 0..3 {
        let spec = OfxNodeRenderSpec {
            instance_id: format!("bounded-{i}"),
            layer_id: format!("layer-{i}"),
            plugin_id: BUILTIN_OFX_GAIN_ID.into(),
            plugin_name: "Reference Gain & Tint".into(),
            bundle_path: String::new(),
            bypassed: false,
            time: 0.0,
            width: w,
            height: h,
            parameters: BTreeMap::new(),
        };
        assert_eq!(
            pool.apply_effect_rgba_f32(&spec, &input, &mut output)
                .expect("bounded render"),
            OfxRenderOutcome::Rendered
        );
    }

    let stats = pool.stats();
    assert_eq!(stats.active_workers, 2, "pool must respect max_workers cap");
    assert_eq!(stats.total_evictions, 1, "oldest worker must be evicted");
    assert!(stats.total_shm_bytes > 0);
    pool.clear();
    assert_eq!(pool.stats().active_workers, 0);
    assert_eq!(pool.stats().total_shm_bytes, 0);
}
