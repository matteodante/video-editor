// Deterministic stateless frame-indexed 3D GPU particle simulation compute shader.
// Mirrors `editor_core::particles::evaluate_particle_slot` so random seek and sequential
// playback produce identical positions, velocities, sizes, and colors.

struct ParticleSimUniforms {
    // x: max_particles, y: seed, z: shape_kind (0=Point,1=Box,2=Sphere,3=Layer), w: sprite_kind
    counts_and_seed: vec4<u32>,
    // x: size_stop_count (1..=16), y: color_stop_count (1..=16), z: max_sim_steps, w: flags
    curve_counts: vec4<u32>,
    // x: time_sec, y: birth_rate, z: lifetime_sec, w: lifetime_randomness
    timing: vec4<f32>,
    // x: sim_dt, y: initial_speed, z: speed_randomness, w: spread_rad
    sim_params: vec4<f32>,
    // xyz: emitter origin in world space
    emitter_origin: vec4<f32>,
    // xyz: normalized emitter direction
    emitter_dir: vec4<f32>,
    // xyz: emitter shape dimensions
    shape_extents: vec4<f32>,
    // xyz: gravity, w: drag
    gravity_drag: vec4<f32>,
    // x: turbulence_strength, y: turbulence_scale, z: turbulence_speed, w: unused
    turbulence: vec4<f32>,
    // 16 packed (t, size) pairs across 8 vec4s
    size_stops: array<vec4<f32>, 8>,
    // 16 color stop times across 4 vec4s
    color_times: array<vec4<f32>, 4>,
    // 16 straight-alpha RGBA color stops
    color_values: array<vec4<f32>, 16>,
}

