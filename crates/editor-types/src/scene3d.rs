//! Pure zero-dependency 2.5D and 3D scene data types: 1-node and 2-node virtual cameras,
//! physical Depth-of-Field parameters, orthographic/perspective multi-camera view presets,
//! and typed command patches.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CameraNodeMode {
    /// Oriented by `orientation` and `rotation` around its own `position`.
    OneNode,
    /// Automatically orients its forward axis from `position` toward `point_of_interest`,
    /// then applies local `orientation` and `rotation` offsets.
    #[default]
    TwoNode,
}

impl CameraNodeMode {
    pub const ALL: [Self; 2] = [Self::OneNode, Self::TwoNode];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneNode => "oneNode",
            Self::TwoNode => "twoNode",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "oneNode" | "one-node" | "1-node" => Some(Self::OneNode),
            "twoNode" | "two-node" | "2-node" => Some(Self::TwoNode),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CameraViewPreset {
    #[default]
    ActiveCamera,
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
    CustomView1,
    CustomView2,
    CustomView3,
}

impl CameraViewPreset {
    pub const ALL: [Self; 10] = [
        Self::ActiveCamera,
        Self::Top,
        Self::Bottom,
        Self::Front,
        Self::Back,
        Self::Left,
        Self::Right,
        Self::CustomView1,
        Self::CustomView2,
        Self::CustomView3,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ActiveCamera => "activeCamera",
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Front => "front",
            Self::Back => "back",
            Self::Left => "left",
            Self::Right => "right",
            Self::CustomView1 => "customView1",
            Self::CustomView2 => "customView2",
            Self::CustomView3 => "customView3",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "activeCamera" | "active" => Some(Self::ActiveCamera),
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            "front" => Some(Self::Front),
            "back" => Some(Self::Back),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "customView1" | "custom1" => Some(Self::CustomView1),
            "customView2" | "custom2" => Some(Self::CustomView2),
            "customView3" | "custom3" => Some(Self::CustomView3),
            _ => None,
        }
    }

    pub fn is_orthographic(self) -> bool {
        matches!(
            self,
            Self::Top | Self::Bottom | Self::Front | Self::Back | Self::Left | Self::Right
        )
    }
}

/// Physical thin-lens Depth-of-Field parameters for a virtual 3D camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraDepthOfField {
    pub enabled: bool,
    /// Distance in composition pixels from the camera plane to the sharp focal plane.
    pub focus_distance: f64,
    /// Virtual lens aperture diameter in composition pixels.
    pub aperture: f64,
    /// Artistic blur multiplier (`1.0` = 100% physical CoC).
    pub blur_level: f64,
    /// Lens f-number (e.g. `2.8`). Used alongside focal length when computing physical CoC.
    pub f_stop: f64,
}

impl Default for CameraDepthOfField {
    fn default() -> Self {
        Self {
            enabled: false,
            focus_distance: 1000.0,
            aperture: 30.0,
            blur_level: 1.0,
            f_stop: 2.8,
        }
    }
}

/// A 1-node or 2-node virtual 3D camera living on a timeline.
///
/// Coordinates use the composition-centered 3D frame:
/// - `+X` right
/// - `+Y` down
/// - `+Z` into the screen (away from the default camera)
#[derive(Clone, Debug, PartialEq)]
pub struct Camera3D {
    pub id: String,
    pub name: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub mode: CameraNodeMode,
    pub position: [f64; 3],
    pub point_of_interest: [f64; 3],
    pub orientation: [f64; 3],
    pub rotation: [f64; 3],
    /// Focal length in millimetres (36 mm full-frame default -> 50 mm = ~39.6 deg horizontal FOV).
    pub focal_length_mm: f64,
    /// Sensor / film width in millimetres (default `36.0`).
    pub film_size_mm: f64,
    /// Optional explicit camera zoom in composition pixels; when `None`, derived from `focal_length_mm` and `film_size_mm`.
    pub zoom_px: Option<f64>,
    pub near_plane: f64,
    pub far_plane: f64,
    pub dof: CameraDepthOfField,
    pub parent_id: Option<String>,
    pub enabled: bool,
}

