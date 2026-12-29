#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_gpu::effect_chain::{COLOR_BATCH, EFFECT_SHADERS, LOOK_PASS};
use editor_gpu::effects::blur::{
    BLUR_UNIFORM_BYTES, BLUR_WGSL, VELOCITY_UNIFORM_BYTES, VELOCITY_WGSL,
};
use editor_gpu::effects::liquify::{LIQUIFY_UNIFORM_BYTES, LIQUIFY_WGSL};
use editor_gpu::effects::mesh_warp::{MESH_WARP_UNIFORM_BYTES, MESH_WARP_WGSL};
use editor_gpu::effects::particles::{
    PARTICLES_COMPOSITE_WGSL, PARTICLES_RENDER_WGSL, PARTICLES_SIM_WGSL, ParticleCompositeUniforms,
    ParticleRenderUniforms, ParticleSimUniforms, ParticleStateGpu,
};
use editor_gpu::effects::puppet::{PUPPET_MESH_WGSL, PUPPET_UNIFORM_BYTES};
use editor_gpu::scene3d::gltf_pbr::PBR_LIT_WGSL;
use editor_gpu::scene3d::lights::{
    DRAW_UNIFORM_BYTES, LIGHT_ENTRY_BYTES, SCENE_LIGHT_UNIFORM_BYTES, SHADOW_MAP_WGSL,
    SHADOW_UNIFORM_BYTES,
};
use editor_gpu::scene3d::mipmap::{MIP_DOWNSAMPLE_WGSL, MIP_UNIFORM_BYTES};
use editor_gpu::scene3d::motion_blur::{ACCUM3D_UNIFORM_BYTES, ACCUM3D_WGSL};
use editor_gpu::scene3d::sky::{SKY_UNIFORM_BYTES, SKY3D_WGSL};
use editor_gpu::scene3d::{
    DOF_BOKEH_WGSL, DOF_UNIFORM_BYTES, QUAD3D_BLEND_WGSL, QUAD3D_UNIFORM_BYTES, QUAD3D_WGSL,
    WIREFRAME_UNIFORM_BYTES, WIREFRAME3D_WGSL,
};
use editor_gpu::styles::SHADERS as STYLE_SHADERS;
use editor_gpu::transitions::SHADERS as TRANSITION_SHADERS;
use editor_gpu::working::{FLOAT32_MARKER, WorkingFormat, shader_source};
use naga::valid::{Capabilities, ValidationFlags, Validator};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn collect_wgsl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("read wgsl dir");
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_wgsl_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("wgsl") {
            out.push(path);
        }
    }
}

fn validate_uniform_layouts(id: &str, source: &str, declared_uniform_size: u64) {
    assert_eq!(
        declared_uniform_size % 16,
        0,
        "shader `{id}` uniform_size {declared_uniform_size} must be 16-byte aligned"
    );
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("WGSL parse failure in `{id}`: {}", e.emit_to_string(source)));
    Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("WGSL validate failure in `{id}`: {e:?}"));

    let mut layouter = naga::proc::Layouter::default();
    layouter
        .update(module.to_ctx())
        .unwrap_or_else(|e| panic!("naga layouter failed for `{id}`: {e:?}"));

    for (_, var) in module.global_variables.iter() {
        if var.space == naga::AddressSpace::Uniform {
            let layout = layouter[var.ty];
            assert!(
                u64::from(layout.size) <= declared_uniform_size,
                "shader `{id}` uniform struct size {} exceeds declared uniform_size {}",
                layout.size,
                declared_uniform_size
            );
            assert!(
                declared_uniform_size == 0 || layout.size > 0,
                "shader `{id}` uniform buffer has zero size"
            );
        }
    }
}

fn is_assembled_wgsl_fragment(src_dir: &Path, file: &Path) -> bool {
    let Ok(rel) = file.strip_prefix(src_dir) else {
        return false;
    };
    let rel = rel.to_string_lossy().replace('\\', "/");
    rel.starts_with("effect_chain/wgsl/") || rel.starts_with("transitions/wgsl/")
}