struct ParticleState {
    // xyz: world position, w: rendered diameter (world units)
    pos_size: vec4<f32>,
    // xyz: world velocity (world units / sec), w: normalized age [0, 1] (<0 = dead)
    vel_age: vec4<f32>,
    // rgba: straight-alpha color
    color: vec4<f32>,
    // x: rotation_rad, y: sprite_kind, z: alive (1.0 or 0.0), w: seed_phase
    attrs: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: ParticleSimUniforms;
@group(0) @binding(1) var<storage, read_write> particles: array<ParticleState>;

const TAU: f32 = 6.283185307179586;

fn pcg_hash(input: u32) -> u32 {
    let state = input * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn pcg_next_u32(state: ptr<function, u32>) -> u32 {
    let next = (*state) * 747796405u + 2891336453u;
    *state = next;
    let word = ((next >> ((next >> 28u) + 4u)) ^ next) * 277803737u;
    return (word >> 22u) ^ word;
}

fn pcg_next_f32(state: ptr<function, u32>) -> f32 {
    let bits = pcg_next_u32(state) >> 8u;
    return f32(bits) * (1.0 / 16777216.0);
}

fn lattice_potential(ix: i32, iy: i32, iz: i32, seed: u32) -> vec3<f32> {
    let h1 = pcg_hash(
        (bitcast<u32>(ix) * 374761393u)
            ^ (bitcast<u32>(iy) * 668265263u)
            ^ (bitcast<u32>(iz) * 2147483647u)
            ^ (seed * 0x27D4EB2Du),
    );
    let h2 = pcg_hash(h1 ^ 0x9E3779B9u);
    let h3 = pcg_hash(h2 ^ 0x85EBCA6Bu);
    let scale = 2.0 / 16777216.0;
    return vec3<f32>(
        f32(h1 >> 8u) * scale - 1.0,
        f32(h2 >> 8u) * scale - 1.0,
        f32(h3 >> 8u) * scale - 1.0,
    );
}

fn curl_noise_3d(p: vec3<f32>, seed: u32) -> vec3<f32> {
    let i = floor(p);
    let f = p - i;
    let ix = i32(i.x);
    let iy = i32(i.y);
    let iz = i32(i.z);

    let uu = f * f * (vec3<f32>(3.0) - 2.0 * f);
    let du = 6.0 * f * (vec3<f32>(1.0) - f);

    let c000 = lattice_potential(ix, iy, iz, seed);
    let c100 = lattice_potential(ix + 1, iy, iz, seed);
    let c010 = lattice_potential(ix, iy + 1, iz, seed);
    let c110 = lattice_potential(ix + 1, iy + 1, iz, seed);
    let c001 = lattice_potential(ix, iy, iz + 1, seed);
    let c101 = lattice_potential(ix + 1, iy, iz + 1, seed);
    let c011 = lattice_potential(ix, iy + 1, iz + 1, seed);
    let c111 = lattice_potential(ix + 1, iy + 1, iz + 1, seed);

    let x00 = mix(c000, c100, uu.x);
    let x10 = mix(c010, c110, uu.x);
    let x01 = mix(c001, c101, uu.x);
    let x11 = mix(c011, c111, uu.x);

    let y0 = mix(x00, x10, uu.y);
    let y1 = mix(x01, x11, uu.y);

    let dpsi_dz = (y1 - y0) * du.z;
    let dpsi_dy = mix(x10 - x00, x11 - x01, uu.z) * du.y;
    let dx0 = mix(c100 - c000, c110 - c010, uu.y);
    let dx1 = mix(c101 - c001, c111 - c011, uu.y);
    let dpsi_dx = mix(dx0, dx1, uu.z) * du.x;

    return vec3<f32>(
        dpsi_dy.z - dpsi_dz.y,
        dpsi_dz.x - dpsi_dx.z,
        dpsi_dx.y - dpsi_dy.x,
    );
}

fn get_size_stop(idx: u32) -> vec2<f32> {
    let v = u.size_stops[idx >> 1u];
    if ((idx & 1u) == 0u) {
        return v.xy;
    }
    return v.zw;
}

fn sample_size_curve(t_in: f32) -> f32 {
    let count = clamp(u.curve_counts.x, 1u, 16u);
    let t = clamp(t_in, 0.0, 1.0);
    let first = get_size_stop(0u);
    if (t <= first.x || count == 1u) {
        return first.y;
    }
    var prev = first;
    for (var i: u32 = 1u; i < count; i = i + 1u) {
        let cur = get_size_stop(i);
        if (t <= cur.x) {
            let span = max(cur.x - prev.x, 1.0e-6);
            let frac = clamp((t - prev.x) / span, 0.0, 1.0);
            return mix(prev.y, cur.y, frac);
        }
        prev = cur;
    }
    return prev.y;
}

fn get_color_time(idx: u32) -> f32 {
    let v = u.color_times[idx >> 2u];
    let lane = idx & 3u;
    if (lane == 0u) {
        return v.x;
    } else if (lane == 1u) {
        return v.y;
    } else if (lane == 2u) {
        return v.z;
    }
    return v.w;
}

fn sample_color_curve(t_in: f32) -> vec4<f32> {
    let count = clamp(u.curve_counts.y, 1u, 16u);
    let t = clamp(t_in, 0.0, 1.0);
    let first_t = get_color_time(0u);
    let first_c = u.color_values[0u];
    if (t <= first_t || count == 1u) {
        return first_c;
    }
    var prev_t = first_t;
    var prev_c = first_c;
    for (var i: u32 = 1u; i < count; i = i + 1u) {
        let cur_t = get_color_time(i);
        let cur_c = u.color_values[i];
        if (t <= cur_t) {
            let span = max(cur_t - prev_t, 1.0e-6);
            let frac = clamp((t - prev_t) / span, 0.0, 1.0);
            return mix(prev_c, cur_c, frac);
        }
        prev_t = cur_t;
        prev_c = cur_c;
    }
    return prev_c;
}

fn write_dead(idx: u32) {
    particles[idx] = ParticleState(
        vec4<f32>(0.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, -1.0),
        vec4<f32>(0.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, f32(u.counts_and_seed.w), 0.0, 0.0),
    );
}

@compute @workgroup_size(256, 1, 1)
fn cs_simulate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    let max_particles = u.counts_and_seed.x;
    if (idx >= max_particles) {
        return;
    }

    let time_sec = u.timing.x;
    let birth_rate = u.timing.y;
    let lifetime_sec = u.timing.z;
    let lifetime_rand = u.timing.w;

    if (time_sec < 0.0 || birth_rate <= 0.0) {
        write_dead(idx);
        return;
    }

    let slot_f = f32(idx);
    let emitted_f = time_sec * birth_rate;
    if (emitted_f < slot_f) {
        write_dead(idx);
        return;
    }

    let max_f = f32(max_particles);
    var generation = u32(max(floor((emitted_f - slot_f) / max_f), 0.0));
    var particle_id = generation * max_particles + idx;
    var birth_time = f32(particle_id) / birth_rate;
    if (birth_time > time_sec && generation > 0u) {
        generation = generation - 1u;
        particle_id = generation * max_particles + idx;
        birth_time = f32(particle_id) / birth_rate;
    }

    let age = time_sec - birth_time;
    if (age < 0.0) {
        write_dead(idx);
        return;
    }

    let seed = u.counts_and_seed.y;
    var rng = pcg_hash(seed ^ (particle_id * 0x9E3779B9u) ^ 0x85EBCA6Bu);
    let u0 = pcg_next_f32(&rng);
    let u1 = pcg_next_f32(&rng);
    let u2 = pcg_next_f32(&rng);
    let u3 = pcg_next_f32(&rng);
    let u4 = pcg_next_f32(&rng);
    let u5 = pcg_next_f32(&rng);
    let u6 = pcg_next_f32(&rng);
    let u7 = pcg_next_f32(&rng);

    let life = max(lifetime_sec * (1.0 + (u6 * 2.0 - 1.0) * lifetime_rand), 0.05);
    if (age >= life) {
        write_dead(idx);
        return;
    }

    let shape_kind = u.counts_and_seed.z;
    let ext = u.shape_extents.xyz;
    var spawn_offset = vec3<f32>(0.0);
    if (shape_kind == 1u) {
        spawn_offset = vec3<f32>((u0 - 0.5) * ext.x, (u1 - 0.5) * ext.y, (u2 - 0.5) * ext.z);
    } else if (shape_kind == 2u) {
        let z = u0 * 2.0 - 1.0;
        let phi = u1 * TAU;
        let r_xy = sqrt(max(1.0 - z * z, 0.0));
        let rad = ext.x * pow(max(u2, 1.0e-7), 0.33333334);
        spawn_offset = vec3<f32>(r_xy * cos(phi), r_xy * sin(phi), z) * rad;
    } else if (shape_kind == 3u) {
        spawn_offset = vec3<f32>((u0 - 0.5) * ext.x, (u1 - 0.5) * ext.y, 0.0);
    }

    var pos = u.emitter_origin.xyz + spawn_offset;

    let raw_dir = u.emitter_dir.xyz;
    var dir = vec3<f32>(0.0, -1.0, 0.0);
    if (dot(raw_dir, raw_dir) > 1.0e-8) {
        dir = normalize(raw_dir);
    }
    var ref_up = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(dir.y) >= 0.99) {
        ref_up = vec3<f32>(1.0, 0.0, 0.0);
    }
    let tangent = normalize(cross(ref_up, dir));
    let bitangent = cross(dir, tangent);