impl Camera3D {
    pub fn with_defaults(
        id: impl Into<String>,
        track_id: impl Into<String>,
        from: i64,
        duration_in_frames: i64,
        canvas_width: f64,
    ) -> Self {
        let focal_length_mm = 50.0;
        let film_size_mm = 36.0;
        let default_zoom = (canvas_width.max(1.0) * focal_length_mm) / film_size_mm;
        Self {
            id: id.into(),
            name: "Camera".into(),
            track_id: track_id.into(),
            from,
            duration_in_frames,
            mode: CameraNodeMode::TwoNode,
            position: [0.0, 0.0, -default_zoom],
            point_of_interest: [0.0, 0.0, 0.0],
            orientation: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0],
            focal_length_mm,
            film_size_mm,
            zoom_px: None,
            near_plane: 1.0,
            far_plane: 100_000.0,
            dof: CameraDepthOfField {
                focus_distance: default_zoom,
                ..CameraDepthOfField::default()
            },
            parent_id: None,
            enabled: true,
        }
    }

    pub fn covers(&self, frame: i64) -> bool {
        self.enabled && frame >= self.from && frame < self.from + self.duration_in_frames
    }
}

/// Evaluated camera matrices and thin-lens parameters ready to upload to `editor-gpu`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene3dCameraState {
    /// Column-major 4x4 world-to-view matrix.
    pub view: [f32; 16],
    /// Column-major 4x4 view-to-clip matrix (`wgpu` Z in `[0, 1]`).
    pub projection: [f32; 16],
    /// Column-major 4x4 combined `projection * view` matrix.
    pub view_proj: [f32; 16],
    /// Camera eye position in world coordinates.
    pub eye_world: [f32; 3],
    pub near_plane: f32,
    pub far_plane: f32,
    /// Effective focal length in composition pixels (`zoom_px`).
    pub focal_length_px: f32,
    pub dof_enabled: bool,
    pub focus_distance: f32,
    pub aperture: f32,
    pub blur_level: f32,
    pub f_stop: f32,
    pub is_orthographic: bool,
    pub view_preset: CameraViewPreset,
}

/// Interactive orbit/pan/dolly overrides for custom 3D viewport views (`CustomView1`..`CustomView3`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CustomCameraOrbit {
    pub yaw_deg: f64,
    pub pitch_deg: f64,
    pub distance: f64,
    pub target: [f64; 3],
}

impl Default for CustomCameraOrbit {
    fn default() -> Self {
        Self {
            yaw_deg: -35.0,
            pitch_deg: 25.0,
            distance: 1800.0,
            target: [0.0, 0.0, 0.0],
        }
    }
}

/// Kind of 3D light source in the native 3D compositor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Light3DKind {
    Point,
    #[default]
    Spot,
    Directional,
    Ambient,
}

impl Light3DKind {
    pub const ALL: [Self; 4] = [Self::Point, Self::Spot, Self::Directional, Self::Ambient];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Spot => "spot",
            Self::Directional => "directional",
            Self::Ambient => "ambient",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "point" => Some(Self::Point),
            "spot" => Some(Self::Spot),
            "directional" | "parallel" => Some(Self::Directional),
            "ambient" => Some(Self::Ambient),
            _ => None,
        }
    }

    pub fn gpu_id(self) -> u32 {
        match self {
            Self::Ambient => 0,
            Self::Directional => 1,
            Self::Point => 2,
            Self::Spot => 3,
        }
    }

    pub fn supports_shadows(self) -> bool {
        matches!(self, Self::Spot | Self::Directional)
    }
}

