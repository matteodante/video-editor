//! Deterministic 3D GPU particle system model, presets, metadata serialization, and CPU physics
//! oracle.
//!
//! The simulation is strictly stateless and frame-indexed: every particle slot computes its active
//! generation, PCG32 spawn state, and fixed-timestep semi-implicit integration (gravity, drag, and
//! analytical divergence-free 3D curl-noise turbulence) directly from `(seed, frame, fps, spec)`.
//! Evaluating frame `N` after random seeks produces the exact same particle positions, velocities,
//! sizes, and colors as sequential playback `0..=N`, matching `particles_sim.wgsl` within `< 1e-4`.

use crate::project::{Layer, MetadataValue};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f32::consts::TAU;

/// Hard upper bound on simultaneous live particle slots per emitter.
pub const MAX_PARTICLES_LIMIT: u32 = 100_000;

/// Maximum explicit curve stops packed into GPU uniform buffers.
pub const MAX_CURVE_STOPS: usize = 16;

/// Maximum fixed-timestep integration steps per particle evaluation (shared with WGSL).
pub const MAX_SIM_STEPS: u32 = 64;

/// Layer metadata key storing an embedded [`ParticleSystemSpec`].
pub const PARTICLE_SYSTEM_METADATA_KEY: &str = "particleSystem";

/// 3D geometric volume from which particles spawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EmitterShape {
    #[default]
    Point,
    Box {
        size: [f32; 3],
    },
    Sphere {
        radius: f32,
    },
    Layer {
        width: f32,
        height: f32,
    },
}

impl EmitterShape {
    /// Numeric tag matching `particles_sim.wgsl`.
    pub const fn gpu_tag(self) -> u32 {
        match self {
            Self::Point => 0,
            Self::Box { .. } => 1,
            Self::Sphere { .. } => 2,
            Self::Layer { .. } => 3,
        }
    }

    /// Packed 3-component shape dimensions matching `particles_sim.wgsl`.
    pub const fn gpu_extents(self) -> [f32; 3] {
        match self {
            Self::Point => [0.0, 0.0, 0.0],
            Self::Box { size } => size,
            Self::Sphere { radius } => [radius, 0.0, 0.0],
            Self::Layer { width, height } => [width, height, 0.0],
        }
    }
}

/// Deterministic force-field physics parameters evaluated identically on CPU and GPU.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParticlePhysics {
    /// Constant world-space acceleration (composition units / sec^2; +Y is down in AE world).
    pub gravity: [f32; 3],
    /// Linear velocity damping coefficient (`1 / (1 + drag * dt)` per step).
    pub drag: f32,
    /// Curl-noise turbulence acceleration magnitude (composition units / sec^2).
    pub turbulence_strength: f32,
    /// Spatial frequency of the 3D curl-noise field (cycles per world unit).
    pub turbulence_scale: f32,
    /// Temporal evolution speed of the 3D curl-noise field.
    pub turbulence_speed: f32,
}

impl Default for ParticlePhysics {
    fn default() -> Self {
        Self {
            gravity: [0.0, 260.0, 0.0],
            drag: 0.35,
            turbulence_strength: 120.0,
            turbulence_scale: 0.008,
            turbulence_speed: 0.8,
        }
    }
}

/// Procedural or textured billboard sprite shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SpriteKind {
    #[default]
    SoftCircle,
    Spark,
    Smoke,
    Star,
    Texture,
}

impl SpriteKind {
    pub const fn gpu_tag(self) -> u32 {
        match self {
            Self::SoftCircle => 0,
            Self::Spark => 1,
            Self::Smoke => 2,
            Self::Star => 3,
            Self::Texture => 4,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SoftCircle => "softCircle",
            Self::Spark => "spark",
            Self::Smoke => "smoke",
            Self::Star => "star",
            Self::Texture => "texture",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        Some(match s {
            "softCircle" => Self::SoftCircle,
            "spark" => Self::Spark,
            "smoke" => Self::Smoke,
            "star" => Self::Star,
            "texture" => Self::Texture,
            _ => return None,
        })
    }
}

/// Compositing blend mode for rendered particle billboards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ParticleBlendMode {
    #[default]
    Alpha,
    Additive,
}

impl ParticleBlendMode {
    pub const fn gpu_tag(self) -> u32 {
        match self {
            Self::Alpha => 0,
            Self::Additive => 1,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::Additive => "additive",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        Some(match s {
            "alpha" => Self::Alpha,
            "additive" => Self::Additive,
            _ => return None,
        })
    }
}

/// Appearance ramps, sprite kind, vector motion blur, and blend mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParticleVisual {
    /// Piecewise-linear `(normalized_age, diameter_world_units)` stops.
    pub size_over_life: Vec<(f32, f32)>,
    /// Piecewise-linear `(normalized_age, [r, g, b, a])` stops in straight alpha.
    pub color_over_life: Vec<(f32, [f32; 4])>,
    pub sprite_kind: SpriteKind,
    /// Velocity-aligned billboard streak multiplier (`0.0` = no streak, `1.0` = full 1-frame shutter).
    pub motion_blur_stretch: f32,
    pub blend_mode: ParticleBlendMode,
}

impl Default for ParticleVisual {
    fn default() -> Self {
        Self {
            size_over_life: vec![(0.0, 10.0), (0.3, 12.0), (1.0, 0.0)],
            color_over_life: vec![
                (0.0, [1.0, 0.95, 0.75, 1.0]),
                (0.5, [1.0, 0.55, 0.15, 0.9]),
                (1.0, [0.8, 0.15, 0.05, 0.0]),
            ],
            sprite_kind: SpriteKind::Spark,
            motion_blur_stretch: 0.65,
            blend_mode: ParticleBlendMode::Additive,
        }
    }
}

