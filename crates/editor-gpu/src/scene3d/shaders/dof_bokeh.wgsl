// Physically-motivated Circle-of-Confusion (CoC) bokeh Depth-of-Field post-pass and
// premultiplied-to-straight finalization pass for the native 3D compositor.

struct DofUniforms {
    // xy: canvas dimensions in pixels, z: near_plane, w: far_plane
    size_and_planes: vec4<f32>,
    // x: focus_distance, y: aperture_px, z: blur_level, w: focal_length_px
    lens: vec4<f32>,
    // x: is_orthographic (>0.5), y: max_radius_px, z: unpremultiply_out (>0.5), w: encode_srgb_out (>0.5)
    flags: vec4<f32>,
}

@group(0) @binding(0) var color_tex: texture_2d<f32>;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var<uniform> dof: DofUniforms;

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((idx << 1u) & 2u), f32(idx & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

fn linear_depth(ndc_z: f32) -> f32 {
    let near_p = dof.size_and_planes.z;
    let far_p = dof.size_and_planes.w;
    if (dof.flags.x > 0.5) {
        return mix(near_p, far_p, clamp(ndc_z, 0.0, 1.0));
    }
    let denom = max(far_p - ndc_z * (far_p - near_p), 1.0e-5);
    return (near_p * far_p) / denom;
}

fn coc_radius_px(ndc_z: f32) -> f32 {
    if (ndc_z >= 0.999999) {
        return 0.0;
    }
    let z = linear_depth(ndc_z);
    let focus = max(dof.lens.x, 1.0);
    let aperture = max(dof.lens.y, 0.0);
    let blur_level = max(dof.lens.z, 0.0);
    let focal = max(dof.lens.w, 1.0);
    let raw = (abs(z - focus) / max(z, 1.0)) * aperture * blur_level * (focal / focus);
    return min(raw, dof.flags.y);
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

fn finalize_color(premul: vec4<f32>) -> vec4<f32> {
    var out = premul;
    if (dof.flags.z > 0.5) {
        if (premul.a <= 1.0e-6) {
            return vec4<f32>(0.0);
        }
        out = vec4<f32>(premul.rgb / premul.a, clamp(premul.a, 0.0, 1.0));
    }
    if (dof.flags.w > 0.5) {
        let clamped_rgb = clamp(out.rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let clamped_rgb = max(out.rgb, vec3<f32>(0.0));
        let rgb = select(clamped_rgb, max(out.rgb, vec3<f32>(0.0)), dof.flags.w > 1.5);
        out = vec4<f32>(linear_to_srgb(rgb), out.a);
    }
    return out;
}

@fragment
fn fs_unpremultiply(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(color_tex));
    let coord = clamp(vec2<i32>(pos.xy), vec2<i32>(0), dims - vec2<i32>(1));
    let c = textureLoad(color_tex, coord, 0);
    return finalize_color(c);
}

@fragment
fn fs_dof(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(color_tex));
    let max_coord = dims - vec2<i32>(1);
    let center_i = clamp(vec2<i32>(pos.xy), vec2<i32>(0), max_coord);
    let center_c = textureLoad(color_tex, center_i, 0);
    let center_d = textureLoad(depth_tex, center_i, 0);
    let center_z = linear_depth(center_d);
    let center_coc = coc_radius_px(center_d);

    let max_r = dof.flags.y;
    let search_r = max(center_coc, min(dof.lens.y * dof.lens.z * 0.35, max_r));
    if (search_r < 0.5) {
        return finalize_color(center_c);
    }

    var accum = center_c;
    var total_w = 1.0;

    // 24-tap Vogel disk spiral gather with depth-aware foreground bleed and sharp foreground protection.
    const TAPS: u32 = 24u;
    const GOLDEN_ANGLE: f32 = 2.39996323;
    for (var i = 0u; i < TAPS; i++) {
        let fi = f32(i) + 0.5;
        let r_norm = sqrt(fi / f32(TAPS));
        let angle = fi * GOLDEN_ANGLE;
        let dist = r_norm * search_r;
        let offset = vec2<f32>(cos(angle), sin(angle)) * dist;
        let sample_i = clamp(vec2<i32>(round(pos.xy + offset)), vec2<i32>(0), max_coord);
        let sample_d = textureLoad(depth_tex, sample_i, 0);
        let sample_z = linear_depth(sample_d);
        let sample_coc = coc_radius_px(sample_d);
        let sample_c = textureLoad(color_tex, sample_i, 0);

        // Foreground out-of-focus pixels bleed across background; background never bleeds over sharp foreground.
        var eff_coc = min(center_coc, sample_coc);
        if (sample_z + 1.0 < center_z) {
            eff_coc = sample_coc;
        }
        let w = smoothstep(dist - 0.75, dist + 0.75, eff_coc);
        if (w > 0.0) {
            accum += sample_c * w;
            total_w += w;
        }
    }

    return finalize_color(accum / max(total_w, 1.0e-6));
}