/// Distance attenuation curve for Point and Spot 3D lights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LightFalloff {
    None,
    #[default]
    Smooth,
    InverseSquareClamped,
}

impl LightFalloff {
    pub const ALL: [Self; 3] = [Self::None, Self::Smooth, Self::InverseSquareClamped];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Smooth => "smooth",
            Self::InverseSquareClamped => "inverseSquareClamped",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::None),
            "smooth" => Some(Self::Smooth),
            "inverseSquareClamped" | "inverse-square-clamped" => Some(Self::InverseSquareClamped),
            _ => None,
        }
    }

    pub fn gpu_id(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Smooth => 1,
            Self::InverseSquareClamped => 2,
        }
    }
}

/// A 3D light source living on a timeline (`Point`, `Spot`, `Directional`, or `Ambient`).
#[derive(Clone, Debug, PartialEq)]
pub struct Light3D {
    pub id: String,
    pub name: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub kind: Light3DKind,
    /// Linear RGB light color in `[0, 1]`.
    pub color: [f64; 3],
    /// Light intensity multiplier (`1.0` = nominal 100%).
    pub intensity: f64,
    pub falloff: LightFalloff,
    /// Inner falloff radius in composition pixels.
    pub radius: f64,
    /// Outer falloff distance in composition pixels.
    pub falloff_distance: f64,
    /// Full spotlight cone angle in degrees (`Spot` only).
    pub cone_angle_deg: f64,
    /// Spotlight cone edge softness in `[0, 1]` (`Spot` only).
    pub cone_feather: f64,
    pub casts_shadows: bool,
    /// Shadow darkness factor in `[0, 1]` (`1.0` = fully dark occlusion).
    pub shadow_darkness: f64,
    /// PCF shadow diffusion radius in shadow-map texels (`>= 0`).
    pub shadow_diffusion: f64,
    /// Depth/slope shadow bias to suppress shadow acne.
    pub shadow_bias: f64,
    /// Optional per-light shadow map resolution in texels (`256..=4096`, clamped to adapter limit;
    /// `None` uses the legacy `1024` default).
    pub shadow_resolution: Option<u32>,
    /// Light source size for distance-growing PCSS shadow penumbra (`0.0` = legacy fixed PCF).
    pub shadow_light_size: f64,
    /// When `true` (default), directional shadow bounds fit what the active camera sees.
    pub shadow_fit_camera: bool,
    pub position: [f64; 3],
    pub target: [f64; 3],
    pub direction: [f64; 3],
    pub parent_id: Option<String>,
    pub enabled: bool,
}

impl Light3D {
    pub fn with_defaults(
        id: impl Into<String>,
        track_id: impl Into<String>,
        from: i64,
        duration_in_frames: i64,
        kind: Light3DKind,
    ) -> Self {
        let name = match kind {
            Light3DKind::Point => "Point Light",
            Light3DKind::Spot => "Spot Light",
            Light3DKind::Directional => "Directional Light",
            Light3DKind::Ambient => "Ambient Light",
        };
        Self {
            id: id.into(),
            name: name.into(),
            track_id: track_id.into(),
            from,
            duration_in_frames,
            kind,
            color: [1.0, 1.0, 1.0],
            intensity: if kind == Light3DKind::Ambient {
                0.25
            } else {
                1.0
            },
            falloff: LightFalloff::Smooth,
            radius: 300.0,
            falloff_distance: 2500.0,
            cone_angle_deg: 55.0,
            cone_feather: 0.25,
            casts_shadows: kind.supports_shadows(),
            shadow_darkness: 0.85,
            shadow_diffusion: 1.5,
            shadow_bias: 0.002,
            shadow_resolution: None,
            shadow_light_size: 0.0,
            shadow_fit_camera: true,
            position: [0.0, -400.0, -600.0],
            target: [0.0, 0.0, 0.0],
            direction: [0.0, 0.6, 0.8],
            parent_id: None,
            enabled: true,
        }
    }

