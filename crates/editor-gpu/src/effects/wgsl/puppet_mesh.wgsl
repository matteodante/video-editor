// Puppet Pin deformed triangle mesh renderer with per-vertex overlap Z-depth
// and premultiplied-space bilinear filtering for fringe-free alpha edges.

struct PuppetUniforms {
    // xy: target canvas dimensions (width, height); z: min overlap_z; w: inv overlap_z span
    canvas_and_depth: vec4<f32>,
    // x: opacity (0..1); y: alpha_cutoff; z: output_premultiplied (1.0 or 0.0); w: unused
    params: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: PuppetUniforms;
@group(1) @binding(0) var base_tex: texture_2d<f32>;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) overlap_z: f32,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_mesh(v: VsIn) -> VsOut {
    let canvas = max(u.canvas_and_depth.xy, vec2<f32>(1.0));
    let ndc_x = (v.pos.x / canvas.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (v.pos.y / canvas.y) * 2.0;
    // Higher overlap_z = closer to camera (smaller NDC depth under LessEqual).
    let z_norm = clamp((v.overlap_z - u.canvas_and_depth.z) * u.canvas_and_depth.w, 0.0, 1.0);
    let ndc_z = 0.95 - 0.90 * z_norm;

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, ndc_z, 1.0);
    out.uv = v.uv;
    return out;
}

fn load_premul(coord: vec2<i32>, max_i: vec2<i32>) -> vec4<f32> {
    let c = textureLoad(picture, clamp(coord, vec2<i32>(0), max_i), 0);
    let a = clamp(c.a, 0.0, 1.0);
    let rgb = clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let rgb = c.rgb;
    return vec4<f32>(rgb * a, a);
}

fn sample_premul_bilinear(uv: vec2<f32>) -> vec4<f32> {
    let dim = vec2<i32>(textureDimensions(picture));
    let max_i = max(dim - vec2<i32>(1), vec2<i32>(0));
    let s = uv * vec2<f32>(dim) - vec2<f32>(0.5);
    let r = round(s);
    if (abs(s.x - r.x) < 1e-4 && abs(s.y - r.y) < 1e-4) {
        return load_premul(vec2<i32>(r), max_i);
    }
    let i0 = vec2<i32>(floor(s));
    let f = s - floor(s);
    let c00 = load_premul(i0, max_i);
    let c10 = load_premul(i0 + vec2<i32>(1, 0), max_i);
    let c01 = load_premul(i0 + vec2<i32>(0, 1), max_i);
    let c11 = load_premul(i0 + vec2<i32>(1, 1), max_i);
    let top = mix(c00, c10, f.x);
    let bot = mix(c01, c11, f.x);
    return mix(top, bot, f.y);
}

@fragment
fn fs_mesh(in: VsOut) -> @location(0) vec4<f32> {
    if (in.uv.x < 0.0 || in.uv.x > 1.0 || in.uv.y < 0.0 || in.uv.y > 1.0) {
        discard;
    }
    let premul = sample_premul_bilinear(in.uv) * clamp(u.params.x, 0.0, 1.0);
    if (premul.a <= u.params.y) {
        discard;
    }
    if (u.params.z > 0.5) {
        return premul;
    }
    return vec4<f32>(premul.rgb / max(premul.a, 1e-6), premul.a);
}

@fragment
fn fs_mesh_blend(in: VsOut) -> @location(0) vec4<f32> {
    if (in.uv.x < 0.0 || in.uv.x > 1.0 || in.uv.y < 0.0 || in.uv.y > 1.0) {
        discard;
    }
    let premul = sample_premul_bilinear(in.uv) * clamp(u.params.x, 0.0, 1.0);
    if (premul.a <= u.params.y) {
        discard;
    }
    let dim = vec2<i32>(textureDimensions(base_tex));
    let max_i = max(dim - vec2<i32>(1), vec2<i32>(0));
    let dst = textureLoad(base_tex, clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), max_i), 0);
    return premul + dst * (1.0 - premul.a);
}

@vertex
fn vs_unpremul(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_unpremul(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dim = vec2<i32>(textureDimensions(picture));
    let max_i = max(dim - vec2<i32>(1), vec2<i32>(0));
    let c = textureLoad(picture, clamp(vec2<i32>(pos.xy), vec2<i32>(0), max_i), 0);
    let a = clamp(c.a, 0.0, 1.0);
    if (a <= 1e-6) {
        return vec4<f32>(0.0);
    }
    let rgb = clamp(c.rgb / a, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let rgb = c.rgb / a;
    return vec4<f32>(rgb, a);
}
