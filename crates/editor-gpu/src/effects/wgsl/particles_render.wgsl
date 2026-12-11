// Instanced 3D camera-facing billboard + velocity-aligned vector motion blur sprite renderer.
// Integrates directly with the native 3D compositor's view-projection matrix and Depth32Float
// depth buffer, outputting premultiplied RGBA compatible with Rgba16Float and Rgba32Float targets.

struct ParticleRenderUniforms {
    view_proj: mat4x4<f32>,
    // xyz: camera right basis vector in world space, w: fps
    cam_right: vec4<f32>,
    // xyz: camera up basis vector in world space, w: motion_blur_stretch
    cam_up: vec4<f32>,
    // x: blend_mode (0=Alpha, 1=Additive), y: sprite_kind, z: opacity_scale, w: alpha_cutoff
    render_params: vec4<f32>,
    // x: width, y: height, z: near_plane, w: far_plane
    viewport: vec4<f32>,
}

struct ParticleState {
    pos_size: vec4<f32>,
    vel_age: vec4<f32>,
    color: vec4<f32>,
    attrs: vec4<f32>,
}

@group(0) @binding(0) var<uniform> r: ParticleRenderUniforms;
@group(0) @binding(1) var<storage, read> particles: array<ParticleState>;

@group(1) @binding(0) var sprite_tex: texture_2d<f32>;
@group(1) @binding(1) var sprite_sampler: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // x: sprite_kind, y: seed_phase, z: stretch_ratio, w: normalized_age
    @location(2) extra: vec4<f32>,
}

@vertex
fn vs_billboard(
    @builtin(vertex_index) v_idx: u32,
    @builtin(instance_index) inst_idx: u32,
) -> VsOut {
    let p = particles[inst_idx];
    var out: VsOut;

    if (p.attrs.z < 0.5 || p.pos_size.w <= 1.0e-5 || p.color.a <= r.render_params.w) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.uv = vec2<f32>(0.0);
        out.color = vec4<f32>(0.0);
        out.extra = vec4<f32>(0.0);
        return out;
    }

    var corner = vec2<f32>(0.0);
    var uv = vec2<f32>(0.0);
    switch v_idx {
        case 0u: {
            corner = vec2<f32>(-1.0, -1.0);
            uv = vec2<f32>(0.0, 1.0);
        }
        case 1u: {
            corner = vec2<f32>(1.0, -1.0);
            uv = vec2<f32>(1.0, 1.0);
        }
        case 2u: {
            corner = vec2<f32>(-1.0, 1.0);
            uv = vec2<f32>(0.0, 0.0);
        }
        case 3u: {
            corner = vec2<f32>(-1.0, 1.0);
            uv = vec2<f32>(0.0, 0.0);
        }
        case 4u: {
            corner = vec2<f32>(1.0, -1.0);
            uv = vec2<f32>(1.0, 1.0);
        }
        default: {
            corner = vec2<f32>(1.0, 1.0);
            uv = vec2<f32>(1.0, 0.0);
        }
    }

    let cam_right = r.cam_right.xyz;
    let cam_up = r.cam_up.xyz;
    let fps = max(r.cam_right.w, 1.0);
    let stretch = max(r.cam_up.w, 0.0);

    let radius = p.pos_size.w * 0.5;
    let vel = p.vel_age.xyz;
    let vel_plane = vec2<f32>(dot(vel, cam_right), dot(vel, cam_up));
    let speed_plane = length(vel_plane);

    var axis_u = cam_right;
    var axis_v = cam_up;
    var half_u = radius;
    let half_v = radius;
    var energy = 1.0;
    var stretch_ratio = 1.0;

    if (stretch > 1.0e-4 && speed_plane > 1.0e-3) {
        let dir2 = vel_plane / speed_plane;
        let perp2 = vec2<f32>(-dir2.y, dir2.x);
        axis_u = cam_right * dir2.x + cam_up * dir2.y;
        axis_v = cam_right * perp2.x + cam_up * perp2.y;
        let streak = min(speed_plane * (1.0 / fps) * stretch * 0.5, radius * 24.0);
        half_u = radius + streak;
        stretch_ratio = half_u / max(radius, 1.0e-4);
        energy = radius / (radius + streak * 0.45);
    } else {
        let c = cos(p.attrs.x);
        let s = sin(p.attrs.x);
        axis_u = cam_right * c + cam_up * s;
        axis_v = -cam_right * s + cam_up * c;
    }

    let world_pos = p.pos_size.xyz + axis_u * (corner.x * half_u) + axis_v * (corner.y * half_v);
    out.clip_pos = r.view_proj * vec4<f32>(world_pos, 1.0);
    out.uv = uv;
    out.color = vec4<f32>(p.color.rgb, clamp(p.color.a * r.render_params.z * energy, 0.0, 1.0));
    out.extra = vec4<f32>(p.attrs.y, p.attrs.w, stretch_ratio, p.vel_age.w);
    return out;
}

fn eval_procedural_mask(uv: vec2<f32>, sprite_kind: u32, phase: f32) -> f32 {
    let p = uv * 2.0 - vec2<f32>(1.0);
    let dist = length(p);
    if (dist >= 1.0) {
        return 0.0;
    }

    if (sprite_kind == 1u) {
        // Spark: crisp bright core with elliptical motion-axis tail.
        let core = exp(-dist * dist * 6.5);
        let halo = max(1.0 - dist, 0.0);
        return clamp(core * 0.85 + halo * halo * 0.35, 0.0, 1.0);
    }

    if (sprite_kind == 2u) {
        // Smoke: soft multi-lobe volumetric puff with feathered silhouette.
        let ang = atan2(p.y, p.x);
        let lobe = 0.82 + 0.14 * sin(ang * 3.0 + phase) + 0.08 * cos(ang * 5.0 - phase * 1.3);
        let d_norm = dist / max(lobe, 0.4);
        let edge = 1.0 - smoothstep(0.15, 1.0, d_norm);
        return edge * edge;
    }

    if (sprite_kind == 3u) {
        // Star: 4-point starburst with glowing core.
        let ax = abs(p.x);
        let ay = abs(p.y);
        let rays = exp(-ax * 8.0) * exp(-ay * 2.2) + exp(-ay * 8.0) * exp(-ax * 2.2);
        let core = exp(-dist * dist * 5.0);
        return clamp((core + rays * 0.75) * (1.0 - smoothstep(0.75, 1.0, dist)), 0.0, 1.0);
    }

    // Default (0u): SoftCircle radial falloff.
    let s = 1.0 - smoothstep(0.0, 1.0, dist);
    return s * s;
}

fn finalize_particle_output(rgb_in: vec3<f32>, alpha_in: f32) -> vec4<f32> {
    let alpha = clamp(alpha_in, 0.0, 1.0);
    if (alpha <= r.render_params.w) {
        discard;
    }
    let rgb = clamp(rgb_in, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let rgb = max(rgb_in, vec3<f32>(0.0));
    return vec4<f32>(rgb * alpha, alpha);
}

@fragment
fn fs_procedural(in: VsOut) -> @location(0) vec4<f32> {
    let sprite_kind = u32(round(in.extra.x));
    let mask = eval_procedural_mask(in.uv, sprite_kind, in.extra.y);
    return finalize_particle_output(in.color.rgb, in.color.a * mask);
}

@fragment
fn fs_textured(in: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sprite_tex, sprite_sampler, in.uv);
    return finalize_particle_output(in.color.rgb * texel.rgb, in.color.a * clamp(texel.a, 0.0, 1.0));
}
