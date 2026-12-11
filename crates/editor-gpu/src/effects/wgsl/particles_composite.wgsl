// Fullscreen premultiplied composite pass used when the render target format (e.g. Rgba32Float)
// lacks fixed-function hardware blending (`FLOAT32_BLENDABLE`).

struct ParticleCompositeUniforms {
    // x: blend_mode (0.0 = Alpha, 1.0 = Additive), yzw: unused
    params: vec4<f32>,
}

@group(0) @binding(0) var base_tex: texture_2d<f32>;
@group(0) @binding(1) var particles_tex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> u: ParticleCompositeUniforms;

@vertex
fn vs_fullscreen(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(base_tex));
    let coord = clamp(vec2<i32>(pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let dst = textureLoad(base_tex, coord, 0);
    let src = textureLoad(particles_tex, coord, 0);

    let inv_a = 1.0 - clamp(src.a, 0.0, 1.0);
    var rgb = dst.rgb * inv_a + src.rgb;
    if (u.params.x > 0.5) {
        rgb = dst.rgb + src.rgb;
    }
    let out_rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let out_rgb = max(rgb, vec3<f32>(0.0));
    let out_a = clamp(dst.a * inv_a + src.a, 0.0, 1.0);
    return vec4<f32>(out_rgb, out_a);
}