/// Full deterministic specification of one 3D GPU particle emitter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParticleSystemSpec {
    pub emitter_shape: EmitterShape,
    /// World-space emitter origin in AE composition coordinates.
    #[serde(default)]
    pub emitter_origin: [f32; 3],
    /// Primary emission direction vector (normalized internally; default `[0, -1, 0]` = upward).
    #[serde(default = "default_direction")]
    pub emitter_direction: [f32; 3],
    /// Emission cone half-angle in degrees (`0..=180`).
    #[serde(default = "default_spread_deg")]
    pub emitter_spread_deg: f32,
    /// Mean initial emission speed in world units / sec.
    #[serde(default = "default_initial_speed")]
    pub initial_speed: f32,
    /// Fractional speed variation in `[0, 1]`.
    #[serde(default = "default_speed_randomness")]
    pub speed_randomness: f32,
    pub physics: ParticlePhysics,
    pub visual: ParticleVisual,
    pub seed: u32,
    pub birth_rate: f32,
    pub lifetime_sec: f32,
    /// Fractional lifetime variation in `[0, 0.95]`.
    #[serde(default = "default_lifetime_randomness")]
    pub lifetime_randomness: f32,
    pub max_particles: u32,
    /// Fixed integration substeps per frame (`1..=8`).
    #[serde(default = "default_substeps")]
    pub substeps_per_frame: u32,
}

const fn default_direction() -> [f32; 3] {
    [0.0, -1.0, 0.0]
}

const fn default_spread_deg() -> f32 {
    35.0
}

const fn default_initial_speed() -> f32 {
    220.0
}

const fn default_speed_randomness() -> f32 {
    0.35
}

const fn default_lifetime_randomness() -> f32 {
    0.2
}

const fn default_substeps() -> u32 {
    1
}

impl Default for ParticleSystemSpec {
    fn default() -> Self {
        Self::sparks()
    }
}

impl ParticleSystemSpec {
    /// Hot bright sparks bursting upward with gravity, drag, and velocity motion blur.
    pub fn sparks() -> Self {
        Self {
            emitter_shape: EmitterShape::Point,
            emitter_origin: [0.0, 0.0, 0.0],
            emitter_direction: [0.0, -1.0, 0.0],
            emitter_spread_deg: 42.0,
            initial_speed: 320.0,
            speed_randomness: 0.4,
            physics: ParticlePhysics {
                gravity: [0.0, 420.0, 0.0],
                drag: 0.45,
                turbulence_strength: 140.0,
                turbulence_scale: 0.01,
                turbulence_speed: 1.2,
            },
            visual: ParticleVisual {
                size_over_life: vec![(0.0, 8.0), (0.2, 6.5), (1.0, 1.0)],
                color_over_life: vec![
                    (0.0, [1.0, 0.98, 0.82, 1.0]),
                    (0.35, [1.0, 0.62, 0.16, 0.95]),
                    (0.8, [0.95, 0.22, 0.05, 0.6]),
                    (1.0, [0.4, 0.05, 0.02, 0.0]),
                ],
                sprite_kind: SpriteKind::Spark,
                motion_blur_stretch: 1.0,
                blend_mode: ParticleBlendMode::Additive,
            },
            seed: 42,
            birth_rate: 1_500.0,
            lifetime_sec: 1.8,
            lifetime_randomness: 0.25,
            max_particles: 25_000,
            substeps_per_frame: 1,
        }
    }

    /// Gently drifting 3D snow falling through a wide box volume with curl wind.
    pub fn snow() -> Self {
        Self {
            emitter_shape: EmitterShape::Box {
                size: [1400.0, 80.0, 700.0],
            },
            emitter_origin: [0.0, -420.0, 0.0],
            emitter_direction: [0.0, 1.0, 0.0],
            emitter_spread_deg: 25.0,
            initial_speed: 75.0,
            speed_randomness: 0.35,
            physics: ParticlePhysics {
                gravity: [0.0, 38.0, 0.0],
                drag: 0.6,
                turbulence_strength: 65.0,
                turbulence_scale: 0.004,
                turbulence_speed: 0.35,
            },
            visual: ParticleVisual {
                size_over_life: vec![(0.0, 0.0), (0.12, 9.0), (0.88, 9.0), (1.0, 0.0)],
                color_over_life: vec![
                    (0.0, [0.95, 0.98, 1.0, 0.0]),
                    (0.15, [0.95, 0.98, 1.0, 0.9]),
                    (0.85, [0.92, 0.96, 1.0, 0.85]),
                    (1.0, [0.92, 0.96, 1.0, 0.0]),
                ],
                sprite_kind: SpriteKind::SoftCircle,
                motion_blur_stretch: 0.15,
                blend_mode: ParticleBlendMode::Alpha,
            },
            seed: 108,
            birth_rate: 800.0,
            lifetime_sec: 5.0,
            lifetime_randomness: 0.2,
            max_particles: 10_000,
            substeps_per_frame: 1,
        }
    }

    /// Floating atmospheric dust motes inside a 3D sphere volume.
    pub fn dust() -> Self {
        Self {
            emitter_shape: EmitterShape::Sphere { radius: 420.0 },
            emitter_origin: [0.0, 0.0, 0.0],
            emitter_direction: [0.0, -1.0, 0.0],
            emitter_spread_deg: 180.0,
            initial_speed: 18.0,
            speed_randomness: 0.6,
            physics: ParticlePhysics {
                gravity: [0.0, -4.0, 0.0],
                drag: 0.85,
                turbulence_strength: 32.0,
                turbulence_scale: 0.005,
                turbulence_speed: 0.25,
            },
            visual: ParticleVisual {
                size_over_life: vec![(0.0, 0.0), (0.2, 5.0), (0.8, 5.0), (1.0, 0.0)],
                color_over_life: vec![
                    (0.0, [1.0, 0.96, 0.88, 0.0]),
                    (0.25, [1.0, 0.96, 0.88, 0.55]),
                    (0.75, [0.95, 0.92, 0.85, 0.45]),
                    (1.0, [0.95, 0.92, 0.85, 0.0]),
                ],
                sprite_kind: SpriteKind::SoftCircle,
                motion_blur_stretch: 0.0,
                blend_mode: ParticleBlendMode::Alpha,
            },
            seed: 314,
            birth_rate: 450.0,
            lifetime_sec: 4.5,
            lifetime_randomness: 0.3,
            max_particles: 6_000,
            substeps_per_frame: 1,
        }
    }