fn collect_all_assembled_wgsl_sources() -> Vec<(String, String)> {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_wgsl_files(&src_dir, &mut files);
    files.sort();

    // Verify every non-prelude WGSL fragment under effect_chain/wgsl and transitions/wgsl
    // is registered in EFFECT_SHADERS / COLOR_BATCH / LOOK_PASS / TRANSITION_SHADERS.
    let effect_ids: std::collections::HashSet<&str> = EFFECT_SHADERS
        .iter()
        .map(|s| s.id)
        .chain(["color-batch", "look-pass"])
        .collect();
    let transition_ids: std::collections::HashSet<&str> =
        TRANSITION_SHADERS.iter().map(|s| s.id).collect();

    let mut shaders = Vec::new();
    for shader in EFFECT_SHADERS {
        shaders.push((
            format!("effect_chain/{}", shader.id),
            shader.source.to_owned(),
        ));
    }
    shaders.push((
        "effect_chain/color-batch".to_owned(),
        COLOR_BATCH.to_owned(),
    ));
    shaders.push(("effect_chain/look-pass".to_owned(), LOOK_PASS.to_owned()));
    for shader in TRANSITION_SHADERS {
        shaders.push((
            format!("transitions/{}", shader.id),
            shader.source.to_owned(),
        ));
    }

    for file in &files {
        let rel = file
            .strip_prefix(&src_dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if is_assembled_wgsl_fragment(&src_dir, file) {
            let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem.starts_with("prelude_") {
                continue;
            }
            if rel.starts_with("effect_chain/wgsl/") {
                assert!(
                    effect_ids.contains(stem),
                    "unregistered effect WGSL fragment `{rel}`"
                );
            } else if rel.starts_with("transitions/wgsl/") {
                assert!(
                    transition_ids.contains(stem),
                    "unregistered transition WGSL fragment `{rel}`"
                );
            }
            continue;
        }
        let source = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        shaders.push((rel, source));
    }

    shaders
}

#[test]
fn all_repo_wgsl_shaders_validate_on_cpu_under_one_second() {
    let shaders = collect_all_assembled_wgsl_sources();
    assert!(
        shaders.len() >= 85,
        "expected >= 85 assembled WGSL shaders, found {}",
        shaders.len()
    );

    let started = Instant::now();
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    for (label, source) in &shaders {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("parse {label}: {}", e.emit_to_string(source)));
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("validate {label}: {e:?}"));
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed.as_secs_f64() < 1.0,
        "CPU naga validation of {} WGSL shaders took {:.3}s (>= 1.0s limit)",
        shaders.len(),
        elapsed.as_secs_f64()
    );
}

#[test]
fn every_float32_shader_variant_validates_on_cpu() {
    let shaders = collect_all_assembled_wgsl_sources();
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let mut marked = 0;
    for (label, source) in &shaders {
        if !source.contains(FLOAT32_MARKER) {
            continue;
        }
        marked += 1;
        let float32 = shader_source(WorkingFormat::Float32, source);
        assert_ne!(
            float32.as_ref(),
            source.as_str(),
            "{label} has a marker that changes nothing"
        );
        let module = naga::front::wgsl::parse_str(&float32)
            .unwrap_or_else(|e| panic!("parse float32 {label}: {}", e.emit_to_string(&float32)));
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("validate float32 {label}: {e:?}"));
    }
    assert!(
        marked >= 20,
        "only {marked} WGSL shaders carry float32 variants"
    );
}

#[test]
fn effect_and_transition_uniform_buffers_match_naga_layout_and_alignment() {
    for shader in EFFECT_SHADERS {
        validate_uniform_layouts(shader.id, shader.source, shader.uniform_size);
    }
    for shader in TRANSITION_SHADERS {
        validate_uniform_layouts(shader.id, shader.source, shader.uniform_size);
    }
}

#[test]
fn style_uniform_buffers_are_exactly_their_wgsl_structs() {
    for shader in STYLE_SHADERS {
        validate_uniform_layouts(shader.id, shader.source, shader.uniform_size);
        let module = naga::front::wgsl::parse_str(shader.source).unwrap();
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).unwrap();
        let sizes: Vec<u64> = module
            .global_variables
            .iter()
            .filter(|(_, var)| var.space == naga::AddressSpace::Uniform)
            .map(|(_, var)| u64::from(layouter[var.ty].size))
            .collect();
        assert_eq!(
            sizes,
            [shader.uniform_size],
            "shader `{}` packs {} uniform bytes",
            shader.id,
            shader.uniform_size
        );
    }
}

