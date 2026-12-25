//! Deterministic evaluation and time-integrated simulation of keyframed 3D particle lanes.
//!
//! Evaluates all 7 registered `PropertyId::Particle*` lanes (`particleBirthRate`,
//! `particleLongevity`, `particleVelocity`, `particleGravity`, `particleSize`, `particleColor`,
//! `particleSeed`) through the expression/link/keyframe graph and deterministically integrates
//! particle emission and motion from clip start so scrubbing, random seeking, and export produce
//! bit-identical particles.

use crate::compose::Scene;
use crate::keyframes::{Easing, UnifiedKeyframe, timing};
use crate::particles::{
    EmitterShape, MAX_PARTICLES_LIMIT, MAX_SIM_STEPS, ParticleSample, ParticleSystemSpec,
    curl_noise_3d, pcg_hash, pcg_next_f32, sample_color_curve, sample_size_curve,
};
use crate::project::Layer;
use crate::scene3d::world_matrix_3d;
use editor_types::property::PropertyId;
use glam::Vec3;
use std::f32::consts::TAU;

/// All registered particle properties that can carry keyframes, links or expressions.
pub const PARTICLE_PROPERTIES: &[PropertyId] = &[
    PropertyId::ParticleBirthRate,
    PropertyId::ParticleLongevity,
    PropertyId::ParticleVelocity,
    PropertyId::ParticleGravity,
    PropertyId::ParticleSize,
    PropertyId::ParticleColor,
    PropertyId::ParticleSeed,
];

/// Evaluated values of all particle lanes at one composition frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimatedParticleProps {
    pub birth_rate: f32,
    pub lifetime_sec: f32,
    pub initial_speed: f32,
    pub gravity_y: f32,
    pub size: f32,
    pub size_overridden: bool,
    pub color: [f32; 4],
    pub color_overridden: bool,
    pub seed: u32,
}

/// Peak particle diameter from `size_over_life` (base value for `PropertyId::ParticleSize`).
pub fn peak_particle_size(spec: &ParticleSystemSpec) -> f64 {
    let peak = spec
        .visual
        .size_over_life
        .iter()
        .map(|(_, s)| *s)
        .filter(|s| s.is_finite() && *s >= 0.0)
        .fold(0.0_f32, f32::max);
    if peak > 0.0 { f64::from(peak) } else { 8.0 }
}

/// Base RGBA color from `color_over_life` (base value for `PropertyId::ParticleColor`).
/// Picks RGB from the peak-alpha stop with `alpha = 1.0` so fade-in presets (Snow, Dust, Smoke)
/// keep particles visible when `particleColor` is keyed.
pub fn base_particle_color(spec: &ParticleSystemSpec) -> [f32; 4] {
    match spec
        .visual
        .color_over_life
        .iter()
        .max_by(|a, b| a.1[3].total_cmp(&b.1[3]))
    {
        Some((_, [r, g, b, _])) => [*r, *g, *b, 1.0],
        None => [1.0, 1.0, 1.0, 1.0],
    }
}

/// Returns true when `layer_id` has any non-empty lane, enabled link, or enabled expression on a
/// `PropertyId::Particle*` property.
pub fn has_animated_particle_lanes(scene: &Scene<'_>, layer_id: &str) -> bool {
    let Some(kf) = scene.timeline.keyframes(layer_id) else {
        return false;
    };
    PARTICLE_PROPERTIES.iter().any(|prop| {
        !kf.lane(prop).is_empty()
            || kf.links.iter().any(|l| l.enabled && &l.target == prop)
            || kf
                .expressions
                .iter()
                .any(|e| e.enabled && &e.target == prop)
    })
}

fn lane_active(scene: &Scene<'_>, layer_id: &str, prop: &PropertyId) -> bool {
    let Some(kf) = scene.timeline.keyframes(layer_id) else {
        return false;
    };
    !kf.lane(prop).is_empty()
        || kf.links.iter().any(|l| l.enabled && &l.target == prop)
        || kf
            .expressions
            .iter()
            .any(|e| e.enabled && &e.target == prop)
}