    /// Rising turbulent smoke plume with expanding soft smoke puffs.
    pub fn smoke() -> Self {
        Self {
            emitter_shape: EmitterShape::Layer {
                width: 90.0,
                height: 90.0,
            },
            emitter_origin: [0.0, 120.0, 0.0],
            emitter_direction: [0.0, -1.0, 0.0],
            emitter_spread_deg: 24.0,
            initial_speed: 110.0,
            speed_randomness: 0.3,
            physics: ParticlePhysics {
                gravity: [0.0, -35.0, 0.0],
                drag: 0.55,
                turbulence_strength: 95.0,
                turbulence_scale: 0.006,
                turbulence_speed: 0.5,
            },
            visual: ParticleVisual {
                size_over_life: vec![(0.0, 22.0), (0.4, 58.0), (1.0, 110.0)],
                color_over_life: vec![
                    (0.0, [0.75, 0.77, 0.8, 0.0]),
                    (0.18, [0.7, 0.72, 0.76, 0.42]),
                    (0.75, [0.55, 0.58, 0.62, 0.25]),
                    (1.0, [0.45, 0.48, 0.52, 0.0]),
                ],
                sprite_kind: SpriteKind::Smoke,
                motion_blur_stretch: 0.0,
                blend_mode: ParticleBlendMode::Alpha,
            },
            seed: 777,
            birth_rate: 180.0,
            lifetime_sec: 3.5,
            lifetime_randomness: 0.2,
            max_particles: 2_000,
            substeps_per_frame: 1,
        }
    }

    /// Returns a sanitized copy with finite numbers, clamped `max_particles`, and sorted stops.
    pub fn sanitized(&self) -> Self {
        let mut out = self.clone();
        out.emitter_shape = match out.emitter_shape {
            EmitterShape::Point => EmitterShape::Point,
            EmitterShape::Box { size } => EmitterShape::Box {
                size: [
                    sanitize_nonneg(size[0]),
                    sanitize_nonneg(size[1]),
                    sanitize_nonneg(size[2]),
                ],
            },
            EmitterShape::Sphere { radius } => EmitterShape::Sphere {
                radius: sanitize_nonneg(radius),
            },
            EmitterShape::Layer { width, height } => EmitterShape::Layer {
                width: sanitize_nonneg(width),
                height: sanitize_nonneg(height),
            },
        };
        out.emitter_origin = sanitize_vec3(out.emitter_origin);
        out.emitter_direction = sanitize_vec3(out.emitter_direction);
        out.emitter_spread_deg = sanitize_f32(out.emitter_spread_deg, 35.0).clamp(0.0, 180.0);
        out.initial_speed = sanitize_nonneg(out.initial_speed);
        out.speed_randomness = sanitize_f32(out.speed_randomness, 0.0).clamp(0.0, 1.0);
        out.physics = ParticlePhysics {
            gravity: sanitize_vec3(out.physics.gravity),
            drag: sanitize_nonneg(out.physics.drag),
            turbulence_strength: sanitize_f32(out.physics.turbulence_strength, 0.0),
            turbulence_scale: sanitize_nonneg(out.physics.turbulence_scale),
            turbulence_speed: sanitize_f32(out.physics.turbulence_speed, 0.0),
        };
        out.birth_rate = sanitize_nonneg(out.birth_rate);
        out.lifetime_sec = sanitize_f32(out.lifetime_sec, 1.0).max(0.05);
        out.lifetime_randomness = sanitize_f32(out.lifetime_randomness, 0.0).clamp(0.0, 0.95);
        out.max_particles = out.max_particles.min(MAX_PARTICLES_LIMIT);
        out.substeps_per_frame = out.substeps_per_frame.clamp(1, 8);
        out.visual.motion_blur_stretch = sanitize_nonneg(out.visual.motion_blur_stretch).min(10.0);
        out.visual.size_over_life = normalize_size_stops(&out.visual.size_over_life);
        out.visual.color_over_life = normalize_color_stops(&out.visual.color_over_life);
        out
    }

    /// Computes the fixed integration timestep `sim_dt` shared identically by CPU and WGSL.
    pub fn sim_step_dt(&self, fps: f32) -> f32 {
        let fps = sanitize_f32(fps, 30.0).max(1.0);
        let substeps = self.substeps_per_frame.clamp(1, 8) as f32;
        let base_dt = 1.0 / (fps * substeps);
        let life = sanitize_f32(self.lifetime_sec, 1.0).max(0.05);
        let life_rand = sanitize_f32(self.lifetime_randomness, 0.0).clamp(0.0, 0.95);
        let max_life = life * (1.0 + life_rand);
        base_dt.max(max_life / (MAX_SIM_STEPS as f32))
    }

    /// Reads an embedded [`ParticleSystemSpec`] from a [`Layer`]'s metadata object.
    pub fn from_layer(layer: &Layer) -> Option<Self> {
        let meta = layer.metadata.as_ref()?;
        let node = meta.get(PARTICLE_SYSTEM_METADATA_KEY)?;
        Self::from_metadata(node)
    }