    pub fn covers(&self, frame: i64) -> bool {
        self.enabled && frame >= self.from && frame < self.from + self.duration_in_frames
    }
}

/// Bevel rim profile for extruded 3D text and vector shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExtrusionBevelStyle {
    #[default]
    None,
    Angular,
    Concave,
    Convex,
}

impl ExtrusionBevelStyle {
    pub const ALL: [Self; 4] = [Self::None, Self::Angular, Self::Concave, Self::Convex];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Angular => "angular",
            Self::Concave => "concave",
            Self::Convex => "convex",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::None),
            "angular" => Some(Self::Angular),
            "concave" => Some(Self::Concave),
            "convex" => Some(Self::Convex),
            _ => None,
        }
    }
}

/// Direction in which 3D extrusion grows relative to the layer's local `z = 0` plane.
/// - `Both` (default): grows symmetrically across `[-depth / 2, +depth / 2]`.
/// - `Back`: keeps the front cap flush on `z = 0` and grows backward into `[0, +depth]` (away from the default camera).
/// - `Front`: keeps the back cap flush on `z = 0` and grows forward into `[-depth, 0]` (toward the default camera).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExtrusionDirection {
    #[default]
    Both,
    Back,
    Front,
}

impl ExtrusionDirection {
    pub const ALL: [Self; 3] = [Self::Both, Self::Back, Self::Front];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Back => "back",
            Self::Front => "front",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "both" => Some(Self::Both),
            "back" => Some(Self::Back),
            "front" => Some(Self::Front),
            _ => None,
        }
    }
}

/// PBR surface material for front, bevel, or side faces of an extruded 3D shape/text layer.
/// Shares the same lighting, shadow, roughness, metallic, and reflection vocabulary as
/// [`LayerMaterial3D`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtrusionMaterial {
    /// RGBA base color in `[0, 1]`.
    pub base_color: [f64; 4],
    pub metallic: f64,
    pub roughness: f64,
    pub emissive: [f64; 3],
    /// When `false`, the face renders its own color without scene lights or studio IBL.
    pub accepts_lights: bool,
    pub casts_shadows: bool,
    pub receives_shadows: bool,
    /// Shadow darkening multiplier in `[0, 1]` (`0.0` = no shadow, `1.0` = full light darkness).
    pub shadow_strength: f64,
    /// Explicit environment reflection strength in `[0, 4]` with Schlick Fresnel (`0.0` = off).
    pub reflection: f64,
}

impl Default for ExtrusionMaterial {
    fn default() -> Self {
        Self {
            base_color: [0.92, 0.92, 0.95, 1.0],
            metallic: 0.1,
            roughness: 0.45,
            emissive: [0.0, 0.0, 0.0],
            accepts_lights: true,
            casts_shadows: true,
            receives_shadows: true,
            shadow_strength: 1.0,
            reflection: 0.0,
        }
    }
}

/// Per-layer 3D surface material options for flat 3D layers (`image`, `video`, `text`,
/// `shape`, `composition`). Shares the same property vocabulary as [`ExtrusionMaterial`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerMaterial3D {
    /// When `false`, the layer renders its own picture without scene lighting or studio IBL
    /// (for example a self-lit screen inside a lit 3D room).
    pub accepts_lights: bool,
    /// When `true`, shadow maps from shadow-casting lights attenuate this surface.
    pub receives_shadows: bool,
    /// Shadow darkening strength in `[0, 1]` (`0.0` = no shadow, `1.0` = full light darkness).
    pub shadow_strength: f64,
    /// When `true`, this layer casts into shadow maps.
    pub casts_shadows: bool,
    /// Metallic factor in `[0, 1]` (`0.0` = dielectric, `1.0` = conductor).
    pub metallic: f64,
    /// Surface roughness in `[0.04, 1.0]` (`0.04` = mirror/glass, `1.0` = fully diffuse).
    pub roughness: f64,
    /// Environment reflection strength in `[0, 4]` with Schlick Fresnel (`0.0` = off).
    /// On translucent layers, adds front-surface Fresnel sheen and alpha so a glass panel can
    /// live on a single layer.
    pub reflection: f64,
}

