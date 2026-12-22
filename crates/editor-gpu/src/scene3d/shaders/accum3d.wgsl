// Linear-light 32-bit float accumulation and final resolve for 3D sub-frame motion blur
// and lens-jitter accumulation Depth of Field.

struct Accum3dUniforms {
    // x: inv_samples (1.0 / N), y: convert_srgb (>0.5 when input/output is display sRGB),
    // z: is_first (>0.5 on sample 0), w: unused
    params: vec4<f32>,
}

@group(0) @binding(0) var accum_prev: texture_2d<f32>;
@group(0) @binding(1) var sample_tex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> u: Accum3dUniforms;

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    let x = max(c, 0.0);
    if (x <= 0.04045) {
        return x / 12.92;
    }
    return pow((x + 0.055) / 1.055, 2.4);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_to_linear_channel(c.r),
        srgb_to_linear_channel(c.g),
        srgb_to_linear_channel(c.b),
    );
}

fn linear_to_srgb_channel(c: f32) -> f32 {
    let x = max(c, 0.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        linear_to_srgb_channel(c.r),
        linear_to_srgb_channel(c.g),
        linear_to_srgb_channel(c.b),
    );
}

@fragment
fn fs_add(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(sample_tex));
    let coord = clamp(vec2<i32>(pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let s = textureLoad(sample_tex, coord, 0);
    let a = clamp(s.a, 0.0, 1.0);
    var rgb = s.rgb;
    if (u.params.y > 0.5) {
        rgb = srgb_to_linear(rgb);
    }
    let cur = vec4<f32>(rgb * a, a);
    if (u.params.z > 0.5) {
        return cur;
    }
    let prev = textureLoad(accum_prev, coord, 0);
    return prev + cur;
}

@fragment
fn fs_resolve(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(accum_prev));
    let coord = clamp(vec2<i32>(pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let sum = textureLoad(accum_prev, coord, 0);
    let avg = sum * u.params.x;
    if (avg.a <= 1.0e-6) {
        return vec4<f32>(0.0);
    }
    var rgb = avg.rgb / avg.a;
    if (u.params.y > 0.5) {
        rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: rgb = max(rgb, vec3<f32>(0.0));
        rgb = linear_to_srgb(rgb);
    }
    return vec4<f32>(rgb, clamp(avg.a, 0.0, 1.0));
}
