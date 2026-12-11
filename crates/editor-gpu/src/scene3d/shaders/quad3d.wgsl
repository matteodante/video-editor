// Perspective-correct 3D textured quad renderer for the native wgpu 2.5D/3D compositor.
// Outputs premultiplied RGBA into the 3D bin color target alongside a hardware Depth32Float buffer.

struct QuadUniforms {
    mvp: mat4x4<f32>,
    uv_rect: vec4<f32>,
    // x: half_width, y: half_height, z: opacity, w: alpha_cutoff
    size_and_params: vec4<f32>,
    // x: blend_mode (0 = normal), y: unused, z: unused, w: unused
    flags: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(0) @binding(2) var<uniform> quad: QuadUniforms;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> VsOut {
    let hw = quad.size_and_params.x;
    let hh = quad.size_and_params.y;
    let u0 = quad.uv_rect.x;
    let v0 = quad.uv_rect.y;
    let u1 = quad.uv_rect.z;
    let v1 = quad.uv_rect.w;

    var pos = vec2<f32>(0.0, 0.0);
    var uv = vec2<f32>(0.0, 0.0);
    switch idx {
        case 0u: {
            pos = vec2<f32>(-hw, -hh);
            uv = vec2<f32>(u0, v0);
        }
        case 1u: {
            pos = vec2<f32>(hw, -hh);
            uv = vec2<f32>(u1, v0);
        }
        case 2u: {
            pos = vec2<f32>(-hw, hh);
            uv = vec2<f32>(u0, v1);
        }
        case 3u: {
            pos = vec2<f32>(-hw, hh);
            uv = vec2<f32>(u0, v1);
        }
        case 4u: {
            pos = vec2<f32>(hw, -hh);
            uv = vec2<f32>(u1, v0);
        }
        default: {
            pos = vec2<f32>(hw, hh);
            uv = vec2<f32>(u1, v1);
        }
    }

    var out: VsOut;
    out.clip_pos = quad.mvp * vec4<f32>(pos.x, pos.y, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_premul(in: VsOut) -> @location(0) vec4<f32> {
    let sample = textureSample(picture, picture_sampler, in.uv);
    let alpha = clamp(sample.a, 0.0, 1.0) * clamp(quad.size_and_params.z, 0.0, 1.0);
    if (alpha <= quad.size_and_params.w) {
        discard;
    }
    return vec4<f32>(sample.rgb * alpha, alpha);
}
