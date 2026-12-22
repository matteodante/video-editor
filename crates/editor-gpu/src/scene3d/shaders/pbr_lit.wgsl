// Cook-Torrance GGX PBR + procedural studio environment IBL + 3x3 PCF shadow atlas shader
// for extruded 3D text/shapes, glTF 2.0 / GLB PBR meshes, and lit/material 3D quads.
// Outputs premultiplied RGBA into the shared 3D bin color attachment alongside Depth32Float.

const PI: f32 = 3.14159265359;

struct LightEntry {
    // xyz: world position, w: kind (0=Ambient, 1=Directional, 2=Point, 3=Spot)
    pos_kind: vec4<f32>,
    // xyz: normalized world direction (from light toward target), w: intensity
    dir_intensity: vec4<f32>,
    // rgb: linear color, w: falloff_mode (0=None, 1=Smooth, 2=InverseSquareClamped)
    color_falloff: vec4<f32>,
    // x: radius, y: falloff_distance, z: cone_cos_inner, w: cone_cos_outer
    attenuation_cone: vec4<f32>,
    // x: shadow_index (-1.0 if none, 0..3 array layer), y: shadow_darkness, z: shadow_diffusion, w: shadow_bias
    shadow_params: vec4<f32>,
    // x: pcss_light_size_uv (0=fixed 3x3 PCF), y: persp near (0=ortho), z: persp far / ortho depth, w: inv_res
    shadow_pcss: vec4<f32>,
    // Light-space projection * view matrix (wgpu NDC Z in [0, 1])
    shadow_vp: mat4x4<f32>,
}

struct SceneLightUniforms {
    view_proj: mat4x4<f32>,
    // xyz: camera eye world position, w: global IBL intensity multiplier
    eye_and_ibl: vec4<f32>,
    // x: active light count (0..8), y: 1.0 / atlas_w, z: 1.0 / atlas_h, w: shadow_atlas_enabled (>0.5)
    counts_and_atlas: vec4<f32>,
    // x: decode_srgb_input (>0.5), y: linear_shading (>0.5), zw: reserved
    shading_flags: vec4<f32>,
    // rgb: fog color in active shading space, w: fog_mode (0=off, 1=linear, 2=exponential)
    fog_color_mode: vec4<f32>,
    // x: fog_start, y: fog_end, z: fog_density, w: unused
    fog_params: vec4<f32>,
    lights: array<LightEntry, 8>,
}

struct DrawUniforms {
    model: mat4x4<f32>,
    normal_matrix: mat4x4<f32>,
    base_color: vec4<f32>,
    // x: metallic, y: roughness, z: ibl_intensity, w: opacity
    pbr_params: vec4<f32>,
    // rgb: emissive, w: alpha_cutoff
    emissive_cutoff: vec4<f32>,
    // x: receives_shadows (>0.5), y: double_sided (>0.5), z: unlit (>0.5), w: shadow_strength [0..1]
    flags: vec4<f32>,
    // x: reflection [0..4], y: fresnel_glass (>0.5), z: unused, w: unused
    surface_params: vec4<f32>,
    crop_bounds: vec4<f32>,
    crop_feather: vec4<f32>,
}

@group(0) @binding(0) var<uniform> scene: SceneLightUniforms;
@group(0) @binding(1) var shadow_map_0: texture_depth_2d;
@group(0) @binding(2) var shadow_map_1: texture_depth_2d;
@group(0) @binding(3) var shadow_map_2: texture_depth_2d;
@group(0) @binding(4) var shadow_map_3: texture_depth_2d;
@group(0) @binding(5) var shadow_sampler: sampler_comparison;

@group(1) @binding(0) var<uniform> draw_u: DrawUniforms;
@group(1) @binding(1) var base_color_tex: texture_2d<f32>;
@group(1) @binding(2) var base_color_sampler: sampler;
@group(2) @binding(0) var base_tex: texture_2d<f32>;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) vert_color: vec4<f32>,
    @location(4) local_xy: vec2<f32>,
}