impl Default for LayerMaterial3D {
    fn default() -> Self {
        Self {
            accepts_lights: true,
            receives_shadows: true,
            shadow_strength: 1.0,
            casts_shadows: true,
            metallic: 0.0,
            roughness: 0.85,
            reflection: 0.0,
        }
    }
}

/// 3D extrusion geometry and per-face PBR materials attached to a 3D text or vector shape layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtrusionSettings {
    /// Total extrusion thickness in composition pixels.
    pub depth: f64,
    /// Direction of extrusion relative to the layer's local `z = 0` plane (`both` default: `[-depth/2, +depth/2]`, `back`: `[0, +depth]`, `front`: `[-depth, 0]`).
    pub direction: ExtrusionDirection,
    pub bevel_style: ExtrusionBevelStyle,
    /// Bevel width and Z depth in composition pixels.
    pub bevel_depth: f64,
    /// Number of bevel profile subdivisions (`1..=16`).
    pub bevel_segments: u32,
    pub front_material: ExtrusionMaterial,
    pub bevel_material: ExtrusionMaterial,
    pub side_material: ExtrusionMaterial,
}

impl Default for ExtrusionSettings {
    fn default() -> Self {
        Self {
            depth: 40.0,
            direction: ExtrusionDirection::Both,
            bevel_style: ExtrusionBevelStyle::Angular,
            bevel_depth: 4.0,
            bevel_segments: 4,
            front_material: ExtrusionMaterial::default(),
            bevel_material: ExtrusionMaterial {
                base_color: [0.78, 0.80, 0.86, 1.0],
                metallic: 0.35,
                roughness: 0.35,
                ..ExtrusionMaterial::default()
            },
            side_material: ExtrusionMaterial {
                base_color: [0.65, 0.68, 0.75, 1.0],
                metallic: 0.25,
                roughness: 0.5,
                ..ExtrusionMaterial::default()
            },
        }
    }
}

/// Reference to a glTF 2.0 / `.glb` 3D model asset rendered with Cook-Torrance GGX PBR + IBL.
#[derive(Clone, Debug, PartialEq)]
pub struct GltfModelRef {
    pub media_id: String,
    pub scale: f64,
    pub ibl_intensity: f64,
    pub casts_shadows: bool,
    pub receives_shadows: bool,
    /// Optional uniform metallic override in `[0, 1]` applied on top of glTF material factors.
    pub metallic_override: Option<f64>,
    /// Optional uniform roughness override in `[0, 1]` applied on top of glTF material factors.
    pub roughness_override: Option<f64>,
    /// Linear RGBA tint multiplied into each primitive's baseColorFactor.
    pub base_color_tint: [f64; 4],
}

impl GltfModelRef {
    pub fn with_defaults(media_id: impl Into<String>) -> Self {
        Self {
            media_id: media_id.into(),
            scale: 1.0,
            ibl_intensity: 1.0,
            casts_shadows: true,
            receives_shadows: true,
            metallic_override: None,
            roughness_override: None,
            base_color_tint: [1.0, 1.0, 1.0, 1.0],
        }
    }
}

/// Sky background kind for a 3D scene (`solid`, `gradient`, or equirectangular `image`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sky3dKind {
    #[default]
    Solid,
    Gradient,
    Image,
}

impl Sky3dKind {
    pub const ALL: [Self; 3] = [Self::Solid, Self::Gradient, Self::Image];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Gradient => "gradient",
            Self::Image => "image",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "solid" => Some(Self::Solid),
            "gradient" => Some(Self::Gradient),
            "image" => Some(Self::Image),
            _ => None,
        }
    }

    pub fn gpu_id(self) -> u32 {
        match self {
            Self::Solid => 0,
            Self::Gradient => 1,
            Self::Image => 2,
        }
    }
}