    /// Decodes a [`ParticleSystemSpec`] from a typed [`MetadataValue::Object`].
    pub fn from_metadata(value: &MetadataValue) -> Option<Self> {
        let MetadataValue::Object(map) = value else {
            return None;
        };
        let mut spec = Self::sparks();
        if let Some(shape_obj) = map.get("emitterShape") {
            let kind = shape_obj
                .get("kind")
                .and_then(MetadataValue::as_str)
                .unwrap_or("point");
            spec.emitter_shape = match kind {
                "box" => EmitterShape::Box {
                    size: meta_vec3(shape_obj.get("size")).unwrap_or([200.0, 200.0, 200.0]),
                },
                "sphere" => EmitterShape::Sphere {
                    radius: shape_obj
                        .get("radius")
                        .and_then(MetadataValue::as_f64)
                        .unwrap_or(100.0) as f32,
                },
                "layer" => EmitterShape::Layer {
                    width: shape_obj
                        .get("width")
                        .and_then(MetadataValue::as_f64)
                        .unwrap_or(120.0) as f32,
                    height: shape_obj
                        .get("height")
                        .and_then(MetadataValue::as_f64)
                        .unwrap_or(120.0) as f32,
                },
                _ => EmitterShape::Point,
            };
        }
        if let Some(origin) = meta_vec3(map.get("emitterOrigin")) {
            spec.emitter_origin = origin;
        }
        if let Some(dir) = meta_vec3(map.get("emitterDirection")) {
            spec.emitter_direction = dir;
        }
        if let Some(v) = map.get("emitterSpreadDeg").and_then(MetadataValue::as_f64) {
            spec.emitter_spread_deg = v as f32;
        }
        if let Some(v) = map.get("initialSpeed").and_then(MetadataValue::as_f64) {
            spec.initial_speed = v as f32;
        }
        if let Some(v) = map.get("speedRandomness").and_then(MetadataValue::as_f64) {
            spec.speed_randomness = v as f32;
        }
        if let Some(phys) = map.get("physics") {
            if let Some(g) = meta_vec3(phys.get("gravity")) {
                spec.physics.gravity = g;
            }
            if let Some(v) = phys.get("drag").and_then(MetadataValue::as_f64) {
                spec.physics.drag = v as f32;
            }
            if let Some(v) = phys
                .get("turbulenceStrength")
                .and_then(MetadataValue::as_f64)
            {
                spec.physics.turbulence_strength = v as f32;
            }
            if let Some(v) = phys.get("turbulenceScale").and_then(MetadataValue::as_f64) {
                spec.physics.turbulence_scale = v as f32;
            }
            if let Some(v) = phys.get("turbulenceSpeed").and_then(MetadataValue::as_f64) {
                spec.physics.turbulence_speed = v as f32;
            }
        }
        if let Some(vis) = map.get("visual") {
            if let Some(MetadataValue::Array(arr)) = vis.get("sizeOverLife") {
                let stops: Vec<(f32, f32)> = arr
                    .iter()
                    .filter_map(|item| {
                        let MetadataValue::Array(pair) = item else {
                            return None;
                        };
                        Some((
                            pair.first()?.as_f64()? as f32,
                            pair.get(1)?.as_f64()? as f32,
                        ))
                    })
                    .collect();
                if !stops.is_empty() {
                    spec.visual.size_over_life = stops;
                }
            }
            if let Some(MetadataValue::Array(arr)) = vis.get("colorOverLife") {
                let stops: Vec<(f32, [f32; 4])> = arr
                    .iter()
                    .filter_map(|item| {
                        let MetadataValue::Array(pair) = item else {
                            return None;
                        };
                        let t = pair.first()?.as_f64()? as f32;
                        let rgba = meta_vec4(pair.get(1))?;
                        Some((t, rgba))
                    })
                    .collect();
                if !stops.is_empty() {
                    spec.visual.color_over_life = stops;
                }
            }
            if let Some(k) = vis
                .get("spriteKind")
                .and_then(MetadataValue::as_str)
                .and_then(SpriteKind::from_str_id)
            {
                spec.visual.sprite_kind = k;
            }
            if let Some(v) = vis.get("motionBlurStretch").and_then(MetadataValue::as_f64) {
                spec.visual.motion_blur_stretch = v as f32;
            }
            if let Some(b) = vis
                .get("blendMode")
                .and_then(MetadataValue::as_str)
                .and_then(ParticleBlendMode::from_str_id)
            {
                spec.visual.blend_mode = b;
            }
        }
        if let Some(v) = map.get("seed").and_then(MetadataValue::as_f64) {
            spec.seed = v.clamp(0.0, f64::from(u32::MAX)) as u32;
        }
        if let Some(v) = map.get("birthRate").and_then(MetadataValue::as_f64) {
            spec.birth_rate = v as f32;
        }
        if let Some(v) = map.get("lifetimeSec").and_then(MetadataValue::as_f64) {
            spec.lifetime_sec = v as f32;
        }
        if let Some(v) = map
            .get("lifetimeRandomness")
            .and_then(MetadataValue::as_f64)
        {
            spec.lifetime_randomness = v as f32;
        }
        if let Some(v) = map.get("maxParticles").and_then(MetadataValue::as_f64) {
            spec.max_particles = v.clamp(0.0, f64::from(MAX_PARTICLES_LIMIT)) as u32;
        }
        if let Some(v) = map.get("substepsPerFrame").and_then(MetadataValue::as_f64) {
            spec.substeps_per_frame = v.clamp(1.0, 8.0) as u32;
        }
        Some(spec.sanitized())
    }

