// Shader-blended 3D textured quad pass for non-Normal blend modes and Float32 targets
// without fixed-function FLOAT32_BLENDABLE support. Reads the existing premultiplied
// 3D accumulator (`base_tex`) while hardware-testing the shared Depth32Float buffer.

struct QuadUniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    uv_rect: vec4<f32>,
    // x: half_width, y: half_height, z: opacity, w: alpha_cutoff
    size_and_params: vec4<f32>,
    // x: blend_mode index, y: decode_srgb (>0.5), zw: unused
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
@group(0) @binding(3) var base_tex: texture_2d<f32>;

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

fn compositor_lum(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.3, 0.59, 0.11));
}

fn compositor_clipColor(c_in: vec3<f32>) -> vec3<f32> {
    var r = c_in;
    let ll = compositor_lum(r);
    let mn = min(min(r.r, r.g), r.b);
    let mx = max(max(r.r, r.g), r.b);
    if (mn < 0.0) {
        r = vec3<f32>(ll) + (r - vec3<f32>(ll)) * ll / max(ll - mn, 1.0e-6);
    }
    if (mx > 1.0) { // float32: if (false) {
        r = vec3<f32>(ll) + (r - vec3<f32>(ll)) * (1.0 - ll) / max(mx - ll, 1.0e-6);
    }
    return clamp(r, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: return max(r, vec3<f32>(0.0));
}

fn compositor_setLum(c: vec3<f32>, l: f32) -> vec3<f32> {
    let d = l - compositor_lum(c);
    return compositor_clipColor(c + vec3<f32>(d));
}

fn compositor_sat(c: vec3<f32>) -> f32 {
    return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b);
}

fn compositor_setSat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let mn = min(min(c.r, c.g), c.b);
    let mx = max(max(c.r, c.g), c.b);
    if (mx > mn) {
        return (c - vec3<f32>(mn)) * s / max(mx - mn, 1.0e-6);
    }
    return vec3<f32>(0.0);
}

fn blendColorBurn(base: vec3<f32>, layer: vec3<f32>) -> vec3<f32> {
    let burned = vec3<f32>(1.0) - min(vec3<f32>(1.0), (vec3<f32>(1.0) - base) / max(layer, vec3<f32>(1.0e-6)));
    let nonOne = select(burned, vec3<f32>(0.0), layer <= vec3<f32>(0.0));
    return select(nonOne, vec3<f32>(1.0), base >= vec3<f32>(1.0));
}

fn blendColorDodge(base: vec3<f32>, layer: vec3<f32>) -> vec3<f32> {
    let dodged = min(vec3<f32>(1.0), base / max(vec3<f32>(1.0) - layer, vec3<f32>(1.0e-6)));
    let nonZero = select(dodged, vec3<f32>(1.0), layer >= vec3<f32>(1.0));
    return select(nonZero, vec3<f32>(0.0), base <= vec3<f32>(0.0));
}

fn blendScreen(base: vec3<f32>, layer: vec3<f32>) -> vec3<f32> {
    return 1.0 - (1.0 - base) * (1.0 - layer); // float32: return base + layer - clamp(base, vec3<f32>(0.0), vec3<f32>(1.0)) * clamp(layer, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn blendLinearDodge(base: vec3<f32>, layer: vec3<f32>) -> vec3<f32> {
    return min(base + layer, vec3<f32>(1.0)); // float32: return base + layer;
}

fn blendOverlay(base: vec3<f32>, layer: vec3<f32>) -> vec3<f32> {
    let hi = 1.0 - 2.0 * (1.0 - base) * (1.0 - layer); // float32: let hi = max(base - vec3<f32>(1.0), vec3<f32>(0.0)) + max(layer - vec3<f32>(1.0), vec3<f32>(0.0)) + (1.0 - 2.0 * (1.0 - min(base, vec3<f32>(1.0))) * (1.0 - min(layer, vec3<f32>(1.0))));
    return select(hi, 2.0 * base * layer, base <= vec3<f32>(0.5));
}

fn blendSoftLight(base: vec3<f32>, layer: vec3<f32>) -> vec3<f32> {
    let b = max(base, vec3<f32>(0.0));
    let d = select(sqrt(b), ((16.0 * b - 12.0) * b + 4.0) * b, b <= vec3<f32>(0.25));
    return select(
        b + (2.0 * layer - 1.0) * (d - b),
        b - (1.0 - 2.0 * layer) * b * (1.0 - b),
        layer <= vec3<f32>(0.5)
    );
}

fn blendHardLight(base: vec3<f32>, layer: vec3<f32>) -> vec3<f32> {
    let hi = 1.0 - 2.0 * (1.0 - base) * (1.0 - layer); // float32: let hi = max(base - vec3<f32>(1.0), vec3<f32>(0.0)) + max(layer - vec3<f32>(1.0), vec3<f32>(0.0)) + (1.0 - 2.0 * (1.0 - min(base, vec3<f32>(1.0))) * (1.0 - min(layer, vec3<f32>(1.0))));
    return select(hi, 2.0 * base * layer, layer <= vec3<f32>(0.5));
}