#[test]
fn particle_wgsl_uniform_and_storage_layouts_match_rust_repr_c() {
    let sim_size = std::mem::size_of::<ParticleSimUniforms>() as u64;
    let render_size = std::mem::size_of::<ParticleRenderUniforms>() as u64;
    let comp_size = std::mem::size_of::<ParticleCompositeUniforms>() as u64;
    let state_size = std::mem::size_of::<ParticleStateGpu>() as u64;

    assert_eq!(state_size, 64);
    assert_eq!(state_size % 16, 0);

    validate_uniform_layouts("particles_sim", PARTICLES_SIM_WGSL, sim_size);
    validate_uniform_layouts("particles_render", PARTICLES_RENDER_WGSL, render_size);
    validate_uniform_layouts("particles_composite", PARTICLES_COMPOSITE_WGSL, comp_size);

    for (id, src, expected_u) in [
        ("particles_sim", PARTICLES_SIM_WGSL, sim_size),
        ("particles_render", PARTICLES_RENDER_WGSL, render_size),
        ("particles_composite", PARTICLES_COMPOSITE_WGSL, comp_size),
    ] {
        let module = naga::front::wgsl::parse_str(src).unwrap();
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).unwrap();
        let uniform_sizes: Vec<u64> = module
            .global_variables
            .iter()
            .filter(|(_, var)| var.space == naga::AddressSpace::Uniform)
            .map(|(_, var)| u64::from(layouter[var.ty].size))
            .collect();
        assert_eq!(
            uniform_sizes,
            [expected_u],
            "shader `{id}` uniform layout must match Rust #[repr(C)] size"
        );
        for (handle, ty) in module.types.iter() {
            if ty.name.as_deref() == Some("ParticleState") {
                let layout = layouter[handle];
                assert_eq!(
                    u64::from(layout.size),
                    state_size,
                    "shader `{id}` ParticleState size mismatch"
                );
                assert_eq!(layout.alignment.round_up(1), 16);
            }
        }
    }
}

#[test]
fn warp_shader_uniform_buffers_match_naga_layout_and_float32_variants() {
    let warp_shaders = [
        ("puppet_mesh", PUPPET_MESH_WGSL, PUPPET_UNIFORM_BYTES),
        ("mesh_warp", MESH_WARP_WGSL, MESH_WARP_UNIFORM_BYTES),
        ("liquify", LIQUIFY_WGSL, LIQUIFY_UNIFORM_BYTES),
    ];
    for (id, source, uniform_size) in warp_shaders {
        validate_uniform_layouts(id, source, uniform_size);
        let f32_src = shader_source(WorkingFormat::Float32, source);
        validate_uniform_layouts(&format!("{id}_float32"), &f32_src, uniform_size);
        let module = naga::front::wgsl::parse_str(source).unwrap();
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).unwrap();
        let sizes: Vec<u64> = module
            .global_variables
            .iter()
            .filter(|(_, var)| var.space == naga::AddressSpace::Uniform)
            .map(|(_, var)| u64::from(layouter[var.ty].size))
            .collect();
        assert_eq!(
            sizes,
            [uniform_size],
            "warp shader `{id}` packs {uniform_size} uniform bytes"
        );
    }
}

fn assert_wgsl_struct_layout(
    id: &str,
    module: &naga::Module,
    struct_name: &str,
    expected_span: u64,
    expected_members: &[(&str, u32)],
) {
    assert_eq!(
        expected_span % 16,
        0,
        "shader `{id}` struct `{struct_name}` span {expected_span} must be 16-byte aligned"
    );
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(module.to_ctx()).unwrap();
    let (handle, ty) = module
        .types
        .iter()
        .find(|(_, ty)| ty.name.as_deref() == Some(struct_name))
        .unwrap_or_else(|| panic!("shader `{id}` missing struct `{struct_name}`"));
    let layout = layouter[handle];
    assert_eq!(
        u64::from(layout.size),
        expected_span,
        "shader `{id}` struct `{struct_name}` naga size != Rust packed size"
    );
    let naga::TypeInner::Struct { members, span } = &ty.inner else {
        panic!("shader `{id}` type `{struct_name}` is not a struct");
    };
    assert_eq!(
        u64::from(*span),
        expected_span,
        "shader `{id}` struct `{struct_name}` span != Rust packed size"
    );
    let actual: Vec<(&str, u32)> = members
        .iter()
        .map(|m| (m.name.as_deref().unwrap_or(""), m.offset))
        .collect();
    assert_eq!(
        actual, expected_members,
        "shader `{id}` struct `{struct_name}` member offsets diverged from Rust packing"
    );
}