    /// Encodes this [`ParticleSystemSpec`] into a typed [`MetadataValue::Object`] for layer metadata.
    pub fn to_metadata(&self) -> MetadataValue {
        let s = self.sanitized();
        let mut shape_map = BTreeMap::new();
        match s.emitter_shape {
            EmitterShape::Point => {
                shape_map.insert("kind".into(), MetadataValue::String("point".into()));
            }
            EmitterShape::Box { size } => {
                shape_map.insert("kind".into(), MetadataValue::String("box".into()));
                shape_map.insert("size".into(), vec3_meta(size));
            }
            EmitterShape::Sphere { radius } => {
                shape_map.insert("kind".into(), MetadataValue::String("sphere".into()));
                shape_map.insert("radius".into(), MetadataValue::Number(f64::from(radius)));
            }
            EmitterShape::Layer { width, height } => {
                shape_map.insert("kind".into(), MetadataValue::String("layer".into()));
                shape_map.insert("width".into(), MetadataValue::Number(f64::from(width)));
                shape_map.insert("height".into(), MetadataValue::Number(f64::from(height)));
            }
        }

        let mut phys_map = BTreeMap::new();
        phys_map.insert("gravity".into(), vec3_meta(s.physics.gravity));
        phys_map.insert(
            "drag".into(),
            MetadataValue::Number(f64::from(s.physics.drag)),
        );
        phys_map.insert(
            "turbulenceStrength".into(),
            MetadataValue::Number(f64::from(s.physics.turbulence_strength)),
        );
        phys_map.insert(
            "turbulenceScale".into(),
            MetadataValue::Number(f64::from(s.physics.turbulence_scale)),
        );
        phys_map.insert(
            "turbulenceSpeed".into(),
            MetadataValue::Number(f64::from(s.physics.turbulence_speed)),
        );

        let mut vis_map = BTreeMap::new();
        vis_map.insert(
            "sizeOverLife".into(),
            MetadataValue::Array(
                s.visual
                    .size_over_life
                    .iter()
                    .map(|&(t, sz)| {
                        MetadataValue::Array(vec![
                            MetadataValue::Number(f64::from(t)),
                            MetadataValue::Number(f64::from(sz)),
                        ])
                    })
                    .collect(),
            ),
        );
        vis_map.insert(
            "colorOverLife".into(),
            MetadataValue::Array(
                s.visual
                    .color_over_life
                    .iter()
                    .map(|&(t, c)| {
                        MetadataValue::Array(vec![
                            MetadataValue::Number(f64::from(t)),
                            vec4_meta(c),
                        ])
                    })
                    .collect(),
            ),
        );
        vis_map.insert(
            "spriteKind".into(),
            MetadataValue::String(s.visual.sprite_kind.as_str().into()),
        );
        vis_map.insert(
            "motionBlurStretch".into(),
            MetadataValue::Number(f64::from(s.visual.motion_blur_stretch)),
        );
        vis_map.insert(
            "blendMode".into(),
            MetadataValue::String(s.visual.blend_mode.as_str().into()),
        );

        let mut root = BTreeMap::new();
        root.insert("emitterShape".into(), MetadataValue::Object(shape_map));
        root.insert("emitterOrigin".into(), vec3_meta(s.emitter_origin));
        root.insert("emitterDirection".into(), vec3_meta(s.emitter_direction));
        root.insert(
            "emitterSpreadDeg".into(),
            MetadataValue::Number(f64::from(s.emitter_spread_deg)),
        );
        root.insert(
            "initialSpeed".into(),
            MetadataValue::Number(f64::from(s.initial_speed)),
        );
        root.insert(
            "speedRandomness".into(),
            MetadataValue::Number(f64::from(s.speed_randomness)),
        );
        root.insert("physics".into(), MetadataValue::Object(phys_map));
        root.insert("visual".into(), MetadataValue::Object(vis_map));
        root.insert("seed".into(), MetadataValue::Number(f64::from(s.seed)));
        root.insert(
            "birthRate".into(),
            MetadataValue::Number(f64::from(s.birth_rate)),
        );
        root.insert(
            "lifetimeSec".into(),
            MetadataValue::Number(f64::from(s.lifetime_sec)),
        );
        root.insert(
            "lifetimeRandomness".into(),
            MetadataValue::Number(f64::from(s.lifetime_randomness)),
        );
        root.insert(
            "maxParticles".into(),
            MetadataValue::Number(f64::from(s.max_particles)),
        );
        root.insert(
            "substepsPerFrame".into(),
            MetadataValue::Number(f64::from(s.substeps_per_frame)),
        );
        MetadataValue::Object(root)
    }
}

/// CPU-evaluated particle state matching `ParticleState` in `particles_sim.wgsl`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleSample {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub size: f32,
    pub normalized_age: f32,
    pub color: [f32; 4],
    pub rotation_rad: f32,
    pub alive: bool,
    pub seed_phase: f32,
}

impl ParticleSample {
    pub const DEAD: Self = Self {
        position: [0.0; 3],
        velocity: [0.0; 3],
        size: 0.0,
        normalized_age: -1.0,
        color: [0.0; 4],
        rotation_rad: 0.0,
        alive: false,
        seed_phase: 0.0,
    };
}

/// Exact PCG32 hash matching `particles_sim.wgsl`.
#[inline]
pub fn pcg_hash(input: u32) -> u32 {
    let state = input
        .wrapping_mul(747_796_405u32)
        .wrapping_add(2_891_336_453u32);
    let word = ((state >> ((state >> 28).wrapping_add(4))) ^ state).wrapping_mul(277_803_737u32);
    (word >> 22) ^ word
}

/// Advances a 32-bit PCG state and returns the next hashed word (identical to WGSL).
#[inline]
pub fn pcg_next_u32(state: &mut u32) -> u32 {
    *state = state
        .wrapping_mul(747_796_405u32)
        .wrapping_add(2_891_336_453u32);
    let s = *state;
    let word = ((s >> ((s >> 28).wrapping_add(4))) ^ s).wrapping_mul(277_803_737u32);
    (word >> 22) ^ word
}

/// Uniform float in `[0, 1)` with exact 24-bit mantissa precision (identical to WGSL).
#[inline]
pub fn pcg_next_f32(state: &mut u32) -> f32 {
    ((pcg_next_u32(state) >> 8) as f32) * (1.0 / 16_777_216.0)
}

#[inline]
fn lattice_potential(ix: i32, iy: i32, iz: i32, seed: u32) -> Vec3 {
    let h1 = pcg_hash(
        (ix as u32).wrapping_mul(374_761_393u32)
            ^ (iy as u32).wrapping_mul(668_265_263u32)
            ^ (iz as u32).wrapping_mul(2_147_483_647u32)
            ^ seed.wrapping_mul(0x27D4_EB2Du32),
    );
    let h2 = pcg_hash(h1 ^ 0x9E37_79B9u32);
    let h3 = pcg_hash(h2 ^ 0x85EB_CA6Bu32);
    let snorm = |v: u32| ((v >> 8) as f32) * (2.0 / 16_777_216.0) - 1.0;
    Vec3::new(snorm(h1), snorm(h2), snorm(h3))
}

/// Analytical divergence-free 3D curl noise evaluated from an 8-corner smoothstep vector potential.
///
/// Mirrors `curl_noise_3d` in `particles_sim.wgsl` line for line.
pub fn curl_noise_3d(p: Vec3, seed: u32) -> Vec3 {
    let i = p.floor();
    let f = p - i;
    let ix = i.x as i32;
    let iy = i.y as i32;
    let iz = i.z as i32;

    let u = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let du = 6.0 * f * (Vec3::ONE - f);

    let c000 = lattice_potential(ix, iy, iz, seed);
    let c100 = lattice_potential(ix + 1, iy, iz, seed);
    let c010 = lattice_potential(ix, iy + 1, iz, seed);
    let c110 = lattice_potential(ix + 1, iy + 1, iz, seed);
    let c001 = lattice_potential(ix, iy, iz + 1, seed);
    let c101 = lattice_potential(ix + 1, iy, iz + 1, seed);
    let c011 = lattice_potential(ix, iy + 1, iz + 1, seed);
    let c111 = lattice_potential(ix + 1, iy + 1, iz + 1, seed);

    let x00 = c000.lerp(c100, u.x);
    let x10 = c010.lerp(c110, u.x);
    let x01 = c001.lerp(c101, u.x);
    let x11 = c011.lerp(c111, u.x);

    let y0 = x00.lerp(x10, u.y);
    let y1 = x01.lerp(x11, u.y);

    let dpsi_dz = (y1 - y0) * du.z;
    let dpsi_dy = (x10 - x00).lerp(x11 - x01, u.z) * du.y;
    let dx0 = (c100 - c000).lerp(c110 - c010, u.y);
    let dx1 = (c101 - c001).lerp(c111 - c011, u.y);
    let dpsi_dx = dx0.lerp(dx1, u.z) * du.x;

    Vec3::new(
        dpsi_dy.z - dpsi_dz.y,
        dpsi_dz.x - dpsi_dx.z,
        dpsi_dx.y - dpsi_dy.x,
    )
}