fn blend_rgb(base_rgb: vec3<f32>, src_rgb: vec3<f32>, mode: u32) -> vec3<f32> {
    switch mode {
        case 0u: { return src_rgb; }
        case 1u: { return src_rgb; }
        case 2u: { return min(base_rgb, src_rgb); }
        case 3u: { return base_rgb * src_rgb; }
        case 4u: { return blendColorBurn(base_rgb, src_rgb); }
        case 5u: { return max(base_rgb + src_rgb - 1.0, vec3<f32>(0.0)); }
        case 6u: { return max(base_rgb, src_rgb); }
        case 7u: { return blendScreen(base_rgb, src_rgb); }
        case 8u: { return blendColorDodge(base_rgb, src_rgb); }
        case 9u: { return blendLinearDodge(base_rgb, src_rgb); }
        case 10u: { return blendOverlay(base_rgb, src_rgb); }
        case 11u: { return blendSoftLight(base_rgb, src_rgb); }
        case 12u: { return blendHardLight(base_rgb, src_rgb); }
        case 13u: {
            return select(
                blendColorDodge(base_rgb, 2.0 * (src_rgb - 0.5)),
                blendColorBurn(base_rgb, 2.0 * src_rgb),
                src_rgb <= vec3<f32>(0.5)
            );
        }
        case 14u: {
            return clamp(base_rgb + 2.0 * src_rgb - 1.0, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: return max(base_rgb + 2.0 * src_rgb - 1.0, vec3<f32>(0.0));
        }
        case 15u: {
            return select(
                max(base_rgb, 2.0 * (src_rgb - 0.5)),
                min(base_rgb, 2.0 * src_rgb),
                src_rgb <= vec3<f32>(0.5)
            );
        }
        case 16u: {
            return select(vec3<f32>(0.0), vec3<f32>(1.0), base_rgb + src_rgb >= vec3<f32>(1.0));
        }
        case 17u: { return abs(base_rgb - src_rgb); }
        case 18u: {
            return base_rgb + src_rgb - 2.0 * base_rgb * src_rgb; // float32: return max(base_rgb + src_rgb - 2.0 * clamp(base_rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * clamp(src_rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(0.0));
        }
        case 19u: { return max(base_rgb - src_rgb, vec3<f32>(0.0)); }
        case 20u: {
            return min(base_rgb / max(src_rgb, vec3<f32>(0.001)), vec3<f32>(1.0)); // float32: return base_rgb / max(src_rgb, vec3<f32>(0.001));
        }
        case 21u: {
            let b = clamp(base_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let b = max(base_rgb, vec3<f32>(0.0));
            let l = clamp(src_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let l = max(src_rgb, vec3<f32>(0.0));
            return compositor_setLum(compositor_setSat(l, compositor_sat(b)), compositor_lum(b));
        }
        case 22u: {
            let b = clamp(base_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let b = max(base_rgb, vec3<f32>(0.0));
            let l = clamp(src_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let l = max(src_rgb, vec3<f32>(0.0));
            return compositor_setLum(compositor_setSat(b, compositor_sat(l)), compositor_lum(b));
        }
        case 23u: {
            let b = clamp(base_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let b = max(base_rgb, vec3<f32>(0.0));
            let l = clamp(src_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let l = max(src_rgb, vec3<f32>(0.0));
            return compositor_setLum(l, compositor_lum(b));
        }
        case 24u: {
            let b = clamp(base_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let b = max(base_rgb, vec3<f32>(0.0));
            let l = clamp(src_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let l = max(src_rgb, vec3<f32>(0.0));
            return compositor_setLum(b, compositor_lum(l));
        }
        default: { return src_rgb; }
    }
}

fn dissolve_hash21(p: vec2<f32>) -> f32 {
    let p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    let q = p3 + dot(p3, p3.yzx + vec3<f32>(33.33));
    return fract((q.x + q.y) * q.z);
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
fn fs_blend(in: VsOut) -> @location(0) vec4<f32> {
    let sample = textureSample(picture, picture_sampler, in.uv);
    let raw_rgb = select(sample.rgb, srgb_to_linear(sample.rgb), quad.flags.y > 0.5);
    let src_rgb = apply_fog(raw_rgb, in.world_pos);
    var sa = clamp(sample.a, 0.0, 1.0) * clamp(quad.size_and_params.z, 0.0, 1.0);
    let mode = u32(quad.flags.x + 0.5);
    if (mode == 1u) {
        sa = select(0.0, 1.0, dissolve_hash21(floor(in.clip_pos.xy)) < sa);
    }
    if (sa <= quad.size_and_params.w) {
        discard;
    }
    let dims = vec2<i32>(textureDimensions(base_tex));
    let coord = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let dst = textureLoad(base_tex, coord, 0);
    if (mode == 0u || mode == 1u || dst.a <= 1.0e-6) {
        return vec4<f32>(src_rgb * sa, sa) + dst * (1.0 - sa);
    }
    let base_straight = dst.rgb / dst.a;
    let blended = blend_rgb(base_straight, src_rgb, mode);
    let out_rgb = dst.rgb * (1.0 - sa) + src_rgb * sa * (1.0 - dst.a) + blended * sa * dst.a;
    let out_a = sa + dst.a * (1.0 - sa);
    return vec4<f32>(out_rgb, out_a);
}