    let cos_max = cos(u.sim_params.w);
    let cos_theta = 1.0 - u3 * (1.0 - cos_max);
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    let phi = u4 * TAU;
    let vel_dir = tangent * (sin_theta * cos(phi)) + bitangent * (sin_theta * sin(phi)) + dir * cos_theta;
    let speed = max(u.sim_params.y * (1.0 + (u5 * 2.0 - 1.0) * u.sim_params.z), 0.0);
    var vel = vel_dir * speed;

    let gravity = u.gravity_drag.xyz;
    let drag = max(u.gravity_drag.w, 0.0);
    let turb_str = u.turbulence.x;
    let turb_scale = u.turbulence.y;
    let turb_speed = u.turbulence.z;
    let has_turb = abs(turb_str) > 1.0e-6 && turb_scale > 1.0e-7;

    let sim_dt = max(u.sim_params.x, 1.0e-4);
    let max_steps = clamp(u.curve_counts.z, 1u, 64u);
    let whole_steps = min(u32(floor(age / sim_dt)), max_steps);
    var t_sim = birth_time;

    for (var step: u32 = 0u; step < whole_steps; step = step + 1u) {
        var curl = vec3<f32>(0.0);
        if (has_turb) {
            curl = curl_noise_3d(pos * turb_scale + vec3<f32>(0.0, 0.0, t_sim * turb_speed), seed) * turb_str;
        }
        let acc = gravity + curl;
        let damp = 1.0 / (1.0 + drag * sim_dt);
        vel = (vel + acc * sim_dt) * damp;
        pos = pos + vel * sim_dt;
        t_sim = t_sim + sim_dt;
    }

    let rem = age - f32(whole_steps) * sim_dt;
    if (rem > 1.0e-6) {
        var curl = vec3<f32>(0.0);
        if (has_turb) {
            curl = curl_noise_3d(pos * turb_scale + vec3<f32>(0.0, 0.0, t_sim * turb_speed), seed) * turb_str;
        }
        let acc = gravity + curl;
        let damp = 1.0 / (1.0 + drag * rem);
        vel = (vel + acc * rem) * damp;
        pos = pos + vel * rem;
    }

    let norm_age = clamp(age / life, 0.0, 1.0);
    let size = max(sample_size_curve(norm_age), 0.0);
    let color = sample_color_curve(norm_age);
    let seed_phase = u7 * TAU;
    let rotation_rad = seed_phase + age * ((u5 - 0.5) * 4.0);

    particles[idx] = ParticleState(
        vec4<f32>(pos, size),
        vec4<f32>(vel, norm_age),
        color,
        vec4<f32>(rotation_rad, f32(u.counts_and_seed.w), 1.0, seed_phase),
    );
}
