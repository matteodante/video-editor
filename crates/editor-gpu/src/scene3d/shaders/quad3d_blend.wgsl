// Shader-blended 3D textured quad pass for non-Normal blend modes and Float32 targets
// without fixed-function FLOAT32_BLENDABLE support. Reads the existing premultiplied
// 3D accumulator (`base_tex`) while hardware-testing the shared Depth32Float buffer.

struct QuadUniforms {
    mvp: mat4x4<f32>,
    uv_rect: vec4<f32>,
    // x: half_width, y: half_height, z: opacity, w: alpha_cutoff
    size_and_params: vec4<f32>,
    // x: blend_mode index, yzw: unused
    flags: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(0) @binding(2) var<uniform> quad: QuadUniforms;
@group(0) @binding(3) var base_tex: texture_2d<f32>;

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

fn blend_rgb(base_rgb: vec3<f32>, src_rgb: vec3<f32>, mode: u32) -> vec3<f32> {
    switch mode {
        // Multiply (3)
        case 3u: {
            return base_rgb * src_rgb;
        }
        // Screen (8)
        case 8u: {
            return base_rgb + src_rgb - base_rgb * src_rgb;
        }
        // Linear Dodge / Add (10)
        case 10u: {
            return base_rgb + src_rgb;
        }
        // Darken (2)
        case 2u: {
            return min(base_rgb, src_rgb);
        }
        // Lighten (7)
        case 7u: {
            return max(base_rgb, src_rgb);
        }
        // Difference (17)
        case 17u: {
            return abs(base_rgb - src_rgb);
        }
        // Overlay (12)
        case 12u: {
            let lo = 2.0 * base_rgb * src_rgb;
            let hi = vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - base_rgb) * (vec3<f32>(1.0) - src_rgb);
            return select(hi, lo, base_rgb < vec3<f32>(0.5));
        }
        default: {
            return src_rgb;
        }
    }
}

@fragment
fn fs_blend(in: VsOut) -> @location(0) vec4<f32> {
    let sample = textureSample(picture, picture_sampler, in.uv);
    let sa = clamp(sample.a, 0.0, 1.0) * clamp(quad.size_and_params.z, 0.0, 1.0);
    if (sa <= quad.size_and_params.w) {
        discard;
    }
    let dims = vec2<i32>(textureDimensions(base_tex));
    let coord = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let dst = textureLoad(base_tex, coord, 0);
    let mode = u32(quad.flags.x + 0.5);
    if (mode == 0u || dst.a <= 1.0e-6) {
        return vec4<f32>(sample.rgb * sa, sa) + dst * (1.0 - sa);
    }
    let base_straight = dst.rgb / dst.a;
    let blended = blend_rgb(base_straight, sample.rgb, mode);
    let out_rgb = dst.rgb * (1.0 - sa) + sample.rgb * sa * (1.0 - dst.a) + blended * sa * dst.a;
    let out_a = sa + dst.a * (1.0 - sa);
    return vec4<f32>(out_rgb, out_a);
}
