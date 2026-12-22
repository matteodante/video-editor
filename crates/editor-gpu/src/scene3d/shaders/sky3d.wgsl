// Camera-tied 3D sky background pass (solid color, vertical dome gradient, or equirectangular image).
// Writes premultiplied opaque sky color (alpha = 1.0) into the 3D bin color attachment while
// leaving depth cleared to 1.0 so all 3D geometry depth-tests and blends cleanly over the sky.

const PI: f32 = 3.14159265359;

struct SkyUniforms {
    inv_view_proj: mat4x4<f32>,
    // rgb: solid or horizon color, w: kind (0=solid, 1=gradient, 2=image)
    color_kind: vec4<f32>,
    // rgb: zenith (top) color, w: intensity
    top_intensity: vec4<f32>,
    // rgb: ground (bottom) color, w: yaw rotation in radians
    bottom_rot: vec4<f32>,
    // x: decode_srgb (>0.5), y: linear_shading (>0.5), zw: unused
    flags: vec4<f32>,
}

@group(0) @binding(0) var<uniform> sky: SkyUniforms;
@group(0) @binding(1) var sky_tex: texture_2d<f32>;
@group(0) @binding(2) var sky_sampler: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> VsOut {
    let xy = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    let ndc = xy * 2.0 - 1.0;
    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.ndc = ndc;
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

fn maybe_decode(c: vec3<f32>) -> vec3<f32> {
    return select(c, srgb_to_linear(c), sky.flags.x > 0.5);
}

@fragment
fn fs_sky(in: VsOut) -> @location(0) vec4<f32> {
    let p_near_h = sky.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let p_far_h = sky.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let p_near = p_near_h.xyz / max(abs(p_near_h.w), 1.0e-5) * sign(p_near_h.w);
    let p_far = p_far_h.xyz / max(abs(p_far_h.w), 1.0e-5) * sign(p_far_h.w);
    let raw_ray = normalize(p_far - p_near);

    let rot = sky.bottom_rot.w;
    let c = cos(rot);
    let s = sin(rot);
    let ray = vec3<f32>(
        raw_ray.x * c + raw_ray.z * s,
        raw_ray.y,
        -raw_ray.x * s + raw_ray.z * c,
    );

    // Compute equirectangular coordinates and continuous wrapped derivatives in uniform control
    // flow so crossing the u = 0/1 meridian never spikes dpdx/dpdy to ~1.0 and drops to the 1x1
    // mip, while keeping hardware mipmap selection everywhere else on the sphere.
    let u = fract(atan2(ray.x, ray.z) / (2.0 * PI) + 0.5);
    let u_alt = fract(u + 0.5);
    let du_dx_raw = dpdx(u);
    let du_dx_alt = dpdx(u_alt);
    let du_dx = select(du_dx_raw, du_dx_alt, abs(du_dx_alt) < abs(du_dx_raw));
    let du_dy_raw = dpdy(u);
    let du_dy_alt = dpdy(u_alt);
    let du_dy = select(du_dy_raw, du_dy_alt, abs(du_dy_alt) < abs(du_dy_raw));
    let v = clamp(acos(clamp(-ray.y, -1.0, 1.0)) / PI, 0.0, 1.0);
    let dv_dx = dpdx(v);
    let dv_dy = dpdy(v);

    let kind = sky.color_kind.w;
    let intensity = max(sky.top_intensity.w, 0.0);
    var rgb = vec3<f32>(0.0);

    if (kind < 0.5) {
        rgb = maybe_decode(sky.color_kind.rgb) * intensity;
    } else if (kind < 1.5) {
        // Composition world uses -Y as up.
        let up = clamp(-ray.y, -1.0, 1.0);
        let horizon = maybe_decode(sky.color_kind.rgb);
        let zenith = maybe_decode(sky.top_intensity.rgb);
        let ground = maybe_decode(sky.bottom_rot.rgb);
        let upper = mix(horizon, zenith, pow(max(up, 0.0), 0.75));
        let lower = mix(horizon, ground, pow(max(-up, 0.0), 0.75));
        rgb = select(lower, upper, up >= 0.0) * intensity;
    } else {
        let tex_rgb = textureSampleGrad(
            sky_tex,
            sky_sampler,
            vec2<f32>(u, v),
            vec2<f32>(du_dx, dv_dx),
            vec2<f32>(du_dy, dv_dy),
        ).rgb;
        rgb = maybe_decode(tex_rgb) * intensity;
    }

    let clamped = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let clamped = max(rgb, vec3<f32>(0.0));
    let out_rgb = select(clamped, max(rgb, vec3<f32>(0.0)), sky.flags.y > 0.5);
    return vec4<f32>(out_rgb, 1.0);
}