/// Evaluates a normalized piecewise-linear scalar curve (`size_over_life`).
pub fn sample_size_curve(stops: &[(f32, f32)], t: f32) -> f32 {
    if stops.is_empty() {
        return 8.0;
    }
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (t0, v0) = pair[0];
        let (t1, v1) = pair[1];
        if t <= t1 {
            let span = (t1 - t0).max(1.0e-6);
            let frac = ((t - t0) / span).clamp(0.0, 1.0);
            return v0 + (v1 - v0) * frac;
        }
    }
    stops[stops.len() - 1].1
}

/// Evaluates a normalized piecewise-linear RGBA color curve (`color_over_life`).
pub fn sample_color_curve(stops: &[(f32, [f32; 4])], t: f32) -> [f32; 4] {
    if stops.is_empty() {
        return [1.0, 1.0, 1.0, 1.0];
    }
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let span = (t1 - t0).max(1.0e-6);
            let frac = ((t - t0) / span).clamp(0.0, 1.0);
            return [
                c0[0] + (c1[0] - c0[0]) * frac,
                c0[1] + (c1[1] - c0[1]) * frac,
                c0[2] + (c1[2] - c0[2]) * frac,
                c0[3] + (c1[3] - c0[3]) * frac,
            ];
        }
    }
    stops[stops.len() - 1].1
}

/// Evaluates one deterministic particle slot `slot_idx` at `(frame, fps)`.
///
/// Mirrors `particles_sim.wgsl` step by step so CPU oracle tests and GPU compute stay aligned.
pub fn evaluate_particle_slot(
    spec: &ParticleSystemSpec,
    slot_idx: u32,
    frame: i64,
    fps: f32,
) -> ParticleSample {
    let spec = spec.sanitized();
    evaluate_sanitized_slot(&spec, slot_idx, frame, fps)
}

/// Evaluates all `0..spec.max_particles` slots at `(frame, fps)` on CPU.
pub fn simulate_particles_cpu(
    spec: &ParticleSystemSpec,
    frame: i64,
    fps: f32,
) -> Vec<ParticleSample> {
    let sanitized = spec.sanitized();
    (0..sanitized.max_particles)
        .map(|slot| evaluate_sanitized_slot(&sanitized, slot, frame, fps))
        .collect()
}

fn evaluate_sanitized_slot(
    spec: &ParticleSystemSpec,
    slot_idx: u32,
    frame: i64,
    fps: f32,
) -> ParticleSample {
    if frame < 0 || spec.max_particles == 0 || slot_idx >= spec.max_particles {
        return ParticleSample::DEAD;
    }
    if spec.birth_rate <= 0.0 {
        return ParticleSample::DEAD;
    }
    let fps = sanitize_f32(fps, 30.0).max(1.0);
    let time_sec = (frame as f32) / fps;
    let slot_f = slot_idx as f32;
    let emitted_f = time_sec * spec.birth_rate;
    if emitted_f < slot_f {
        return ParticleSample::DEAD;
    }

    let max_f = spec.max_particles as f32;
    let mut generation = ((emitted_f - slot_f) / max_f).floor().max(0.0) as u32;
    let mut particle_id = generation
        .wrapping_mul(spec.max_particles)
        .wrapping_add(slot_idx);
    let mut birth_time = (particle_id as f32) / spec.birth_rate;
    if birth_time > time_sec && generation > 0 {
        generation -= 1;
        particle_id = generation
            .wrapping_mul(spec.max_particles)
            .wrapping_add(slot_idx);
        birth_time = (particle_id as f32) / spec.birth_rate;
    }
    let age = time_sec - birth_time;
    if age < 0.0 {
        return ParticleSample::DEAD;
    }

    let mut rng = pcg_hash(spec.seed ^ particle_id.wrapping_mul(0x9E37_79B9u32) ^ 0x85EB_CA6Bu32);
    let u0 = pcg_next_f32(&mut rng);
    let u1 = pcg_next_f32(&mut rng);
    let u2 = pcg_next_f32(&mut rng);
    let u3 = pcg_next_f32(&mut rng);
    let u4 = pcg_next_f32(&mut rng);
    let u5 = pcg_next_f32(&mut rng);
    let u6 = pcg_next_f32(&mut rng);
    let u7 = pcg_next_f32(&mut rng);

    let life = (spec.lifetime_sec * (1.0 + (u6 * 2.0 - 1.0) * spec.lifetime_randomness)).max(0.05);
    if age >= life {
        return ParticleSample::DEAD;
    }

    let origin = Vec3::from_array(spec.emitter_origin);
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
    let mut pos = origin + spawn_offset;

    let raw_dir = Vec3::from_array(spec.emitter_direction);
    let dir = if raw_dir.length_squared() > 1.0e-8 {
        raw_dir.normalize()
    } else {
        Vec3::NEG_Y
    };
    let ref_up = if dir.y.abs() < 0.99 { Vec3::Y } else { Vec3::X };
    let tangent = ref_up.cross(dir).normalize();
    let bitangent = dir.cross(tangent);

    let spread_rad = spec.emitter_spread_deg.to_radians();
    let cos_max = spread_rad.cos();
    let cos_theta = 1.0 - u3 * (1.0 - cos_max);
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    let phi = u4 * TAU;
    let vel_dir =
        tangent * (sin_theta * phi.cos()) + bitangent * (sin_theta * phi.sin()) + dir * cos_theta;
    let speed = (spec.initial_speed * (1.0 + (u5 * 2.0 - 1.0) * spec.speed_randomness)).max(0.0);
    let mut vel = vel_dir * speed;

    let gravity = Vec3::from_array(spec.physics.gravity);
    let drag = spec.physics.drag;
    let turb_str = spec.physics.turbulence_strength;
    let turb_scale = spec.physics.turbulence_scale;
    let turb_speed = spec.physics.turbulence_speed;
    let has_turb = turb_str.abs() > 1.0e-6 && turb_scale > 1.0e-7;

    let sim_dt = spec.sim_step_dt(fps);
    let whole_steps = ((age / sim_dt).floor() as u32).min(MAX_SIM_STEPS);
    let mut t_sim = birth_time;

    for _ in 0..whole_steps {
        let curl = if has_turb {
            curl_noise_3d(
                pos * turb_scale + Vec3::new(0.0, 0.0, t_sim * turb_speed),
                spec.seed,
            ) * turb_str
        } else {
            Vec3::ZERO
        };
        let acc = gravity + curl;
        let damp = 1.0 / (1.0 + drag * sim_dt);
        vel = (vel + acc * sim_dt) * damp;
        pos += vel * sim_dt;
        t_sim += sim_dt;
    }

    let rem = age - (whole_steps as f32) * sim_dt;
    if rem > 1.0e-6 {
        let curl = if has_turb {
            curl_noise_3d(
                pos * turb_scale + Vec3::new(0.0, 0.0, t_sim * turb_speed),
                spec.seed,
            ) * turb_str
        } else {
            Vec3::ZERO
        };
        let acc = gravity + curl;
        let damp = 1.0 / (1.0 + drag * rem);
        vel = (vel + acc * rem) * damp;
        pos += vel * rem;
    }

    let norm_age = (age / life).clamp(0.0, 1.0);
    let size = sample_size_curve(&spec.visual.size_over_life, norm_age).max(0.0);
    let color = sample_color_curve(&spec.visual.color_over_life, norm_age);
    let seed_phase = u7 * TAU;
    let rotation_rad = seed_phase + age * ((u5 - 0.5) * 4.0);

    ParticleSample {
        position: pos.to_array(),
        velocity: vel.to_array(),
        size,
        normalized_age: norm_age,
        color,
        rotation_rad,
        alive: true,
        seed_phase,
    }
}

