// Perspective-correct 3D textured quad renderer for the native wgpu 2.5D/3D compositor.
// Outputs premultiplied RGBA into the 3D bin color target alongside a hardware Depth32Float buffer.

struct QuadUniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    uv_rect: vec4<f32>,
    // x: half_width, y: half_height, z: opacity, w: alpha_cutoff
    size_and_params: vec4<f32>,
    // x: blend_mode (0 = normal), y: decode_srgb (>0.5), z: unused, w: unused
    flags: vec4<f32>,
    // xyz: camera eye world position, w: fog_mode (0=off, 1=linear, 2=exponential)
    eye_and_fog_mode: vec4<f32>,
    // rgb: fog color in active shading space, w: fog_start
    fog_color_start: vec4<f32>,
    // x: fog_end, y: fog_density, zw: unused
    fog_end_density: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(0) @binding(2) var<uniform> quad: QuadUniforms;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_pos: vec3<f32>,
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

    let local_p = vec4<f32>(pos.x, pos.y, 0.0, 1.0);
    var out: VsOut;
    out.clip_pos = quad.mvp * local_p;
    out.uv = uv;
    out.world_pos = (quad.model * local_p).xyz;
    return out;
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

fn apply_fog(rgb: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let mode = quad.eye_and_fog_mode.w;
    if (mode < 0.5) {
        return rgb;
    }
    let dist = length(world_pos - quad.eye_and_fog_mode.xyz);
    let start_d = quad.fog_color_start.w;
    if (dist <= start_d) {
        return rgb;
    }
    var f: f32 = 0.0;
    if (mode < 1.5) {
        f = clamp((dist - start_d) / max(quad.fog_end_density.x - start_d, 1.0e-4), 0.0, 1.0);
    } else {
        f = clamp(1.0 - exp(-max(quad.fog_end_density.y, 0.0) * (dist - start_d)), 0.0, 1.0);
    }
    return mix(rgb, quad.fog_color_start.rgb, f);
}

@fragment
fn fs_premul(in: VsOut) -> @location(0) vec4<f32> {
    let sample = textureSample(picture, picture_sampler, in.uv);
    let alpha = clamp(sample.a, 0.0, 1.0) * clamp(quad.size_and_params.z, 0.0, 1.0);
    if (alpha <= quad.size_and_params.w) {
        discard;
    }
    let base_rgb = select(sample.rgb, srgb_to_linear(sample.rgb), quad.flags.y > 0.5);
    let rgb = apply_fog(base_rgb, in.world_pos);
    return vec4<f32>(rgb * alpha, alpha);
}