@vertex
fn vs(in: VsIn) -> VsOut {
    let world_h = draw_u.model * vec4<f32>(in.position, 1.0);
    let world_pos = world_h.xyz;
    let world_n = (draw_u.normal_matrix * vec4<f32>(in.normal, 0.0)).xyz;

    var out: VsOut;
    out.clip_pos = scene.view_proj * world_h;
    out.world_pos = world_pos;
    out.world_normal = world_n;
    out.uv = in.uv;
    out.vert_color = in.color;
    out.local_xy = in.position.xy;
    return out;
}

fn distribution_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = max(a * a, 1.0e-5);
    let denom = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denom * denom, 1.0e-6);
}

fn geometry_schlick_ggx(n_dot_x: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) * 0.125;
    return n_dot_x / max(n_dot_x * (1.0 - k) + k, 1.0e-5);
}

fn geometry_smith(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    return geometry_schlick_ggx(n_dot_v, roughness) * geometry_schlick_ggx(n_dot_l, roughness);
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let f = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    return f0 + (vec3<f32>(1.0) - f0) * f;
}

fn fresnel_schlick_roughness(cos_theta: f32, f0: vec3<f32>, roughness: f32) -> vec3<f32> {
    let f = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    return f0 + (max(vec3<f32>(1.0 - roughness), f0) - f0) * f;
}

fn distance_attenuation(dist: f32, falloff_mode: f32, radius: f32, max_dist: f32) -> f32 {
    if (falloff_mode < 0.5) {
        return 1.0;
    }
    let safe_max = max(max_dist, radius + 1.0);
    if (falloff_mode < 1.5) {
        // Smooth window from radius to falloff_distance.
        let t = clamp((dist - radius) / max(safe_max - radius, 1.0), 0.0, 1.0);
        return 1.0 - t * t * (3.0 - 2.0 * t);
    }
    // InverseSquareClamped with smooth outer cutoff.
    let ratio = dist / max(radius, 1.0);
    let inv_sq = 1.0 / (1.0 + ratio * ratio);
    let edge = clamp(1.0 - pow(dist / safe_max, 4.0), 0.0, 1.0);
    return inv_sq * edge * edge;
}

// Analytical studio environment lighting (3-point softboxes + cool-warm hemisphere).
// Note: in composition world coordinates, -Y is up.
fn eval_studio_env(dir: vec3<f32>, roughness: f32) -> vec3<f32> {
    let up = clamp(-dir.y, -1.0, 1.0);
    let sky_t = clamp(up * 0.5 + 0.5, 0.0, 1.0);
    let ground_col = vec3<f32>(0.08, 0.085, 0.10);
    let horizon_col = vec3<f32>(0.22, 0.24, 0.28);
    let zenith_col = vec3<f32>(0.42, 0.46, 0.54);
    let base_hemi = mix(
        mix(ground_col, horizon_col, smoothstep(0.0, 0.5, sky_t)),
        zenith_col,
        smoothstep(0.5, 1.0, sky_t),
    );

    let key_dir = normalize(vec3<f32>(0.45, -0.72, -0.52));
    let rim_dir = normalize(vec3<f32>(-0.68, -0.45, 0.58));
    let lobe_exp = mix(48.0, 2.0, roughness * roughness);
    let key_lobe = pow(max(dot(dir, key_dir), 0.0), lobe_exp) * mix(1.4, 0.25, roughness);
    let rim_lobe = pow(max(dot(dir, rim_dir), 0.0), lobe_exp * 0.7) * mix(0.75, 0.15, roughness);

    return base_hemi
        + vec3<f32>(1.0, 0.96, 0.90) * key_lobe
        + vec3<f32>(0.72, 0.84, 1.0) * rim_lobe;
}

fn linearize_persp_depth(d: f32, near_p: f32, far_p: f32) -> f32 {
    return (near_p * far_p) / max(far_p - d * (far_p - near_p), 1.0e-5);
}

