use super::*;
use crate::color::bt2020_to_bt709;
use crate::device::Gpu;
use wgpu::util::DeviceExt;

#[test]
fn pq_matches_the_st2084_anchor_points() {
    for (nits, signal) in [
        (100.0, 0.508_078),
        (203.0, 0.580_690),
        (1000.0, 0.751_827),
        (10_000.0, 1.0),
    ] {
        let e = pq_inverse_eotf(nits / 10_000.0);
        assert!(
            (e - signal).abs() < 2e-6,
            "{nits} cd/m²: {e} against {signal}"
        );
        assert!((pq_eotf(e) * 10_000.0 - nits).abs() < 1e-9 * nits.max(1.0) * 1e3);
    }
    assert_eq!(pq_eotf(0.0), 0.0);
}

#[test]
fn hlg_matches_bt2100_and_puts_75_percent_on_reference_white() {
    assert!((hlg_oetf(1.0 / 12.0) - 0.5).abs() < 1e-12);
    assert!((hlg_oetf(1.0) - 1.0).abs() < 1e-7);
    for e in [0.0, 0.1, 0.5, 0.6, 0.75, 0.9, 1.0] {
        assert!((hlg_oetf(hlg_inverse_oetf(e)) - e).abs() < 1e-12, "{e}");
    }
    let grey = hlg_inverse_oetf(0.75);
    let nits = hlg_ootf_nits([grey; 3], SOURCE_PEAK_NITS)[0];
    assert!(
        (nits - REFERENCE_WHITE_NITS).abs() < 1.5,
        "75% HLG shows {nits} cd/m²"
    );
    assert!((hlg_ootf_nits([1.0; 3], 1000.0)[0] - 1000.0).abs() < 1e-9);
}

#[test]
fn the_bt2390_eetf_keeps_the_low_end_and_lands_the_peak() {
    let src = pq_inverse_eotf(SOURCE_PEAK_NITS / 1e4);
    let dst = pq_inverse_eotf(REFERENCE_WHITE_NITS / 1e4);
    assert!((bt2390_eetf(src, SOURCE_PEAK_NITS, REFERENCE_WHITE_NITS) - dst).abs() < 1e-12);
    let low = pq_inverse_eotf(20.0 / 1e4);
    assert!((bt2390_eetf(low, SOURCE_PEAK_NITS, REFERENCE_WHITE_NITS) - low).abs() < 1e-12);
    let mut last = 0.0;
    for i in 0..=1000 {
        let out = bt2390_eetf(
            src * i as f64 / 1000.0,
            SOURCE_PEAK_NITS,
            REFERENCE_WHITE_NITS,
        );
        assert!(out >= last - 1e-15, "the EETF must not decrease");
        last = out;
    }
}

#[test]
fn hdr_to_sdr_puts_reference_white_below_one_and_keeps_greys_neutral() {
    let to_709 = bt2020_to_bt709();
    let white = pq_inverse_eotf(REFERENCE_WHITE_NITS / 1e4);
    let sdr = hdr_to_sdr([white; 3], false, to_709);
    // Reference white sits above the EETF knee (75 cd/m² for a 1,000 to 203 cd/m² compression): it shows a little
    // under SDR white, at code 0.898, leaving room for the highlights.
    assert!(sdr[0] > 0.85 && sdr[0] < 0.95, "{sdr:?}");
    assert!((sdr[0] - sdr[1]).abs() < 1e-9 && (sdr[1] - sdr[2]).abs() < 1e-9);
    let peak = hdr_to_sdr([pq_inverse_eotf(0.1); 3], false, to_709);
    assert!(
        (peak[0] - 1.0).abs() < 1e-9,
        "the mastering peak shows as SDR white: {peak:?}"
    );
    let hlg_white = hdr_to_sdr([0.75; 3], true, to_709);
    assert!(
        (hlg_white[0] - sdr[0]).abs() < 0.01,
        "75% HLG {hlg_white:?} against PQ 203 {sdr:?}"
    );
    // A saturated BT.2020 green outside BT.709 comes back inside the gamut, not clipped per channel.
    let green = hdr_to_sdr([0.3, 0.55, 0.3], false, to_709);
    assert!(
        green.iter().all(|c| (0.0..=1.0).contains(c)) && green[1] > green[0] && green[1] > green[2]
    );
}

