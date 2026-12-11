#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_gpu::effect_chain::EFFECT_SHADERS;
use editor_gpu::effects::liquify::{LIQUIFY_UNIFORM_BYTES, LIQUIFY_WGSL};
use editor_gpu::effects::mesh_warp::{MESH_WARP_UNIFORM_BYTES, MESH_WARP_WGSL};
use editor_gpu::effects::particles::{
    PARTICLES_COMPOSITE_WGSL, PARTICLES_RENDER_WGSL, PARTICLES_SIM_WGSL, ParticleCompositeUniforms,
    ParticleRenderUniforms, ParticleSimUniforms, ParticleStateGpu,
};
use editor_gpu::effects::puppet::{PUPPET_MESH_WGSL, PUPPET_UNIFORM_BYTES};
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

#[test]
fn all_repo_wgsl_shaders_validate_on_cpu_under_one_second() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_wgsl_files(&src_dir, &mut files);
    files.sort();
    assert!(
        files.len() >= 75,
        "expected >= 75 .wgsl shaders under {}, found {}",
        src_dir.display(),
        files.len()
    );

    let started = Instant::now();
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    for file in &files {
        let source = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("parse {}: {}", file.display(), e.emit_to_string(&source)));
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("validate {}: {e:?}", file.display()));
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed.as_secs_f64() < 1.0,
        "CPU naga validation of {} WGSL files took {:.3}s (>= 1.0s limit)",
        files.len(),
        elapsed.as_secs_f64()
    );
}

#[test]
fn every_float32_shader_variant_validates_on_cpu() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_wgsl_files(&src_dir, &mut files);
    files.sort();
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let mut marked = 0;
    for file in &files {
        let source = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        if !source.contains(FLOAT32_MARKER) {
            continue;
        }
        marked += 1;
        let float32 = shader_source(WorkingFormat::Float32, &source);
        assert_ne!(
            float32,
            source,
            "{} has a marker that changes nothing",
            file.display()
        );
        let module = naga::front::wgsl::parse_str(&float32).unwrap_or_else(|e| {
            panic!(
                "parse float32 {}: {}",
                file.display(),
                e.emit_to_string(&float32)
            )
        });
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("validate float32 {}: {e:?}", file.display()));
    }
    assert!(
        marked >= 20,
        "only {marked} WGSL files carry float32 variants"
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
