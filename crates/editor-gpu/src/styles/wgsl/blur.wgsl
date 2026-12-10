struct Blur {
    // xy: one mask texel along the blur's direction in uv units, z: the number of taps
    step: vec4<f32>,
    // (offset in texels, weight) pairs, two to a row; tap 0 is the centre, every other tap is sampled on both sides
    taps: array<vec4<f32>, 32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var bilinear: sampler;
@group(0) @binding(2) var<uniform> params: Blur;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn blur(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = at.xy / vec2<f32>(textureDimensions(source));
    let count = u32(params.step.z);
    var sum = textureSampleLevel(source, bilinear, uv, 0.0).r * params.taps[0].y;
    for (var i = 1u; i < count; i++) {
        let row = params.taps[i / 2u];
        let tap = select(row.xy, row.zw, (i & 1u) == 1u);
        let d = params.step.xy * tap.x;
        let pair = textureSampleLevel(source, bilinear, uv + d, 0.0).r
            + textureSampleLevel(source, bilinear, uv - d, 0.0).r;
        sum += pair * tap.y;
    }
    return vec4<f32>(sum, 0.0, 0.0, 0.0);
}