pub(crate) fn eval_particle_color_lane(
    lane: &[UnifiedKeyframe],
    rel_frame: f64,
    base: [f32; 4],
) -> [f32; 4] {
    let mut pts: Vec<(f64, [f32; 4], &UnifiedKeyframe)> = lane
        .iter()
        .filter_map(|k| {
            k.value
                .as_color_rgba()
                .map(|c| (k.frame, c, k))
                .or_else(|| {
                    k.value
                        .as_vec3()
                        .map(|v| (k.frame, [v[0] as f32, v[1] as f32, v[2] as f32, 1.0], k))
                })
        })
        .collect();
    if pts.is_empty() {
        return base;
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    if pts.len() == 1 || rel_frame <= pts[0].0 {
        return pts[0].1;
    }
    if rel_frame >= pts[pts.len() - 1].0 {
        return pts[pts.len() - 1].1;
    }
    for pair in pts.windows(2) {
        let (f0, v0, k0) = pair[0];
        let (f1, v1, _) = pair[1];
        if f0 <= rel_frame && f1 > rel_frame {
            let span = f1 - f0;
            if span <= 0.0 || k0.easing == Easing::Hold {
                return v0;
            }
            let p = timing((rel_frame - f0) / span, k0.easing, k0.config.as_ref()) as f32;
            return [
                v0[0] + (v1[0] - v0[0]) * p,
                v0[1] + (v1[1] - v0[1]) * p,
                v0[2] + (v1[2] - v0[2]) * p,
                v0[3] + (v1[3] - v0[3]) * p,
            ];
        }
    }
    base
}

fn eval_scalar_prop(
    scene: &Scene<'_>,
    layer: &Layer,
    prop: &PropertyId,
    base: f64,
    frame: f64,
) -> f64 {
    let v = crate::graph::eval_scalar(
        scene,
        &layer.id,
        layer.from as f64,
        prop,
        base,
        frame,
        scene.fps,
    );
    if v.is_finite() { v } else { base }
}

/// Evaluates all registered particle properties on `layer` at composition `frame`.
pub fn evaluate_particle_props_at(
    scene: &Scene<'_>,
    layer: &Layer,
    spec: &ParticleSystemSpec,
    frame: f64,
) -> AnimatedParticleProps {
    let max_rate = f64::from(MAX_PARTICLES_LIMIT) * 10.0;
    let birth_rate = eval_scalar_prop(
        scene,
        layer,
        &PropertyId::ParticleBirthRate,
        f64::from(spec.birth_rate),
        frame,
    )
    .clamp(0.0, max_rate) as f32;
    let lifetime_sec = eval_scalar_prop(
        scene,
        layer,
        &PropertyId::ParticleLongevity,
        f64::from(spec.lifetime_sec),
        frame,
    )
    .clamp(0.05, 60.0) as f32;
    let initial_speed = eval_scalar_prop(
        scene,
        layer,
        &PropertyId::ParticleVelocity,
        f64::from(spec.initial_speed),
        frame,
    )
    .max(0.0) as f32;
    let gravity_y = eval_scalar_prop(
        scene,
        layer,
        &PropertyId::ParticleGravity,
        f64::from(spec.physics.gravity[1]),
        frame,
    ) as f32;
    let base_size = peak_particle_size(spec);
    let size_overridden = lane_active(scene, &layer.id, &PropertyId::ParticleSize);
    let size = if size_overridden {
        eval_scalar_prop(scene, layer, &PropertyId::ParticleSize, base_size, frame).max(0.0) as f32
    } else {
        base_size as f32
    };
    let seed = eval_scalar_prop(
        scene,
        layer,
        &PropertyId::ParticleSeed,
        f64::from(spec.seed),
        frame,
    )
    .round()
    .clamp(0.0, f64::from(u32::MAX)) as u32;

    let base_color = base_particle_color(spec);
    let color_overridden = lane_active(scene, &layer.id, &PropertyId::ParticleColor);
    let color = if color_overridden {
        let rel = frame - layer.from as f64;
        let has_expr = scene.timeline.keyframes(&layer.id).is_some_and(|kf| {
            kf.expressions
                .iter()
                .any(|e| e.enabled && e.target == PropertyId::ParticleColor)
        });
        if has_expr {
            crate::graph::property_value(
                scene,
                &layer.id,
                &PropertyId::ParticleColor,
                frame,
                scene.fps,
            )
            .ok()
            .and_then(|v| {
                v.as_color_rgba().or_else(|| {
                    v.as_vec3()
                        .map(|rgb| [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 1.0])
                })
            })
            .unwrap_or_else(|| {
                scene
                    .timeline
                    .keyframes(&layer.id)
                    .map_or(base_color, |kf| {
                        eval_particle_color_lane(
                            kf.lane(&PropertyId::ParticleColor),
                            rel,
                            base_color,
                        )
                    })
            })
        } else {
            scene
                .timeline
                .keyframes(&layer.id)
                .map_or(base_color, |kf| {
                    eval_particle_color_lane(kf.lane(&PropertyId::ParticleColor), rel, base_color)
                })
        }
    } else {
        base_color
    };

    AnimatedParticleProps {
        birth_rate,
        lifetime_sec,
        initial_speed,
        gravity_y,
        size,
        size_overridden,
        color,
        color_overridden,
        seed,
    }
}

struct BirthWindow {
    rel_frame: i64,
    id_start: u64,
    id_end: u64,
    emitted_start: f64,
    emitted_end: f64,
}

fn has_link_or_expr(scene: &Scene<'_>, layer_id: &str, prop: &PropertyId) -> bool {
    let Some(kf) = scene.timeline.keyframes(layer_id) else {
        return false;
    };
    kf.links.iter().any(|l| l.enabled && &l.target == prop)
        || kf
            .expressions
            .iter()
            .any(|e| e.enabled && &e.target == prop)
}

fn max_longevity_bound_sec(scene: &Scene<'_>, layer: &Layer, spec: &ParticleSystemSpec) -> f32 {
    if has_link_or_expr(scene, &layer.id, &PropertyId::ParticleLongevity) {
        return 60.0;
    }
    let Some(kf) = scene.timeline.keyframes(&layer.id) else {
        return spec.lifetime_sec.clamp(0.05, 60.0);
    };
    let lane = kf.lane(&PropertyId::ParticleLongevity);
    if lane.is_empty() {
        return spec.lifetime_sec.clamp(0.05, 60.0);
    }
    let simple_easing = lane
        .iter()
        .all(|k| matches!(k.easing, Easing::Linear | Easing::Hold) && k.config.is_none());
    if !simple_easing {
        return 60.0;
    }
    lane.iter()
        .filter_map(|k| k.value.as_scalar())
        .filter(|v| v.is_finite())
        .fold(0.05_f64, f64::max)
        .clamp(0.05, 60.0) as f32
}

/// Sums clamped `particleBirthRate` across integer relative frames `[start_k, end_k_exclusive)`.
/// Uses O(K) analytical integration for constant/hold/linear segments when no link or expression
/// drives `particleBirthRate`, falling back to per-frame evaluation only for curved/linked spans.
pub(crate) fn sum_birth_rate_frames(
    scene: &Scene<'_>,
    layer: &Layer,
    spec: &ParticleSystemSpec,
    start_k: i64,
    end_k_exclusive: i64,
) -> f64 {
    if end_k_exclusive <= start_k {
        return 0.0;
    }
    let max_rate = f64::from(MAX_PARTICLES_LIMIT) * 10.0;
    let sum_brute = |lo: i64, hi: i64| -> f64 {
        let mut acc = 0.0_f64;
        for k in lo..hi {
            acc += eval_scalar_prop(
                scene,
                layer,
                &PropertyId::ParticleBirthRate,
                f64::from(spec.birth_rate),
                (layer.from + k) as f64,
            )
            .clamp(0.0, max_rate);
        }
        acc
    };
    if has_link_or_expr(scene, &layer.id, &PropertyId::ParticleBirthRate) {
        return sum_brute(start_k, end_k_exclusive);
    }
    let lane = scene
        .timeline
        .keyframes(&layer.id)
        .map(|kf| kf.lane(&PropertyId::ParticleBirthRate))
        .unwrap_or(&[]);
    let mut pts: Vec<(f64, f64, &UnifiedKeyframe)> = lane
        .iter()
        .filter_map(|k| {
            k.value
                .as_scalar()
                .filter(|v| v.is_finite())
                .map(|v| (k.frame, v, k))
        })
        .collect();
    if pts.is_empty() {
        return ((end_k_exclusive - start_k) as f64)
            * f64::from(spec.birth_rate).clamp(0.0, max_rate);
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut total = 0.0_f64;
    let mut cur = start_k;

    // Leading flat region: integer k <= pts[0].frame
    let lead_end = (pts[0].0.floor() as i64)
        .saturating_add(1)
        .min(end_k_exclusive);
    if cur < lead_end {
        total += ((lead_end - cur) as f64) * pts[0].1.clamp(0.0, max_rate);
        cur = lead_end;
    }

    // Interior segments: pts[i].frame <= k < pts[i+1].frame
    for pair in pts.windows(2) {
        if cur >= end_k_exclusive {
            break;
        }
        let (f0, v0, k0) = pair[0];
        let (f1, v1, _) = pair[1];
        let seg_end = (f1.ceil() as i64).min(end_k_exclusive);
        if cur >= seg_end {
            continue;
        }
        let span = f1 - f0;
        if span <= 0.0 || k0.easing == Easing::Hold {
            total += ((seg_end - cur) as f64) * v0.clamp(0.0, max_rate);
        } else if k0.easing == Easing::Linear
            && k0.config.is_none()
            && (0.0..=max_rate).contains(&v0)
            && (0.0..=max_rate).contains(&v1)
        {
            let n = (seg_end - cur) as f64;
            let r_first = v0 + (v1 - v0) * ((cur as f64 - f0) / span);
            let r_last = v0 + (v1 - v0) * (((seg_end - 1) as f64 - f0) / span);
            total += n * 0.5 * (r_first + r_last);
        } else {
            total += sum_brute(cur, seg_end);
        }
        cur = seg_end;
    }

    // Trailing flat region: integer k >= pts[last].frame
    if cur < end_k_exclusive {
        let last_v = pts[pts.len() - 1].1.clamp(0.0, max_rate);
        total += ((end_k_exclusive - cur) as f64) * last_v;
    }
    total
}

/// Deterministically integrates an animated particle emitter from clip start (`layer.from`) up to
/// `frame`, respecting time-varying birth rate, lifetime, initial speed, gravity, size, color,
/// seed, and 3D emitter world position.
pub fn simulate_animated_particles(
    scene: &Scene<'_>,
    layer: &Layer,
    base_spec: &ParticleSystemSpec,
    frame: i64,
    fps: f32,
) -> Vec<ParticleSample> {
    let spec = base_spec.sanitized();
    let rel_target = frame - layer.from;
    if rel_target < 0 || spec.max_particles == 0 {
        return Vec::new();
    }
    let fps_safe = if fps.is_finite() { fps.max(1.0) } else { 30.0 };
    let fps_f64 = f64::from(fps_safe);
    let target_time = (rel_target as f32) / fps_safe;
    let max_p = spec.max_particles.min(MAX_PARTICLES_LIMIT);

    // Phase 1: skip expired prefix frames analytically in O(K), then walk only the live window.
    let max_life_bound = max_longevity_bound_sec(scene, layer, &spec);
    let max_life_frames =
        ((max_life_bound * (1.0 + spec.lifetime_randomness)) * fps_safe).ceil() as i64 + 1;
    let window_start = (rel_target - max_life_frames).max(0);
    let mut cumulative = sum_birth_rate_frames(scene, layer, &spec, 0, window_start) / fps_f64;

    let mut windows: Vec<BirthWindow> = Vec::new();
    let mut max_life_seen = spec.lifetime_sec * (1.0 + spec.lifetime_randomness);

    for k in window_start..=rel_target {
        let comp_f = (layer.from + k) as f64;
        let rate = eval_scalar_prop(
            scene,
            layer,
            &PropertyId::ParticleBirthRate,
            f64::from(spec.birth_rate),
            comp_f,
        )
        .clamp(0.0, f64::from(MAX_PARTICLES_LIMIT) * 10.0);
        let life = eval_scalar_prop(
            scene,
            layer,
            &PropertyId::ParticleLongevity,
            f64::from(spec.lifetime_sec),
            comp_f,
        )
        .clamp(0.05, 60.0) as f32;

        let emitted_start = cumulative;
        let id_start = emitted_start.floor() as u64;
        cumulative += rate / fps_f64;
        let emitted_end = cumulative;
        let id_end = emitted_end.floor() as u64;

        let max_life_k = life * (1.0 + spec.lifetime_randomness);
        let k_time = (k as f32) / fps_safe;
        if (target_time - k_time) <= max_life_k && id_end > id_start {
            max_life_seen = max_life_seen.max(max_life_k);
            windows.push(BirthWindow {
                rel_frame: k,
                id_start,
                id_end,
                emitted_start,
                emitted_end,
            });
        }
    }

    let total_emitted = cumulative.floor() as u64;
    let min_kept_id = total_emitted.saturating_sub(u64::from(max_p));
    let Some(first_k) = windows
        .iter()
        .find(|w| w.id_end > min_kept_id)
        .map(|w| w.rel_frame)
    else {
        return Vec::new();
    };

    // Pre-sample time-varying gravity across `[first_k..=rel_target]` for O(1) lookup per step.
    let grav_len = (rel_target - first_k + 1) as usize;
    let mut gravity_y_samples = Vec::with_capacity(grav_len);
    for k in first_k..=rel_target {
        let gy = eval_scalar_prop(
            scene,
            layer,
            &PropertyId::ParticleGravity,
            f64::from(spec.physics.gravity[1]),
            (layer.from + k) as f64,
        ) as f32;
        gravity_y_samples.push(gy);
    }
    let gravity_y_at = |t_sec: f32| -> f32 {
        let f_idx = (t_sec * fps_safe) - (first_k as f32);
        let lo = (f_idx.floor() as isize).clamp(0, (grav_len - 1) as isize) as usize;
        let hi = (lo + 1).min(grav_len - 1);
        let frac = (f_idx - (lo as f32)).clamp(0.0, 1.0);
        gravity_y_samples[lo] + (gravity_y_samples[hi] - gravity_y_samples[lo]) * frac
    };

    let target_props = evaluate_particle_props_at(scene, layer, &spec, frame as f64);
    let base_peak_size = peak_particle_size(&spec) as f32;
    let size_scale = if target_props.size_overridden {
        if base_peak_size > 1.0e-6 {
            target_props.size / base_peak_size
        } else {
            1.0
        }
    } else {
        1.0
    };

    let base_dt = 1.0 / (fps_safe * (spec.substeps_per_frame.clamp(1, 8) as f32));
    let sim_dt = base_dt.max(max_life_seen / (MAX_SIM_STEPS as f32));

    let raw_dir = Vec3::from_array(spec.emitter_direction);
    let dir = if raw_dir.length_squared() > 1.0e-8 {
        raw_dir.normalize()
    } else {
        Vec3::NEG_Y
    };
    let ref_up = if dir.y.abs() < 0.99 { Vec3::Y } else { Vec3::X };
    let tangent = ref_up.cross(dir).normalize();
    let bitangent = dir.cross(tangent);
    let cos_max = spec.emitter_spread_deg.to_radians().cos();

    let gx = spec.physics.gravity[0];
    let gz = spec.physics.gravity[2];
    let drag = spec.physics.drag;
    let turb_str = spec.physics.turbulence_strength;
    let turb_scale = spec.physics.turbulence_scale;
    let turb_speed = spec.physics.turbulence_speed;
    let has_turb = turb_str.abs() > 1.0e-6 && turb_scale > 1.0e-7;

    let mut out = Vec::new();
    for w in &windows {
        let start_id = w.id_start.max(min_kept_id);
        if start_id >= w.id_end {
            continue;
        }
        let w_props =
            evaluate_particle_props_at(scene, layer, &spec, (layer.from + w.rel_frame) as f64);
        let world_k = world_matrix_3d(scene, &layer.id, layer.from + w.rel_frame);
        let origin_k = world_k.transform_point3(Vec3::from_array(spec.emitter_origin));
        let span = (w.emitted_end - w.emitted_start).max(1.0e-9);

        for pid in start_id..w.id_end {
            let frac = (((pid + 1) as f64 - w.emitted_start) / span).clamp(0.0, 1.0) as f32;
            let birth_time = ((w.rel_frame as f32) + frac) / fps_safe;
            let age = target_time - birth_time;
            if age < 0.0 {
                continue;
            }
            let pid32 = pid as u32;
            let mut rng =
                pcg_hash(w_props.seed ^ pid32.wrapping_mul(0x9E37_79B9u32) ^ 0x85EB_CA6Bu32);
            let u0 = pcg_next_f32(&mut rng);
            let u1 = pcg_next_f32(&mut rng);
            let u2 = pcg_next_f32(&mut rng);
            let u3 = pcg_next_f32(&mut rng);
            let u4 = pcg_next_f32(&mut rng);
            let u5 = pcg_next_f32(&mut rng);
            let u6 = pcg_next_f32(&mut rng);
            let u7 = pcg_next_f32(&mut rng);

            let life = (w_props.lifetime_sec * (1.0 + (u6 * 2.0 - 1.0) * spec.lifetime_randomness))
                .max(0.05);
            if age >= life {
                continue;
            }

            let spawn_offset = match spec.emitter_shape {
                EmitterShape::Point => Vec3::ZERO,
                EmitterShape::Box { size } => Vec3::new(
                    (u0 - 0.5) * size[0],
                    (u1 - 0.5) * size[1],
                    (u2 - 0.5) * size[2],
                ),
                EmitterShape::Sphere { radius } => {
                    let z = u0 * 2.0 - 1.0;
                    let phi = u1 * TAU;
                    let r_xy = (1.0 - z * z).max(0.0).sqrt();
                    let rad = radius * u2.max(1.0e-7).powf(1.0 / 3.0);
                    Vec3::new(r_xy * phi.cos(), r_xy * phi.sin(), z) * rad
                }
                EmitterShape::Layer { width, height } => {
                    Vec3::new((u0 - 0.5) * width, (u1 - 0.5) * height, 0.0)
                }
            };
            let mut pos = origin_k + spawn_offset;

            let cos_theta = 1.0 - u3 * (1.0 - cos_max);
            let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
            let phi = u4 * TAU;
            let vel_dir = tangent * (sin_theta * phi.cos())
                + bitangent * (sin_theta * phi.sin())
                + dir * cos_theta;
            let speed =
                (w_props.initial_speed * (1.0 + (u5 * 2.0 - 1.0) * spec.speed_randomness)).max(0.0);
            let mut vel = vel_dir * speed;

            let whole_steps = ((age / sim_dt).floor() as u32).min(MAX_SIM_STEPS);
            let mut t_sim = birth_time;
            let mut advance = |dt: f32| {
                let curl = if has_turb {
                    curl_noise_3d(
                        pos * turb_scale + Vec3::new(0.0, 0.0, t_sim * turb_speed),
                        w_props.seed,
                    ) * turb_str
                } else {
                    Vec3::ZERO
                };
                let acc = Vec3::new(gx, gravity_y_at(t_sim), gz) + curl;
                vel = (vel + acc * dt) / (1.0 + drag * dt);
                pos += vel * dt;
                t_sim += dt;
            };
            for _ in 0..whole_steps {
                advance(sim_dt);
            }
            let rem = age - (whole_steps as f32) * sim_dt;
            if rem > 1.0e-6 {
                advance(rem);
            }

            let norm_age = (age / life).clamp(0.0, 1.0);
            let raw_size = sample_size_curve(&spec.visual.size_over_life, norm_age).max(0.0);
            let size = if target_props.size_overridden && base_peak_size <= 1.0e-6 {
                target_props.size.max(0.0)
            } else {
                (raw_size * size_scale).max(0.0)
            };
            let mut color = sample_color_curve(&spec.visual.color_over_life, norm_age);
            if target_props.color_overridden {
                color[0] = target_props.color[0];
                color[1] = target_props.color[1];
                color[2] = target_props.color[2];
                color[3] = (color[3] * target_props.color[3]).clamp(0.0, 1.0);
            }
            let seed_phase = u7 * TAU;
            let rotation_rad = seed_phase + age * ((u5 - 0.5) * 4.0);

            out.push(ParticleSample {
                position: pos.to_array(),
                velocity: vel.to_array(),
                size,
                normalized_age: norm_age,
                color,
                rotation_rad,
                alive: true,
                seed_phase,
            });
            if out.len() >= max_p as usize {
                break;
            }
        }
        if out.len() >= max_p as usize {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Project, SCHEMA_VERSION};

    fn project_with_particle_keyframes(lanes_json: &str) -> Project {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{
                        "id": "p1", "type": "null", "trackId": "t0", "from": 0, "durationInFrames": 180,
                        "transform3d": {{"is3d": true, "position": [0, 0, 0]}},
                        "metadata": {{
                            "particleSystem": {{
                                "emitterShape": {{"kind": "point"}}, "emitterOrigin": [0, 0, 0],
                                "emitterDirection": [0, -1, 0], "emitterSpreadDeg": 15,
                                "initialSpeed": 200, "speedRandomness": 0,
                                "physics": {{"gravity": [0, 0, 0], "drag": 0, "turbulenceStrength": 0, "turbulenceScale": 0.01, "turbulenceSpeed": 0}},
                                "visual": {{"sizeOverLife": [[0, 10], [1, 10]], "colorOverLife": [[0, [1, 1, 1, 1]], [1, [1, 1, 1, 1]]], "spriteKind": "softCircle", "motionBlurStretch": 0, "blendMode": "alpha"}},
                                "seed": 7, "birthRate": 30, "lifetimeSec": 2.0, "lifetimeRandomness": 0, "maxParticles": 500, "substepsPerFrame": 1
                            }}
                        }}
                    }}],
                    "transitions": [],
                    "keyframes": [{{"itemId": "p1", "lanes": [{lanes_json}]}}]
                }}
            }}"#
        );
        Project::parse(&json).expect("parse particle project")
    }

    #[test]
    fn birth_rate_burst_integrates_over_time_and_persists_after_rate_drops_to_zero() {
        let project = project_with_particle_keyframes(
            r#"{"property": "particleBirthRate", "keyframes": [
                {"frame": 0, "value": 300, "easing": "hold"},
                {"frame": 10, "value": 0, "easing": "hold"}
            ]}"#,
        );
        let scene = Scene::root(&project);
        let layer = scene.timeline.layer("p1").expect("layer");
        let spec = ParticleSystemSpec::from_layer(layer).expect("spec");
        assert!(has_animated_particle_lanes(&scene, "p1"));

        // At frame 15 (0.5s), birthRate is now 0, yet the ~100 particles born in frames 0..9
        // must still be alive because lifetimeSec = 2.0s!
        let f15 = simulate_animated_particles(&scene, layer, &spec, 15, 30.0);
        assert!(
            (95..=105).contains(&f15.len()),
            "expected ~100 live burst particles at frame 15, got {}",
            f15.len()
        );

        // At frame 80 (2.67s > 2.0s lifetime + 0.33s burst), all burst particles have expired.
        let f80 = simulate_animated_particles(&scene, layer, &spec, 80, 30.0);
        assert!(
            f80.is_empty(),
            "expected 0 live particles after burst expired, got {}",
            f80.len()
        );

        // Deterministic across random seeks (scrub backward/forward).
        let f15_again = simulate_animated_particles(&scene, layer, &spec, 15, 30.0);
        assert_eq!(f15, f15_again);
    }

    #[test]
    fn velocity_gravity_size_and_color_lanes_modify_simulated_particles() {
        let project = project_with_particle_keyframes(
            r#"{"property": "particleVelocity", "keyframes": [
                {"frame": 0, "value": 100, "easing": "linear"},
                {"frame": 30, "value": 600, "easing": "linear"}
            ]},
            {"property": "particleGravity", "keyframes": [
                {"frame": 0, "value": 0, "easing": "hold"},
                {"frame": 15, "value": 500, "easing": "hold"}
            ]},
            {"property": "particleSize", "keyframes": [
                {"frame": 0, "value": 10, "easing": "linear"},
                {"frame": 30, "value": 40, "easing": "linear"}
            ]},
            {"property": "particleColor", "keyframes": [
                {"frame": 0, "value": [1, 0, 0, 1], "easing": "linear"},
                {"frame": 30, "value": [0, 0, 1, 1], "easing": "linear"}
            ]}"#,
        );
        let scene = Scene::root(&project);
        let layer = scene.timeline.layer("p1").expect("layer");
        let spec = ParticleSystemSpec::from_layer(layer).expect("spec");

        let early = simulate_animated_particles(&scene, layer, &spec, 5, 30.0);
        let late = simulate_animated_particles(&scene, layer, &spec, 30, 30.0);
        assert!(!early.is_empty() && !late.is_empty());

        // Size at frame 30 reaches 40 (vs ~15 at frame 5).
        assert!((late[0].size - 40.0).abs() < 1e-3, "got {}", late[0].size);
        assert!(early[0].size < 20.0);
        // Color transitions from red-dominant at frame 5 to pure blue at frame 30.
        assert!(early[0].color[0] > 0.7 && early[0].color[2] < 0.3);
        assert!(late[0].color[2] > 0.99 && late[0].color[0] < 0.01);

        // graph::property_value returns the evaluated particle values for the UI inspector.
        assert_eq!(
            crate::graph::property_value(&scene, "p1", &PropertyId::ParticleSize, 30.0, 30.0)
                .unwrap()
                .as_scalar(),
            Some(40.0)
        );
        assert_eq!(
            crate::graph::property_value(&scene, "p1", &PropertyId::ParticleVelocity, 30.0, 30.0)
                .unwrap()
                .as_scalar(),
            Some(600.0)
        );
    }

    #[test]
    fn analytical_pre_window_integration_matches_frame_by_frame_and_scales_to_long_clips() {
        let project = project_with_particle_keyframes(
            r#"{"property": "particleBirthRate", "keyframes": [
                {"frame": 5, "value": 120, "easing": "linear"},
                {"frame": 25, "value": 420, "easing": "hold"},
                {"frame": 40, "value": 60, "easing": "linear"},
                {"frame": 100, "value": 180, "easing": "linear"}
            ]}"#,
        );
        let scene = Scene::root(&project);
        let layer = scene.timeline.layer("p1").expect("layer");
        let spec = ParticleSystemSpec::from_layer(layer).expect("spec");

        for end_k in [0_i64, 5, 12, 25, 39, 40, 77, 150, 500] {
            let analytical = sum_birth_rate_frames(&scene, layer, &spec, 0, end_k);
            let brute: f64 = (0..end_k)
                .map(|k| {
                    eval_scalar_prop(
                        &scene,
                        layer,
                        &PropertyId::ParticleBirthRate,
                        f64::from(spec.birth_rate),
                        (layer.from + k) as f64,
                    )
                    .clamp(0.0, f64::from(MAX_PARTICLES_LIMIT) * 10.0)
                })
                .sum();
            assert!(
                (analytical - brute).abs() < 1e-6,
                "mismatch at end_k={end_k}: analytical={analytical} brute={brute}"
            );
        }

        // Simulating frame 10_000 on a long clip stays fast and deterministic via O(K) prefix sum.
        let t0 = std::time::Instant::now();
        let late = simulate_animated_particles(&scene, layer, &spec, 10_000, 30.0);
        assert!(
            t0.elapsed().as_millis() < 250,
            "frame 10_000 simulation took too long: {:?}",
            t0.elapsed()
        );
        // At 180/s with lifetime 2.0s, ~360 particles are alive (capped below maxParticles=500).
        assert!((350..=370).contains(&late.len()), "got {}", late.len());
    }

    #[test]
    fn low_birth_rate_places_birth_at_crossing_subframe_without_zero_bias() {
        // 12/s at 30fps = 0.4 particle/frame; cumulative crosses 1.0 midway through frame 2 (frac=0.5),
        // so birth_time = 2.5/30s and at frame 3 age is 0.5/30s (~0.0167s), not 1/30s (0.0333s).
        let project = project_with_particle_keyframes(
            r#"{"property": "particleBirthRate", "keyframes": [{"frame": 0, "value": 12, "easing": "hold"}]}"#,
        );
        let scene = Scene::root(&project);
        let layer = scene.timeline.layer("p1").expect("layer");
        let spec = ParticleSystemSpec::from_layer(layer).expect("spec");
        let samples = simulate_animated_particles(&scene, layer, &spec, 3, 30.0);
        assert_eq!(samples.len(), 1);
        let age_sec = samples[0].normalized_age * spec.lifetime_sec;
        assert!(
            (age_sec - (0.5 / 30.0)).abs() < 0.005,
            "expected age ~0.0167s, got {age_sec}"
        );
    }

    #[test]
    fn snow_and_smoke_stay_visible_when_keying_base_particle_color() {
        for (name, p) in [
            ("snow", ParticleSystemSpec::snow()),
            ("smoke", ParticleSystemSpec::smoke()),
        ] {
            let c = base_particle_color(&p);
            assert!((c[3] - 1.0).abs() < 1e-6, "{name}: {c:?}");
            let spec_json = serde_json::to_string(&p).expect("spec json");
            let json = format!(
                r#"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":1280,"height":720,"fps":30}},"timeline":{{"tracks":[{{"id":"t0","name":"V1","kind":"video","order":0,"items":[]}}],"items":[{{"id":"p1","type":"null","trackId":"t0","from":0,"durationInFrames":120,"transform3d":{{"is3d":true}},"metadata":{{"particleSystem":{spec_json}}}}}],"transitions":[],"keyframes":[{{"itemId":"p1","lanes":[{{"property":"particleColor","keyframes":[{{"frame":0,"value":[{},{},{},{}],"easing":"linear"}}]}}]}}]}}}}"#,
                c[0], c[1], c[2], c[3]
            );
            let proj = Project::parse(&json).expect("parse");
            let sc = Scene::root(&proj);
            let samples =
                simulate_animated_particles(&sc, sc.timeline.layer("p1").unwrap(), &p, 30, 30.0);
            let max_a = samples.iter().map(|s| s.color[3]).fold(0.0_f32, f32::max);
            assert!(
                !samples.is_empty() && max_a > 0.1,
                "{name} invisible: max_a={max_a}"
            );
        }
    }
}