fn vogel_disk_offset(idx: u32, count: u32) -> vec2<f32> {
    let r = sqrt((f32(idx) + 0.5) / f32(count));
    let theta = f32(idx) * 2.39996323;
    return vec2<f32>(cos(theta), sin(theta)) * r;
}

fn pcf_3x3_tex(
    tex: texture_depth_2d,
    base_uv: vec2<f32>,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    spread: vec2<f32>,
    depth_ref: f32,
) -> f32 {
    var lit_sum: f32 = 0.0;
    for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
        for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
            let offset = vec2<f32>(f32(dx), f32(dy)) * spread;
            let tap_uv = clamp(base_uv + offset, uv_min, uv_max);
            lit_sum = lit_sum + textureSampleCompareLevel(tex, shadow_sampler, tap_uv, depth_ref);
        }
    }
    return lit_sum / 9.0;
}

fn pcss_tex(
    tex: texture_depth_2d,
    light: LightEntry,
    ndc_z: f32,
    base_uv: vec2<f32>,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    inv_texel: vec2<f32>,
    depth_ref: f32,
    light_size_uv: f32,
) -> f32 {
    let tex_dims = vec2<i32>(textureDimensions(tex));
    let is_persp = light.shadow_pcss.y > 1.0e-5;
    let near_p = light.shadow_pcss.y;
    let far_p = max(light.shadow_pcss.z, near_p + 1.0);
    var lin_recv: f32 = ndc_z;
    var search_uv: f32 = clamp(light_size_uv * 0.35, 4.0 * inv_texel.x, 0.075);
    if (is_persp) {
        lin_recv = linearize_persp_depth(ndc_z, near_p, far_p);
        search_uv = clamp(
            light_size_uv * max((lin_recv - near_p) / max(lin_recv, near_p), 0.05),
            3.0 * inv_texel.x,
            0.075,
        );
    }

    var blocker_sum: f32 = 0.0;
    var blocker_count: f32 = 0.0;
    for (var k: u32 = 0u; k < 16u; k = k + 1u) {
        let tap_uv = clamp(base_uv + vogel_disk_offset(k, 16u) * search_uv, uv_min, uv_max);
        let coord = clamp(
            vec2<i32>(tap_uv * vec2<f32>(tex_dims)),
            vec2<i32>(0),
            tex_dims - vec2<i32>(1),
        );
        let d = textureLoad(tex, coord, 0);
        if (d < depth_ref) {
            blocker_sum = blocker_sum + d;
            blocker_count = blocker_count + 1.0;
        }
    }
    if (blocker_count < 0.5) {
        return 1.0;
    }

    let avg_blocker = blocker_sum / blocker_count;
    var penumbra_uv: f32 = 0.0;
    if (is_persp) {
        let lin_blocker = linearize_persp_depth(avg_blocker, near_p, far_p);
        penumbra_uv = max((lin_recv - lin_blocker) / max(lin_blocker, near_p), 0.0) * light_size_uv;
    } else {
        penumbra_uv = max(ndc_z - avg_blocker, 0.0) * light_size_uv;
    }

    let base_spread = max(light.shadow_params.z, 0.0) * inv_texel.x;
    let filter_uv = clamp(base_spread + penumbra_uv, 0.5 * inv_texel.x, 0.085);

    var lit_sum: f32 = 0.0;
    for (var j: u32 = 0u; j < 24u; j = j + 1u) {
        let tap_uv = clamp(base_uv + vogel_disk_offset(j, 24u) * filter_uv, uv_min, uv_max);
        lit_sum = lit_sum + textureSampleCompareLevel(tex, shadow_sampler, tap_uv, depth_ref);
    }
    return lit_sum / 24.0;
}