/// Camera-tied 3D sky background (solid color, vertical sky dome gradient, or equirectangular image).
#[derive(Clone, Debug, PartialEq)]
pub struct Sky3dSettings {
    pub kind: Sky3dKind,
    /// Solid color, or horizon color for `Gradient`, in `[0, 1]`.
    pub color: [f64; 3],
    /// Zenith (upper sky) color for `Gradient` in `[0, 1]`.
    pub top_color: [f64; 3],
    /// Nadir (ground) color for `Gradient` in `[0, 1]`.
    pub bottom_color: [f64; 3],
    /// Equirectangular panorama media ID for `Image` sky.
    pub media_id: Option<String>,
    /// Brightness multiplier (`1.0` default, range `[0, 8]`).
    pub intensity: f64,
    /// Horizontal yaw rotation in degrees around the world vertical axis.
    pub rotation_deg: f64,
}

impl Default for Sky3dSettings {
    fn default() -> Self {
        Self {
            kind: Sky3dKind::Gradient,
            color: [0.62, 0.70, 0.82],
            top_color: [0.16, 0.30, 0.58],
            bottom_color: [0.14, 0.14, 0.16],
            media_id: None,
            intensity: 1.0,
            rotation_deg: 0.0,
        }
    }
}

/// Distance attenuation mode for 3D scene fog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fog3dMode {
    #[default]
    Linear,
    Exponential,
}

impl Fog3dMode {
    pub const ALL: [Self; 2] = [Self::Linear, Self::Exponential];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Exponential => "exponential",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s {
            "linear" => Some(Self::Linear),
            "exponential" | "exp" => Some(Self::Exponential),
            _ => None,
        }
    }

    pub fn gpu_id(self) -> u32 {
        match self {
            Self::Linear => 1,
            Self::Exponential => 2,
        }
    }
}

/// Distance fog settings for a 3D scene (off when `Scene3dSettings::fog` is `None`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog3dSettings {
    pub mode: Fog3dMode,
    /// Fog RGB color in `[0, 1]`.
    pub color: [f64; 3],
    /// Camera distance in composition pixels where fog starts (`>= 0`).
    pub start: f64,
    /// Camera distance in composition pixels where linear fog reaches 100% (or ~95% for exponential).
    pub end: f64,
    /// Optional explicit exponential density (`> 0`). When `None`, derived as `3.0 / max(end - start, 1.0)`.
    pub density: Option<f64>,
}

impl Default for Fog3dSettings {
    fn default() -> Self {
        Self {
            mode: Fog3dMode::Linear,
            color: [0.62, 0.70, 0.82],
            start: 400.0,
            end: 3000.0,
            density: None,
        }
    }
}

/// Composition-wide 3D sub-frame motion blur and optional accumulation Depth of Field settings.
/// Reuses the 2D `motionBlur.shutterDegrees` vocabulary (`0..=360`) and adds phase and sample counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene3dMotionBlurSettings {
    /// Shutter angle in degrees (`0.0..=360.0`, default `180.0`).
    pub shutter_degrees: f64,
    /// Shutter phase offset in degrees (`-360.0..=360.0`, default `-90.0` centered on the frame).
    pub shutter_phase: f64,
    /// Sub-frame sample count used during export (`2..=64`, default `16`).
    pub samples: u32,
    /// Sub-frame sample count used during interactive preview (`1..=64`, default `4`).
    pub preview_samples: u32,
    /// When `true` (default) and camera Depth of Field is enabled, jitters the camera across the
    /// thin-lens disk over the same samples instead of running the post-pass DoF blur.
    pub accumulate_dof: bool,
}