/// Normalizes and clamps `size_over_life` into `1..=MAX_CURVE_STOPS` sorted stops.
pub fn normalize_size_stops(stops: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut clean: Vec<(f32, f32)> = stops
        .iter()
        .filter(|(t, v)| t.is_finite() && v.is_finite())
        .map(|&(t, v)| (t.clamp(0.0, 1.0), v.max(0.0)))
        .collect();
    if clean.is_empty() {
        return vec![(0.0, 8.0), (1.0, 0.0)];
    }
    clean.sort_by(|a, b| a.0.total_cmp(&b.0));
    if clean.len() <= MAX_CURVE_STOPS {
        return clean;
    }
    (0..MAX_CURVE_STOPS)
        .map(|i| {
            let t = i as f32 / (MAX_CURVE_STOPS - 1) as f32;
            (t, sample_size_curve(&clean, t))
        })
        .collect()
}

/// Normalizes and clamps `color_over_life` into `1..=MAX_CURVE_STOPS` sorted stops.
pub fn normalize_color_stops(stops: &[(f32, [f32; 4])]) -> Vec<(f32, [f32; 4])> {
    let mut clean: Vec<(f32, [f32; 4])> = stops
        .iter()
        .filter(|(t, c)| t.is_finite() && c.iter().all(|v| v.is_finite()))
        .map(|&(t, c)| {
            (
                t.clamp(0.0, 1.0),
                [
                    c[0].max(0.0),
                    c[1].max(0.0),
                    c[2].max(0.0),
                    c[3].clamp(0.0, 1.0),
                ],
            )
        })
        .collect();
    if clean.is_empty() {
        return vec![(0.0, [1.0, 1.0, 1.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 0.0])];
    }
    clean.sort_by(|a, b| a.0.total_cmp(&b.0));
    if clean.len() <= MAX_CURVE_STOPS {
        return clean;
    }
    (0..MAX_CURVE_STOPS)
        .map(|i| {
            let t = i as f32 / (MAX_CURVE_STOPS - 1) as f32;
            (t, sample_color_curve(&clean, t))
        })
        .collect()
}

#[inline]
fn sanitize_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[inline]
fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

#[inline]
fn sanitize_vec3(v: [f32; 3]) -> [f32; 3] {
    [
        sanitize_f32(v[0], 0.0),
        sanitize_f32(v[1], 0.0),
        sanitize_f32(v[2], 0.0),
    ]
}

fn meta_vec3(val: Option<&MetadataValue>) -> Option<[f32; 3]> {
    let MetadataValue::Array(arr) = val? else {
        return None;
    };
    Some([
        arr.first()?.as_f64()? as f32,
        arr.get(1)?.as_f64()? as f32,
        arr.get(2)?.as_f64()? as f32,
    ])
}

fn meta_vec4(val: Option<&MetadataValue>) -> Option<[f32; 4]> {
    let MetadataValue::Array(arr) = val? else {
        return None;
    };
    Some([
        arr.first()?.as_f64()? as f32,
        arr.get(1)?.as_f64()? as f32,
        arr.get(2)?.as_f64()? as f32,
        arr.get(3)?.as_f64()? as f32,
    ])
}

fn vec3_meta(v: [f32; 3]) -> MetadataValue {
    MetadataValue::Array(vec![
        MetadataValue::Number(f64::from(v[0])),
        MetadataValue::Number(f64::from(v[1])),
        MetadataValue::Number(f64::from(v[2])),
    ])
}