fn sample_shadow_pcf(light: LightEntry, world_pos: vec3<f32>, n_dot_l: f32) -> f32 {
    if (scene.counts_and_atlas.w < 0.5 || light.shadow_params.x < -0.5) {
        return 1.0;
    }
    let clip = light.shadow_vp * vec4<f32>(world_pos, 1.0);
    if (clip.w <= 1.0e-5) {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    if (ndc.x < -1.0 || ndc.x > 1.0 || ndc.y < -1.0 || ndc.y > 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }

    let layer = i32(round(light.shadow_params.x));
    let inv_texel = vec2<f32>(light.shadow_pcss.w, light.shadow_pcss.w);
    let pad = inv_texel * 0.5;
    let uv_min = pad;
    let uv_max = vec2<f32>(1.0) - pad;
    let base_uv = clamp(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5), uv_min, uv_max);

    let base_bias = max(light.shadow_params.w, 0.0005);
    let slope_bias = max(base_bias * (1.0 - n_dot_l), base_bias * 0.35);
    let depth_ref = clamp(ndc.z - slope_bias, 0.0, 1.0);
    let darkness = clamp(light.shadow_params.y, 0.0, 1.0);
    let light_size_uv = light.shadow_pcss.x;

    // Legacy fixed-radius 3x3 PCF when PCSS light size is disabled (0.0).
    if (light_size_uv <= 1.0e-5) {
        let spread = max(light.shadow_params.z, 0.5) * inv_texel;
        var pcf: f32 = 1.0;
        if (layer == 0) {
            pcf = pcf_3x3_tex(shadow_map_0, base_uv, uv_min, uv_max, spread, depth_ref);
        } else if (layer == 1) {
            pcf = pcf_3x3_tex(shadow_map_1, base_uv, uv_min, uv_max, spread, depth_ref);
        } else if (layer == 2) {
            pcf = pcf_3x3_tex(shadow_map_2, base_uv, uv_min, uv_max, spread, depth_ref);
        } else {
            pcf = pcf_3x3_tex(shadow_map_3, base_uv, uv_min, uv_max, spread, depth_ref);
        }
        return 1.0 - darkness * (1.0 - pcf);
    }

    // Distance-growing PCSS: 16-tap Vogel-disk blocker search + 24-tap penumbra PCF.
    var pcf: f32 = 1.0;
    if (layer == 0) {
        pcf = pcss_tex(shadow_map_0, light, ndc.z, base_uv, uv_min, uv_max, inv_texel, depth_ref, light_size_uv);
    } else if (layer == 1) {
        pcf = pcss_tex(shadow_map_1, light, ndc.z, base_uv, uv_min, uv_max, inv_texel, depth_ref, light_size_uv);
    } else if (layer == 2) {
        pcf = pcss_tex(shadow_map_2, light, ndc.z, base_uv, uv_min, uv_max, inv_texel, depth_ref, light_size_uv);
    } else {
        pcf = pcss_tex(shadow_map_3, light, ndc.z, base_uv, uv_min, uv_max, inv_texel, depth_ref, light_size_uv);
    }
    return 1.0 - darkness * (1.0 - pcf);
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

fn fog_factor(dist: f32) -> f32 {
    let mode = scene.fog_color_mode.w;
    let start_d = scene.fog_params.x;
    if (mode < 0.5 || dist <= start_d) {
        return 0.0;
    }
    if (mode < 1.5) {
        return clamp((dist - start_d) / max(scene.fog_params.y - start_d, 1.0e-4), 0.0, 1.0);
    }
    let d = dist - start_d;
    return clamp(1.0 - exp(-max(scene.fog_params.z, 0.0) * d), 0.0, 1.0);
}

fn apply_fog_rgb(rgb: vec3<f32>, dist: f32) -> vec3<f32> {
    let f = fog_factor(dist);
    return mix(rgb, scene.fog_color_mode.rgb, f);
}

fn shade_pbr_premul(in: VsOut) -> vec4<f32> {
    let tex_sample = textureSample(base_color_tex, base_color_sampler, in.uv);
    let base_rgba = tex_sample * draw_u.base_color * in.vert_color;
    let bounds = draw_u.crop_bounds;
    let d = vec4<f32>(in.local_xy - bounds.xy, bounds.zw - in.local_xy);
    if (any(d < vec4<f32>(0.0))) {
        return vec4<f32>(0.0, 0.0, 0.0, -1.0);
    }
    var tex_alpha = clamp(base_rgba.a, 0.0, 1.0);
    let feather = draw_u.crop_feather;
    if (any(feather > vec4<f32>(0.0))) {
        let span = select(vec4<f32>(1.0), feather, feather > vec4<f32>(0.0));
        let coverage = min(d, span) / span;
        let f = select(vec4<f32>(1.0), coverage, feather > vec4<f32>(0.0));
        tex_alpha *= f.x * f.y * f.z * f.w;
    }
    let layer_opacity = clamp(draw_u.pbr_params.w, 0.0, 1.0);
    let alpha = tex_alpha * layer_opacity;
    if (alpha <= draw_u.emissive_cutoff.w) {
        return vec4<f32>(0.0, 0.0, 0.0, -1.0);
    }

    let linear_tex_rgb = select(
        tex_sample.rgb,
        srgb_to_linear(tex_sample.rgb),
        scene.shading_flags.x > 0.5,
    );
    let raw_albedo = select(
        base_rgba.rgb,
        linear_tex_rgb * draw_u.base_color.rgb * in.vert_color.rgb,
        scene.shading_flags.x > 0.5,
    );
    let albedo = max(raw_albedo, vec3<f32>(0.0));

    let n_len = length(in.world_normal);
    var n = select(vec3<f32>(0.0, 0.0, -1.0), in.world_normal / n_len, n_len > 1.0e-5);
    let view_vec = scene.eye_and_ibl.xyz - in.world_pos;
    let v_len = length(view_vec);
    let v = select(vec3<f32>(0.0, 0.0, -1.0), view_vec / v_len, v_len > 1.0e-5);
    if (draw_u.flags.y > 0.5 && dot(n, v) < 0.0) {
        n = -n;
    }

    let metallic = clamp(draw_u.pbr_params.x, 0.0, 1.0);
    let roughness = clamp(draw_u.pbr_params.y, 0.04, 1.0);
    let f0 = mix(vec3<f32>(0.04), albedo, metallic);
    let n_dot_v = max(dot(n, v), 1.0e-4);
    let light_count = min(u32(round(scene.counts_and_atlas.x)), 8u);
    let receives_shadows = draw_u.flags.x > 0.5;
    let shadow_strength = clamp(draw_u.flags.w, 0.0, 1.0);
    let reflection = max(draw_u.surface_params.x, 0.0);
    let fresnel_glass = draw_u.surface_params.y > 0.5;

    if (draw_u.flags.z > 0.5) {
        let base_unlit = select(albedo, raw_albedo, scene.shading_flags.y > 0.5); // float32: let base_unlit = raw_albedo;
        var raw_unlit = base_unlit + draw_u.emissive_cutoff.rgb;
        if (receives_shadows && shadow_strength > 1.0e-5 && light_count > 0u) {
            var shadow_mul: f32 = 1.0;
            for (var i: u32 = 0u; i < light_count; i = i + 1u) {
                let light = scene.lights[i];
                if (light.shadow_params.x >= -0.5 && light.dir_intensity.w > 1.0e-5) {
                    let raw_vis = sample_shadow_pcf(light, in.world_pos, 0.75);
                    let vis = 1.0 - (1.0 - raw_vis) * shadow_strength;
                    shadow_mul = shadow_mul * vis;
                }
            }
            raw_unlit = raw_unlit * shadow_mul;
        }
        if (reflection > 1.0e-5) {
            let f_env = fresnel_schlick_roughness(n_dot_v, f0, roughness);
            let r_dir = reflect(-v, n);
            let env_refl = f_env * eval_studio_env(r_dir, roughness) * reflection;
            if (fresnel_glass) {
                let glass_cov = tex_alpha * smoothstep(0.0, 0.05, layer_opacity);
                let f_scalar = clamp(max(f_env.r, max(f_env.g, f_env.b)) * min(reflection, 1.0), 0.0, 1.0);
                let out_alpha = clamp(alpha + (1.0 - alpha) * f_scalar * glass_cov, 0.0, 1.0);
                let raw_premul = max(raw_unlit, vec3<f32>(0.0)) * alpha + env_refl * glass_cov;
                let fogged_premul = mix(raw_premul, scene.fog_color_mode.rgb * out_alpha, fog_factor(v_len));
                let clamped_unlit_glass = clamp(fogged_premul, vec3<f32>(0.0), vec3<f32>(out_alpha)); // float32: let clamped_unlit_glass = max(fogged_premul, vec3<f32>(0.0));
                let out_premul = select(clamped_unlit_glass, max(fogged_premul, vec3<f32>(0.0)), scene.shading_flags.y > 0.5);
                return vec4<f32>(out_premul, out_alpha);
            }
            raw_unlit = raw_unlit + env_refl;
        }
        let fogged_unlit = apply_fog_rgb(raw_unlit, v_len);
        let clamped_unlit = clamp(fogged_unlit, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let clamped_unlit = fogged_unlit;
        let out_unlit = select(clamped_unlit, fogged_unlit, scene.shading_flags.y > 0.5);
        return vec4<f32>(out_unlit * alpha, alpha);
    }

    var direct = vec3<f32>(0.0);
    var ambient = vec3<f32>(0.0);

    for (var i: u32 = 0u; i < light_count; i = i + 1u) {
        let light = scene.lights[i];
        let kind = light.pos_kind.w;
        let intensity = max(light.dir_intensity.w, 0.0);
        if (intensity <= 1.0e-5) {
            continue;
        }
        let light_col = light.color_falloff.rgb * intensity;

        if (kind < 0.5) {
            // Ambient light.
            ambient = ambient + light_col * albedo * (1.0 - metallic * 0.5);
            continue;
        }

        var l_dir = vec3<f32>(0.0, -1.0, 0.0);
        var atten: f32 = 1.0;

        if (kind < 1.5) {
            // Directional light.
            let dl = length(light.dir_intensity.xyz);
            let fwd = select(vec3<f32>(0.0, 0.0, 1.0), light.dir_intensity.xyz / dl, dl > 1.0e-5);
            l_dir = -fwd;
        } else {
            // Point or Spot light.
            let to_light = light.pos_kind.xyz - in.world_pos;
            let dist = max(length(to_light), 1.0e-4);
            l_dir = to_light / dist;
            atten = distance_attenuation(
                dist,
                light.color_falloff.w,
                light.attenuation_cone.x,
                light.attenuation_cone.y,
            );
            if (kind > 2.5) {
                // Spot cone attenuation.
                let dl = length(light.dir_intensity.xyz);
                let spot_fwd = select(vec3<f32>(0.0, 0.0, 1.0), light.dir_intensity.xyz / dl, dl > 1.0e-5);
                let cos_theta = dot(-l_dir, spot_fwd);
                let cos_outer = light.attenuation_cone.w;
                let cos_inner = max(light.attenuation_cone.z, cos_outer + 1.0e-4);
                let cone_t = clamp((cos_theta - cos_outer) / (cos_inner - cos_outer), 0.0, 1.0);
                atten = atten * cone_t * cone_t * (3.0 - 2.0 * cone_t);
            }
        }

        let n_dot_l = max(dot(n, l_dir), 0.0);
        if (n_dot_l <= 0.0 || atten <= 1.0e-5) {
            continue;
        }

        var shadow_vis: f32 = 1.0;
        if (receives_shadows && shadow_strength > 1.0e-5) {
            let raw_vis = sample_shadow_pcf(light, in.world_pos, n_dot_l);
            shadow_vis = 1.0 - (1.0 - raw_vis) * shadow_strength;
        }

        let h_raw = v + l_dir;
        let h_len = length(h_raw);
        let h = select(n, h_raw / h_len, h_len > 1.0e-5);
        let n_dot_h = max(dot(n, h), 0.0);
        let h_dot_v = max(dot(h, v), 0.0);

        let d = distribution_ggx(n_dot_h, roughness);
        let g = geometry_smith(n_dot_v, n_dot_l, roughness);
        let f = fresnel_schlick(h_dot_v, f0);
        let spec = (d * g * f) / max(4.0 * n_dot_v * n_dot_l, 1.0e-4);
        let k_d = (vec3<f32>(1.0) - f) * (1.0 - metallic);
        let brdf = k_d * (albedo / PI) + spec;

        direct = direct + brdf * light_col * atten * n_dot_l * shadow_vis;
    }

    // Procedural studio environment IBL (diffuse irradiance + roughness-modulated specular reflection).
    let ibl_strength = max(draw_u.pbr_params.z * scene.eye_and_ibl.w, 0.0);
    var ibl = vec3<f32>(0.0);
    if (ibl_strength > 1.0e-5) {
        let f_ibl = fresnel_schlick_roughness(n_dot_v, f0, roughness);
        let k_d_ibl = (vec3<f32>(1.0) - f_ibl) * (1.0 - metallic);
        let irradiance = eval_studio_env(n, 0.95);
        let r_dir = reflect(-v, n);
        let prefiltered = eval_studio_env(r_dir, roughness);
        let env_spec_scale = mix(0.85, 0.25, roughness);
        ibl = (k_d_ibl * irradiance * albedo + f_ibl * prefiltered * env_spec_scale) * ibl_strength;
    }

    var lit_rgb = direct + ambient + ibl + draw_u.emissive_cutoff.rgb;
    if (reflection > 1.0e-5) {
        let f_env = fresnel_schlick_roughness(n_dot_v, f0, roughness);
        let r_dir = reflect(-v, n);
        let env_refl = f_env * eval_studio_env(r_dir, roughness) * reflection;
        if (fresnel_glass) {
            let glass_cov = tex_alpha * smoothstep(0.0, 0.05, layer_opacity);
            let f_scalar = clamp(max(f_env.r, max(f_env.g, f_env.b)) * min(reflection, 1.0), 0.0, 1.0);
            let out_alpha = clamp(alpha + (1.0 - alpha) * f_scalar * glass_cov, 0.0, 1.0);
            let raw_premul = max(lit_rgb, vec3<f32>(0.0)) * alpha + env_refl * glass_cov;
            let fogged_premul = mix(raw_premul, scene.fog_color_mode.rgb * out_alpha, fog_factor(v_len));
            let clamped_glass = clamp(fogged_premul, vec3<f32>(0.0), vec3<f32>(out_alpha)); // float32: let clamped_glass = max(fogged_premul, vec3<f32>(0.0));
            let out_premul = select(clamped_glass, max(fogged_premul, vec3<f32>(0.0)), scene.shading_flags.y > 0.5);
            return vec4<f32>(out_premul, out_alpha);
        }
        lit_rgb = lit_rgb + env_refl;
    }

    let fogged_rgb = apply_fog_rgb(lit_rgb, v_len);
    let clamped_rgb = clamp(fogged_rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let clamped_rgb = max(fogged_rgb, vec3<f32>(0.0));
    let tone_rgb = select(clamped_rgb, max(fogged_rgb, vec3<f32>(0.0)), scene.shading_flags.y > 0.5);
    return vec4<f32>(tone_rgb * alpha, alpha);
}

@fragment
fn fs_pbr(in: VsOut) -> @location(0) vec4<f32> {
    let src = shade_pbr_premul(in);
    if (src.a < 0.0) {
        discard;
    }
    return src;
}

@fragment
fn fs_pbr_blend(in: VsOut) -> @location(0) vec4<f32> {
    let src = shade_pbr_premul(in);
    if (src.a < 0.0) {
        discard;
    }
    let dims = vec2<i32>(textureDimensions(base_tex));
    let coord = clamp(vec2<i32>(in.clip_pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let dst = textureLoad(base_tex, coord, 0);
    return src + dst * (1.0 - src.a);
}