#[test]
fn scene3d_and_blur_uniform_buffers_match_naga_layout_and_offsets() {
    // 1. pbr_lit.wgsl carries two uniform buffers (`SceneLightUniforms` + `DrawUniforms`) and nested `LightEntry`.
    for (tag, src) in [
        ("pbr_lit", PBR_LIT_WGSL.to_owned()),
        (
            "pbr_lit_float32",
            shader_source(WorkingFormat::Float32, PBR_LIT_WGSL).into_owned(),
        ),
    ] {
        let module = naga::front::wgsl::parse_str(&src)
            .unwrap_or_else(|e| panic!("parse {tag}: {}", e.emit_to_string(&src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("validate {tag}: {e:?}"));
        assert_wgsl_struct_layout(
            tag,
            &module,
            "LightEntry",
            LIGHT_ENTRY_BYTES,
            &[
                ("pos_kind", 0),
                ("dir_intensity", 16),
                ("color_falloff", 32),
                ("attenuation_cone", 48),
                ("shadow_params", 64),
                ("shadow_pcss", 80),
                ("shadow_vp", 96),
            ],
        );
        assert_wgsl_struct_layout(
            tag,
            &module,
            "SceneLightUniforms",
            SCENE_LIGHT_UNIFORM_BYTES,
            &[
                ("view_proj", 0),
                ("eye_and_ibl", 64),
                ("counts_and_atlas", 80),
                ("shading_flags", 96),
                ("fog_color_mode", 112),
                ("fog_params", 128),
                ("lights", 144),
            ],
        );
        assert_wgsl_struct_layout(
            tag,
            &module,
            "DrawUniforms",
            DRAW_UNIFORM_BYTES,
            &[
                ("model", 0),
                ("normal_matrix", 64),
                ("base_color", 128),
                ("pbr_params", 144),
                ("emissive_cutoff", 160),
                ("flags", 176),
                ("surface_params", 192),
                ("crop_bounds", 208),
                ("crop_feather", 224),
            ],
        );
    }

    // 2. Single-uniform Scene3D & optical-flow blur shaders (both Float16 and Float32 variants).
    type SingleUniformCase<'a> = (&'a str, &'a str, &'a str, u64, &'a [(&'a str, u32)]);
    let single_uniform_cases: &[SingleUniformCase<'_>] = &[
        (
            "sky3d",
            SKY3D_WGSL,
            "SkyUniforms",
            SKY_UNIFORM_BYTES,
            &[
                ("inv_view_proj", 0),
                ("color_kind", 64),
                ("top_intensity", 80),
                ("bottom_rot", 96),
                ("flags", 112),
            ],
        ),
        (
            "accum3d",
            ACCUM3D_WGSL,
            "Accum3dUniforms",
            ACCUM3D_UNIFORM_BYTES,
            &[("params", 0)],
        ),
        (
            "dof_bokeh",
            DOF_BOKEH_WGSL,
            "DofUniforms",
            DOF_UNIFORM_BYTES,
            &[("size_and_planes", 0), ("lens", 16), ("flags", 32)],
        ),
        (
            "quad3d",
            QUAD3D_WGSL,
            "QuadUniforms",
            QUAD3D_UNIFORM_BYTES,
            &[
                ("mvp", 0),
                ("model", 64),
                ("uv_rect", 128),
                ("size_and_params", 144),
                ("flags", 160),
                ("eye_and_fog_mode", 176),
                ("fog_color_start", 192),
                ("fog_end_density", 208),
            ],
        ),
        (
            "quad3d_blend",
            QUAD3D_BLEND_WGSL,
            "QuadUniforms",
            QUAD3D_UNIFORM_BYTES,
            &[
                ("mvp", 0),
                ("model", 64),
                ("uv_rect", 128),
                ("size_and_params", 144),
                ("flags", 160),
                ("eye_and_fog_mode", 176),
                ("fog_color_start", 192),
                ("fog_end_density", 208),
            ],
        ),
        (
            "mip_downsample",
            MIP_DOWNSAMPLE_WGSL,
            "MipParams",
            MIP_UNIFORM_BYTES,
            &[("dst_size", 0)],
        ),
        (
            "shadow_map",
            SHADOW_MAP_WGSL,
            "ShadowUniforms",
            SHADOW_UNIFORM_BYTES,
            &[("mvp", 0), ("crop_bounds", 64)],
        ),
        (
            "wireframe3d",
            WIREFRAME3D_WGSL,
            "WireframeUniforms",
            WIREFRAME_UNIFORM_BYTES,
            &[("view_proj", 0)],
        ),
        (
            "blur_velocity",
            VELOCITY_WGSL,
            "U",
            VELOCITY_UNIFORM_BYTES,
            &[
                ("fw", 0),
                ("fh", 4),
                ("mode", 8),
                ("pad", 12),
                ("rx", 16),
                ("ry", 20),
                ("sigma", 24),
                ("phase", 28),
            ],
        ),
        (
            "blur_gather",
            BLUR_WGSL,
            "U",
            BLUR_UNIFORM_BYTES,
            &[
                ("W", 0),
                ("H", 4),
                ("fw", 8),
                ("fh", 12),
                ("tw", 16),
                ("th", 20),
                ("T", 24),
                ("pad", 28),
                ("rx", 32),
                ("ry", 36),
                ("half", 40),
                ("maxR", 44),
                ("step", 48),
                ("maxTaps", 52),
                ("weight", 56),
                ("pad2", 60),
            ],
        ),
    ];

    for &(id, source, struct_name, uniform_size, members) in single_uniform_cases {
        validate_uniform_layouts(id, source, uniform_size);
        let module = naga::front::wgsl::parse_str(source).unwrap();
        assert_wgsl_struct_layout(id, &module, struct_name, uniform_size, members);
        if source.contains(FLOAT32_MARKER) {
            let f32_src = shader_source(WorkingFormat::Float32, source);
            let f32_id = format!("{id}_float32");
            validate_uniform_layouts(&f32_id, &f32_src, uniform_size);
            let f32_module = naga::front::wgsl::parse_str(&f32_src).unwrap();
            assert_wgsl_struct_layout(&f32_id, &f32_module, struct_name, uniform_size, members);
        }
    }
}