fn vec4_meta(v: [f32; 4]) -> MetadataValue {
    MetadataValue::Array(vec![
        MetadataValue::Number(f64::from(v[0])),
        MetadataValue::Number(f64::from(v[1])),
        MetadataValue::Number(f64::from(v[2])),
        MetadataValue::Number(f64::from(v[3])),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn presets_produce_live_finite_particles_and_roundtrip_metadata() {
        for preset in [
            ParticleSystemSpec::sparks(),
            ParticleSystemSpec::snow(),
            ParticleSystemSpec::dust(),
            ParticleSystemSpec::smoke(),
        ] {
            let mut small = preset.clone();
            small.max_particles = 256;
            let samples = simulate_particles_cpu(&small, 45, 30.0);
            let alive = samples.iter().filter(|p| p.alive).count();
            assert!(alive > 0, "preset must spawn live particles by frame 45");
            for p in samples.iter().filter(|p| p.alive) {
                assert!(p.position.iter().all(|v| v.is_finite()));
                assert!(p.velocity.iter().all(|v| v.is_finite()));
                assert!(p.color.iter().all(|v| v.is_finite()));
                assert!(p.size.is_finite() && p.size >= 0.0);
            }

            let meta = preset.to_metadata();
            let decoded = ParticleSystemSpec::from_metadata(&meta).expect("decode metadata");
            assert_eq!(decoded, preset.sanitized());
        }
    }

    #[test]
    fn curl_noise_is_numerically_divergence_free() {
        let eps = 1.0e-3_f32;
        let p = Vec3::new(1.37, -2.41, 0.83);
        let dx = (curl_noise_3d(p + Vec3::X * eps, 42).x - curl_noise_3d(p - Vec3::X * eps, 42).x)
            / (2.0 * eps);
        let dy = (curl_noise_3d(p + Vec3::Y * eps, 42).y - curl_noise_3d(p - Vec3::Y * eps, 42).y)
            / (2.0 * eps);
        let dz = (curl_noise_3d(p + Vec3::Z * eps, 42).z - curl_noise_3d(p - Vec3::Z * eps, 42).z)
            / (2.0 * eps);
        let divergence = (dx + dy + dz).abs();
        assert!(
            divergence < 1.0e-3,
            "curl noise must be divergence-free, got |div| = {divergence}"
        );
    }

    #[test]
    fn emitter_shapes_respect_geometric_bounds_at_birth() {
        let mut box_spec = ParticleSystemSpec::sparks();
        box_spec.emitter_shape = EmitterShape::Box {
            size: [100.0, 40.0, 60.0],
        };
        box_spec.initial_speed = 0.0;
        box_spec.physics.gravity = [0.0; 3];
        box_spec.physics.turbulence_strength = 0.0;
        box_spec.max_particles = 512;
        box_spec.birth_rate = 5_000.0;

        for p in simulate_particles_cpu(&box_spec, 10, 30.0)
            .into_iter()
            .filter(|p| p.alive)
        {
            assert!(p.position[0].abs() <= 50.001);
            assert!(p.position[1].abs() <= 20.001);
            assert!(p.position[2].abs() <= 30.001);
        }

        let mut sphere_spec = box_spec.clone();
        sphere_spec.emitter_shape = EmitterShape::Sphere { radius: 80.0 };
        for p in simulate_particles_cpu(&sphere_spec, 10, 30.0)
            .into_iter()
            .filter(|p| p.alive)
        {
            let r = Vec3::from_array(p.position).length();
            assert!(r <= 80.001, "sphere particle outside radius: {r}");
        }

        let mut layer_spec = box_spec;
        layer_spec.emitter_shape = EmitterShape::Layer {
            width: 120.0,
            height: 70.0,
        };
        for p in simulate_particles_cpu(&layer_spec, 10, 30.0)
            .into_iter()
            .filter(|p| p.alive)
        {
            assert!(p.position[0].abs() <= 60.001);
            assert!(p.position[1].abs() <= 35.001);
            assert!(p.position[2].abs() <= 1.0e-5);
        }
    }

    proptest! {
        #[test]
        fn random_seek_to_frame_120_is_bit_identical_to_sequential_playback(
            seed in any::<u32>(),
            shape_idx in 0u8..4,
            birth_rate in 100.0f32..2000.0,
            lifetime in 0.5f32..4.0,
            grav_y in -200.0f32..500.0,
            drag in 0.0f32..2.0,
            turb in 0.0f32..200.0,
            seek_frames in proptest::collection::vec(0i64..240, 1..8),
        ) {
            let emitter_shape = match shape_idx {
                0 => EmitterShape::Point,
                1 => EmitterShape::Box { size: [120.0, 80.0, 90.0] },
                2 => EmitterShape::Sphere { radius: 75.0 },
                _ => EmitterShape::Layer { width: 160.0, height: 90.0 },
            };
            let spec = ParticleSystemSpec {
                emitter_shape,
                emitter_origin: [10.0, -5.0, 20.0],
                emitter_direction: [0.1, -1.0, 0.2],
                emitter_spread_deg: 45.0,
                initial_speed: 200.0,
                speed_randomness: 0.4,
                physics: ParticlePhysics {
                    gravity: [0.0, grav_y, 0.0],
                    drag,
                    turbulence_strength: turb,
                    turbulence_scale: 0.01,
                    turbulence_speed: 0.7,
                },
                visual: ParticleVisual::default(),
                seed,
                birth_rate,
                lifetime_sec: lifetime,
                lifetime_randomness: 0.2,
                max_particles: 64,
                substeps_per_frame: 1,
            };

            // Sequential playback 0..=120.
            let mut sequential_120 = Vec::new();
            for f in 0..=120 {
                let state = simulate_particles_cpu(&spec, f, 30.0);
                if f == 120 {
                    sequential_120 = state;
                }
            }

            // Random seeks followed by landing on frame 120.
            for f in seek_frames {
                let _ = simulate_particles_cpu(&spec, f, 30.0);
            }
            let random_seek_120 = simulate_particles_cpu(&spec, 120, 30.0);

            prop_assert_eq!(sequential_120.len(), random_seek_120.len());
            for (a, b) in sequential_120.iter().zip(random_seek_120.iter()) {
                prop_assert_eq!(a.alive, b.alive);
                prop_assert_eq!(a.position.map(f32::to_bits), b.position.map(f32::to_bits));
                prop_assert_eq!(a.velocity.map(f32::to_bits), b.velocity.map(f32::to_bits));
                prop_assert_eq!(a.color.map(f32::to_bits), b.color.map(f32::to_bits));
                prop_assert_eq!(a.size.to_bits(), b.size.to_bits());
                prop_assert_eq!(a.normalized_age.to_bits(), b.normalized_age.to_bits());
            }
        }
    }
}
