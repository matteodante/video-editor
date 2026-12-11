// GPU 2D displacement-field Liquify warp pass with smooth bilinear/bicubic sampling and edge clamp.

struct LiquifyUniforms {
    // x: distortion_scale; y: use_bicubic (0.0 = bilinear, 1.0 = Catmull-Rom bicubic); z: unused; w: unused
    params: vec4<f32>,
    // xy: output target dimensions (width, height); zw: displacement texture dimensions
    sizes: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var displacement: texture_2d<f32>;
@group(0) @binding(2) var<uniform> u: LiquifyUniforms;

@vertex
fn vs_fullscreen(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

fn load_disp(coord: vec2<i32>, max_i: vec2<i32>) -> vec2<f32> {
    return textureLoad(displacement, clamp(coord, vec2<i32>(0), max_i), 0).xy;
}

fn sample_displacement(uv: vec2<f32>) -> vec2<f32> {
    let dim = vec2<i32>(textureDimensions(displacement));
    let max_i = max(dim - vec2<i32>(1), vec2<i32>(0));
    let s = uv * vec2<f32>(dim) - vec2<f32>(0.5);
    let i0 = vec2<i32>(floor(s));
    let f = s - floor(s);
    let d00 = load_disp(i0, max_i);
    let d10 = load_disp(i0 + vec2<i32>(1, 0), max_i);
    let d01 = load_disp(i0 + vec2<i32>(0, 1), max_i);
    let d11 = load_disp(i0 + vec2<i32>(1, 1), max_i);
    return mix(mix(d00, d10, f.x), mix(d01, d11, f.x), f.y);
}

fn load_straight(coord: vec2<i32>, max_i: vec2<i32>) -> vec4<f32> {
    let c = textureLoad(picture, clamp(coord, vec2<i32>(0), max_i), 0);
    let a = clamp(c.a, 0.0, 1.0);
    let rgb = clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let rgb = c.rgb;
    return vec4<f32>(rgb, a);
}

fn load_premul(coord: vec2<i32>, max_i: vec2<i32>) -> vec4<f32> {
    let c = load_straight(coord, max_i);
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn catmull_rom_weights(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return vec4<f32>(
        -0.5 * t + t2 - 0.5 * t3,
        1.0 - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2.0 * t2 - 1.5 * t3,
        -0.5 * t2 + 0.5 * t3,
    );
}

fn sample_premul_bicubic(s: vec2<f32>, max_i: vec2<i32>) -> vec4<f32> {
    let i0 = vec2<i32>(floor(s));
    let f = s - floor(s);
    let wx = catmull_rom_weights(f.x);
    let wy = catmull_rom_weights(f.y);
    let xw = array<f32, 4>(wx.x, wx.y, wx.z, wx.w);
    let yw = array<f32, 4>(wy.x, wy.y, wy.z, wy.w);

    var acc = vec4<f32>(0.0);
    for (var j = 0; j < 4; j = j + 1) {
        var row = vec4<f32>(0.0);
        for (var i = 0; i < 4; i = i + 1) {
            row += load_premul(i0 + vec2<i32>(i - 1, j - 1), max_i) * xw[i];
        }
        acc += row * yw[j];
    }
    let a = clamp(acc.a, 0.0, 1.0);
    let rgb = clamp(acc.rgb, vec3<f32>(0.0), vec3<f32>(a)); // float32: let rgb = max(acc.rgb, vec3<f32>(0.0));
    return vec4<f32>(rgb, a);
}

@fragment
fn fs_liquify(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let target_size = max(u.sizes.xy, vec2<f32>(1.0));
    let uv = pos.xy / target_size;
    let disp = sample_displacement(uv) * u.params.x;

    let dim = vec2<i32>(textureDimensions(picture));
    let max_i = max(dim - vec2<i32>(1), vec2<i32>(0));

    if (abs(disp.x) < 1e-6 && abs(disp.y) < 1e-6) {
        let s_id = uv * vec2<f32>(dim) - vec2<f32>(0.5);
        let r_id = round(s_id);
        if (abs(s_id.x - r_id.x) < 1e-4 && abs(s_id.y - r_id.y) < 1e-4) {
            return load_straight(vec2<i32>(r_id), max_i);
        }
    }

    let sample_uv = clamp(uv + disp, vec2<f32>(0.0), vec2<f32>(1.0));
    let s = sample_uv * vec2<f32>(dim) - vec2<f32>(0.5);
    let r = round(s);
    if (abs(s.x - r.x) < 1e-4 && abs(s.y - r.y) < 1e-4) {
        return load_straight(vec2<i32>(r), max_i);
    }

    var premul: vec4<f32>;
    if (u.params.y > 0.5) {
        premul = sample_premul_bicubic(s, max_i);
    } else {
        let i0 = vec2<i32>(floor(s));
        let f = s - floor(s);
        let c00 = load_premul(i0, max_i);
        let c10 = load_premul(i0 + vec2<i32>(1, 0), max_i);
        let c01 = load_premul(i0 + vec2<i32>(0, 1), max_i);
        let c11 = load_premul(i0 + vec2<i32>(1, 1), max_i);
        premul = mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
    }

    if (premul.a <= 1e-6) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(premul.rgb / max(premul.a, 1e-6), premul.a);
}