#[test]
fn new_and_modified_shaders_translate_cleanly_to_dx12_hlsl() {
    let mut shaders: Vec<(String, &str)> = vec![
        ("pbr_lit".into(), PBR_LIT_WGSL),
        ("sky3d".into(), SKY3D_WGSL),
        ("accum3d".into(), ACCUM3D_WGSL),
        ("dof_bokeh".into(), DOF_BOKEH_WGSL),
        ("quad3d".into(), QUAD3D_WGSL),
        ("quad3d_blend".into(), QUAD3D_BLEND_WGSL),
        ("mip_downsample".into(), MIP_DOWNSAMPLE_WGSL),
        ("shadow_map".into(), SHADOW_MAP_WGSL),
        ("wireframe3d".into(), WIREFRAME3D_WGSL),
        ("blur_velocity".into(), VELOCITY_WGSL),
        ("blur_gather".into(), BLUR_WGSL),
        (
            "flow_interpolate".into(),
            include_str!("../src/effects/wgsl/flow_interpolate.wgsl"),
        ),
        (
            "flow_interpolate_unfiltered".into(),
            include_str!("../src/effects/wgsl/flow_interpolate_unfiltered.wgsl"),
        ),
        ("color-batch".into(), COLOR_BATCH),
        ("look-pass".into(), LOOK_PASS),
    ];
    for shader in EFFECT_SHADERS {
        shaders.push((shader.id.into(), shader.source));
    }
    for shader in TRANSITION_SHADERS {
        shaders.push((format!("transition-{}", shader.id), shader.source));
    }

    for sm in [
        naga::back::hlsl::ShaderModel::V5_1,
        naga::back::hlsl::ShaderModel::V6_0,
    ] {
        let options = naga::back::hlsl::Options {
            shader_model: sm,
            ..Default::default()
        };
        let pipeline_options = naga::back::hlsl::PipelineOptions::default();

        let translate = |tag: &str, src: &str| {
            let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| {
                panic!("WGSL parse failed for `{tag}`: {}", e.emit_to_string(src))
            });
            let info = Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("WGSL validate failed for `{tag}`: {e:?}"));
            let mut hlsl_out = String::new();
            let mut writer =
                naga::back::hlsl::Writer::new(&mut hlsl_out, &options, &pipeline_options);
            writer
                .write(&module, &info, None)
                .unwrap_or_else(|e| panic!("DX12 HLSL ({sm:?}) codegen failed for `{tag}`: {e:?}"));
            assert!(
                !hlsl_out.trim().is_empty(),
                "DX12 HLSL ({sm:?}) output for `{tag}` must not be empty"
            );
        };

        for (id, src) in &shaders {
            translate(id, src);
            if src.contains(FLOAT32_MARKER) {
                let f32_src = shader_source(WorkingFormat::Float32, src);
                translate(&format!("{id}_float32"), &f32_src);
            }
        }
    }
}