impl Default for Scene3dMotionBlurSettings {
    fn default() -> Self {
        Self {
            shutter_degrees: 180.0,
            shutter_phase: -90.0,
            samples: 16,
            preview_samples: 4,
            accumulate_dof: true,
        }
    }
}

/// Composition-wide 3D scene settings (shading space, sky, fog, 3D motion blur).
/// All fields default to the legacy/off behaviour so existing projects render byte-identically.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene3dSettings {
    /// When true, 3D lighting, blending, sky, fog, and DoF compute in linear light
    /// (decoding display sRGB textures/materials on input and encoding back to sRGB on output
    /// unless the project is already colour-managed in a scene-linear working space).
    pub linear_shading: bool,
    /// Optional camera-tied 3D sky background (off by default).
    pub sky: Option<Sky3dSettings>,
    /// Optional linear or exponential distance fog (off by default).
    pub fog: Option<Fog3dSettings>,
    /// Optional 3D sub-frame motion blur and accumulation DoF (off by default).
    pub motion_blur: Option<Scene3dMotionBlurSettings>,
}

/// Exact IEC 61966-2-1 sRGB-to-linear transfer function for a single channel.
pub fn srgb_to_linear_f32(c: f32) -> f32 {
    let x = c.max(0.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact IEC 61966-2-1 linear-to-sRGB transfer function for a single channel.
pub fn linear_to_srgb_f32(c: f32) -> f32 {
    let x = c.max(0.0);
    if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// Evaluated 3D light parameters ready for GPU uniform upload and shadow-map rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedLight3D {
    pub kind: Light3DKind,
    pub color: [f32; 3],
    pub intensity: f32,
    pub falloff: LightFalloff,
    pub radius: f32,
    pub falloff_distance: f32,
    pub position: [f32; 3],
    pub target: [f32; 3],
    pub direction: [f32; 3],
    pub cone_cos_inner: f32,
    pub cone_cos_outer: f32,
    pub casts_shadows: bool,
    pub shadow_darkness: f32,
    pub shadow_diffusion: f32,
    pub shadow_bias: f32,
    /// Effective shadow map resolution in texels (`256..=4096`, further clamped by GPU adapter).
    pub shadow_resolution: u32,
    /// Precomputed UV-space light size for PCSS blocker search and penumbra (`0.0` = fixed PCF).
    pub shadow_pcss_light_size_uv: f32,
    /// Perspective shadow frustum near plane (`0.0` for orthographic directional lights).
    pub shadow_near: f32,
    /// Perspective shadow frustum far plane, or orthographic shadow depth span.
    pub shadow_far: f32,
    /// Column-major 4x4 light-space `projection * view` matrix (valid when `casts_shadows` is true).
    pub shadow_view_proj: [f32; 16],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_mode_and_view_preset_round_trip() {
        for mode in CameraNodeMode::ALL {
            assert_eq!(CameraNodeMode::from_str_id(mode.as_str()), Some(mode));
        }
        for preset in CameraViewPreset::ALL {
            assert_eq!(CameraViewPreset::from_str_id(preset.as_str()), Some(preset));
        }
        assert!(CameraViewPreset::Top.is_orthographic());
        assert!(CameraViewPreset::Front.is_orthographic());
        assert!(CameraViewPreset::Left.is_orthographic());
        assert!(!CameraViewPreset::ActiveCamera.is_orthographic());
        assert!(!CameraViewPreset::CustomView1.is_orthographic());
    }

    #[test]
    fn camera_default_zoom_matches_50mm_on_36mm_film() {
        let cam = Camera3D::with_defaults("cam-1", "t-1", 0, 120, 1920.0);
        let expected = 1920.0 * 50.0 / 36.0;
        assert!((cam.position[2] + expected).abs() < 1e-6);
        assert!((cam.dof.focus_distance - expected).abs() < 1e-6);
        assert!(cam.covers(0));
        assert!(cam.covers(119));
        assert!(!cam.covers(120));
    }
}
