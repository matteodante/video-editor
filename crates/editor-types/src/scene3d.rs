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