fn run_wgsl(gpu: &Gpu, body: &str, inputs: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let source = format!(
        "{HDR_WGSL}\n@group(0) @binding(0) var<storage, read> inputs: array<vec4<f32>>;\n\
         @group(0) @binding(1) var<storage, read_write> outputs: array<vec4<f32>>;\n\
         @compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {{\n\
         let i = id.x;\nif i >= arrayLength(&inputs) {{ return; }}\nlet v = inputs[i];\n{body}\n}}\n"
    );
    let device = &gpu.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("hdr oracle"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("hdr oracle"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bytes: Vec<u8> = inputs
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("hdr oracle in"),
        contents: &bytes,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let size = bytes.len() as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hdr oracle out"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hdr oracle readback"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("hdr oracle"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((inputs.len() as u32).div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, size);
    gpu.queue.submit([encoder.finish()]);
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let data = readback.slice(..).get_mapped_range().expect("mapped");
    let (words, _) = data.as_chunks::<4>();
    words
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px.map(f32::from_le_bytes))
        .collect()
}

fn rows_wgsl(m: [[f64; 3]; 3]) -> String {
    let row = |r: [f64; 3]| format!("vec3<f32>({:.9}, {:.9}, {:.9})", r[0], r[1], r[2]);
    format!("{}, {}, {}", row(m[0]), row(m[1]), row(m[2]))
}

fn worst(pairs: impl Iterator<Item = (f64, f64)>) -> f64 {
    pairs
        .map(|(gpu, oracle)| (gpu - oracle).abs())
        .fold(0.0, f64::max)
}

/// The WGSL transfer functions against their f64 oracles, on f32 storage buffers (no texture rounding in between):
/// PQ in the signal domain and in luminance as a fraction of 10,000 cd/m², HLG in signal and normalized scene light,
/// the EETF in the PQ signal domain, the SDR rendering in display code values, all within 1e-4.
#[test]
fn the_wgsl_transfer_functions_match_their_f64_oracles_within_1e_4() {
    let gpu = Gpu::new(true).expect("the GPU");
    let n = 4097;
    let inputs: Vec<[f32; 4]> = (0..n)
        .map(|i| [i as f32 / (n - 1) as f32, 0.0, 0.0, 0.0])
        .collect();
    let out = run_wgsl(
        &gpu,
        "outputs[i] = vec4<f32>(pq_eotf(v.x), pq_inverse_eotf(v.x), hlg_oetf(v.x), hlg_inverse_oetf(v.x));",
        &inputs,
    );
    let xs = inputs.iter().map(|i| f64::from(i[0]));
    let pairs = |k: usize, f: fn(f64) -> f64| {
        out.iter()
            .zip(xs.clone())
            .map(move |(o, x)| (f64::from(o[k]), f(x)))
            .collect::<Vec<_>>()
    };
    for (k, name, f) in [
        (0, "pq_eotf", pq_eotf as fn(f64) -> f64),
        (1, "pq_inverse_eotf", pq_inverse_eotf),
        (2, "hlg_oetf", hlg_oetf),
        (3, "hlg_inverse_oetf", hlg_inverse_oetf),
    ] {
        let w = worst(pairs(k, f).into_iter());
        assert!(w < 1e-4, "{name}: worst error {w}");
    }

    let to_709 = bt2020_to_bt709();
    let rows = rows_wgsl(to_709);
    let colours: Vec<[f32; 4]> = (0..1200)
        .map(|i| {
            let t = i as f32 / 1199.0;
            let hlg = if i % 2 == 0 { 0.0 } else { 1.0 };
            [hlg, t, (t * 0.73 + 0.11) % 1.0, (1.0 - t * 0.9).max(0.0)]
        })
        .collect();
    let body = format!(
        "let sdr = hdr_to_sdr(v.yzw, v.x > 0.5, {rows});\n\
         outputs[i] = vec4<f32>(sdr, bt2390_eetf(v.y, SOURCE_PEAK_NITS, REFERENCE_WHITE_NITS));"
    );
    let out = run_wgsl(&gpu, &body, &colours);
    let mut worst_sdr: f64 = 0.0;
    let mut worst_eetf: f64 = 0.0;
    for (o, c) in out.iter().zip(&colours) {
        let signal = [f64::from(c[1]), f64::from(c[2]), f64::from(c[3])];
        let sdr = hdr_to_sdr(signal, c[0] > 0.5, to_709);
        for k in 0..3 {
            worst_sdr = worst_sdr.max((f64::from(o[k]) - sdr[k]).abs());
        }
        let eetf = bt2390_eetf(signal[0], SOURCE_PEAK_NITS, REFERENCE_WHITE_NITS);
        worst_eetf = worst_eetf.max((f64::from(o[3]) - eetf).abs());
    }
    assert!(worst_eetf < 1e-4, "bt2390_eetf: worst error {worst_eetf}");
    assert!(worst_sdr < 1e-4, "hdr_to_sdr: worst error {worst_sdr}");

    let body = format!("outputs[i] = vec4<f32>(pq_to_extended_linear(v.yzw, {rows}), 0.0);");
    let out = run_wgsl(&gpu, &body, &colours);
    // Compared in the PQ luminance domain (1.0 = 10,000 cd/m²) like `pq_eotf`, where the extended range's 49.3 is 1.0.
    let scale = REFERENCE_WHITE_NITS / 10_000.0;
    let mut worst_ext: f64 = 0.0;
    for (o, c) in out.iter().zip(&colours) {
        let ext =
            pq_to_extended_linear([f64::from(c[1]), f64::from(c[2]), f64::from(c[3])], to_709);
        for k in 0..3 {
            worst_ext = worst_ext.max((f64::from(o[k]) - ext[k]).abs() * scale);
        }
    }
    assert!(
        worst_ext < 1e-4,
        "pq_to_extended_linear: worst error {worst_ext}"
    );
}
