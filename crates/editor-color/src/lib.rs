//! Colour management over the statically linked OpenColorIO 2.5.2 that `scripts/build-ocio-static*.sh` vendors.
//!
//! The engine never runs OpenColorIO per pixel. It loads a config (a built-in one pinned by its versioned
//! `ocio://` URI, or a `.ocio` file the user picks), builds processors between colour spaces or through a
//! display and view, and bakes each processor into a [`Lut3d`] that `editor-gpu` applies as a 3D texture.
//! OpenColorIO has no WGSL target, and its Metal shader target is not used.

mod ffi;

use std::path::{Path, PathBuf};

/// The ACES 2.0 studio config built into OpenColorIO 2.5 (camera log spaces, ACEScg, Rec.709, P3, Rec.2020,
/// Rec.2100 PQ and HLG displays).
pub const STUDIO_CONFIG: &str = "ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5";
/// The smaller ACES 2.0 computer-graphics config built into OpenColorIO 2.5.
pub const CG_CONFIG: &str = "ocio://cg-config-v4.0.0_aces-v2.0_ocio-v2.5";
/// The built-in configs a project may name. `ocio://default` and the `-latest` aliases move with the library
/// version, so they are refused: a project must render the same after an OpenColorIO update.
pub const BUILTIN_CONFIGS: &[&str] = &[STUDIO_CONFIG, CG_CONFIG];

/// The OpenColorIO version linked in, for example `2.5.2`.
pub fn version() -> String {
    ffi::version()
}

/// Where a config comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ConfigSource {
    /// One of [`BUILTIN_CONFIGS`].
    Builtin(&'static str),
    /// An absolute path to a `.ocio` file.
    File(PathBuf),
}

/// Validates that `source` is a safe, canonical local `.ocio` file path (never a Windows UNC/network
/// path, device path, traversal path, or non-`.ocio` file). Enforced identically on Unix and Windows
/// so project files cannot trigger network fetches or arbitrary file reads across platforms.
pub fn validate_local_config_path(source: &str) -> Result<(), String> {
    if source.trim().is_empty()
        || source.contains('\0')
        || source.contains('\r')
        || source.contains('\n')
    {
        return Err(format!(
            "the OpenColorIO config path `{source}` contains forbidden characters"
        ));
    }
    // Reject Windows UNC, network, and device namespace prefixes regardless of host OS.
    if source.starts_with(r"\\")
        || source.starts_with("//")
        || source.starts_with(r"\/")
        || source.starts_with(r"/\")
    {
        return Err(format!(
            "the OpenColorIO config path `{source}` is a network or device path and is not allowed"
        ));
    }
    let bytes = source.as_bytes();
    let is_win_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let is_unix_abs = bytes.first() == Some(&b'/');
    if !is_win_drive && !is_unix_abs {
        return Err(format!(
            "the OpenColorIO config path `{source}` is not absolute"
        ));
    }
    // Reject extra colons in Windows drive paths (NTFS alternate data streams).
    if is_win_drive && source[2..].contains(':') {
        return Err(format!(
            "the OpenColorIO config path `{source}` contains an unsafe device or stream syntax"
        ));
    }
    let rest = if is_win_drive {
        &source[3..]
    } else {
        &source[1..]
    };
    if rest.is_empty() {
        return Err(format!(
            "the OpenColorIO config path `{source}` must name a `.ocio` file"
        ));
    }
    let mut last_segment = "";
    for seg in rest.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(format!(
                "the OpenColorIO config path `{source}` must be canonical without `.`, `..`, or empty segments"
            ));
        }
        let stem = seg.split('.').next().unwrap_or("");
        if is_windows_device_name(stem) {
            return Err(format!(
                "the OpenColorIO config path `{source}` uses a reserved device name"
            ));
        }
        last_segment = seg;
    }
    let ext_ok = last_segment
        .rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("ocio"));
    if !ext_ok {
        return Err(format!(
            "the OpenColorIO config path `{source}` must be a `.ocio` file"
        ));
    }
    Ok(())
}

fn is_windows_device_name(stem: &str) -> bool {
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

impl ConfigSource {
    /// Parses a project's `config` field: a pinned `ocio://` URI or a validated local `.ocio` path.
    pub fn parse(source: &str) -> Result<Self, String> {
        if source.starts_with("ocio://") {
            return BUILTIN_CONFIGS
                .iter()
                .find(|uri| **uri == source)
                .map(|uri| Self::Builtin(uri))
                .ok_or_else(|| {
                    format!(
                        "the OpenColorIO config `{source}` is not a pinned built-in config (use one of {})",
                        BUILTIN_CONFIGS.join(", ")
                    )
                });
        }
        validate_local_config_path(source)?;
        Ok(Self::File(Path::new(source).to_path_buf()))
    }

    pub fn as_str(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Builtin(uri) => (*uri).into(),
            Self::File(path) => path.to_string_lossy(),
        }
    }
}

/// A colour space of a config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorSpace {
    pub name: String,
    /// Defined against the config's display reference (a display encoding such as `sRGB - Display`), rather
    /// than the scene reference.
    pub display_referred: bool,
    /// Holds non-colour data that colour processing must leave alone.
    pub is_data: bool,
    /// Whether OpenColorIO reports this space as scene-linear (its `encoding` is `scene-linear` or its
    /// scene-referred transform is linear). Only scene-linear spaces may serve as the working space.
    pub scene_linear: bool,
    /// The OpenColorIO `encoding` attribute (`"scene-linear"`, `"log"`, `"sdr-video"`, `"hdr-video"`,
    /// `"data"`, or `""` when unset).
    pub encoding: String,
}

/// A loaded, validated OpenColorIO config.
pub struct Config {
    handle: ffi::ConfigHandle,
    cache_id: String,
}

/// Resolves and verifies a local `.ocio` file path before handing it to OpenColorIO: rejects symlinks
/// resolving to UNC/network shares, devices, non-regular files, or non-`.ocio` files.
fn resolve_safe_local_file(path: &Path) -> Result<String, String> {
    let raw = path
        .to_str()
        .ok_or_else(|| format!("the config path {} is not UTF-8", path.display()))?;
    validate_local_config_path(raw)?;
    let canonical = std::fs::canonicalize(path)
        .map_err(|e| format!("could not open `{}`: {e}", path.display()))?;
    let canon_str = canonical
        .to_str()
        .ok_or_else(|| format!("the config path {} is not UTF-8", canonical.display()))?;
    // On Windows `canonicalize` returns `\\?\C:\...` for local drives and `\\?\UNC\server\share\...`
    // for network shares; strip the local drive verbatim prefix and refuse UNC/device targets.
    let normalized = if let Some(rest) = canon_str.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        let local_drive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\';
        if !local_drive {
            return Err(format!(
                "the OpenColorIO config `{}` resolves to an unsafe network or device path",
                path.display()
            ));
        }
        rest
    } else {
        canon_str
    };
    validate_local_config_path(normalized)?;
    let meta = std::fs::metadata(&canonical)
        .map_err(|e| format!("could not read metadata for `{}`: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "the OpenColorIO config `{}` is not a regular file",
            path.display()
        ));
    }
    Ok(normalized.to_owned())
}

impl Config {
    pub fn load(source: &ConfigSource) -> Result<Self, String> {
        let handle = match source {
            ConfigSource::Builtin(uri) => ffi::ConfigHandle::from_file(uri),
            ConfigSource::File(path) => {
                let safe = resolve_safe_local_file(path)?;
                ffi::ConfigHandle::from_file(&safe)
            }
        }
        .map_err(|e| format!("the OpenColorIO config `{}`: {e}", source.as_str()))?;
        Self::finish(handle)
    }

    /// Parses a config from its YAML text (as [`Config::serialize`] writes it).
    pub fn from_yaml(text: &str) -> Result<Self, String> {
        Self::finish(ffi::ConfigHandle::from_yaml(text)?)
    }

    fn finish(handle: ffi::ConfigHandle) -> Result<Self, String> {
        handle.validate()?;
        let cache_id = handle.cache_id()?;
        Ok(Self { handle, cache_id })
    }

    /// The config as YAML text, from which [`Config::from_yaml`] rebuilds it.
    pub fn serialize(&self) -> Result<String, String> {
        self.handle.serialize()
    }

    /// Identifies the config's content: two configs with the same id build the same processors.
    pub fn cache_id(&self) -> &str {
        &self.cache_id
    }

    pub fn color_spaces(&self) -> Result<Vec<ColorSpace>, String> {
        self.handle
            .names(0, "")?
            .into_iter()
            .map(|name| {
                let (display_referred, is_data, scene_linear, encoding) =
                    self.handle.space_info(&name)?;
                Ok(ColorSpace {
                    name,
                    display_referred,
                    is_data,
                    scene_linear,
                    encoding,
                })
            })
            .collect()
    }

    pub fn color_space(&self, name: &str) -> Result<ColorSpace, String> {
        let (display_referred, is_data, scene_linear, encoding) = self.handle.space_info(name)?;
        Ok(ColorSpace {
            name: name.to_owned(),
            display_referred,
            is_data,
            scene_linear,
            encoding,
        })
    }

    pub fn displays(&self) -> Result<Vec<String>, String> {
        self.handle.names(1, "")
    }

    pub fn views(&self, display: &str) -> Result<Vec<String>, String> {
        self.handle.names(2, display)
    }

    /// Converts from colour space `src` to colour space `dst`.
    pub fn processor(&self, src: &str, dst: &str) -> Result<Processor, String> {
        Processor::new(self.handle.processor(src, dst))
            .map_err(|e| format!("OpenColorIO `{src}` to `{dst}`: {e}"))
    }

    /// Renders colour space `src` for `display` through `view`.
    pub fn display_view(&self, src: &str, display: &str, view: &str) -> Result<Processor, String> {
        Processor::new(self.handle.display_view(src, display, view, false))
            .map_err(|e| format!("OpenColorIO `{src}` to `{display}` / `{view}`: {e}"))
    }
}

/// A colour transform, applied on the CPU in 32-bit float.
pub struct Processor {
    handle: ffi::ProcessorHandle,
    cache_id: String,
}

impl Processor {
    fn new(handle: Result<ffi::ProcessorHandle, String>) -> Result<Self, String> {
        let handle = handle?;
        let cache_id = handle.cache_id()?;
        Ok(Self { handle, cache_id })
    }

    /// Identifies the transform: equal ids give equal pixels.
    pub fn cache_id(&self) -> &str {
        &self.cache_id
    }

    /// Transforms RGB triples in place.
    pub fn apply(&self, rgb: &mut [[f32; 3]]) -> Result<(), String> {
        for chunk in rgb.chunks_mut(1 << 16) {
            self.handle.apply_rgb(chunk)?;
        }
        Ok(())
    }

    /// Samples the transform on a `size`³ lattice laid out through `shaper`.
    pub fn bake(&self, size: u32, shaper: Shaper) -> Result<Lut3d, String> {
        if !(2..=129).contains(&size) {
            return Err(format!("a 3D LUT of size {size} (2 to 129)"));
        }
        let n = size as usize;
        let axis: Vec<f32> = (0..n)
            .map(|i| shaper.inverse(i as f32 / (n - 1) as f32))
            .collect();
        let mut rgb = Vec::with_capacity(n * n * n);
        for b in &axis {
            for g in &axis {
                for r in &axis {
                    rgb.push([*r, *g, *b]);
                }
            }
        }
        self.apply(&mut rgb)?;
        Ok(Lut3d { size, shaper, rgb })
    }
}

/// How a LUT's input axis is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shaper {
    /// Input in [0, 1], evenly spaced: display encodings and other code values.
    Identity,
    /// Linearly mapped range `[min, max]`, evenly spaced across the lattice: display codes with
    /// headroom/footroom so super-whites in float32 are not clipped at `[0, 1]`.
    Linear { min: f32, max: f32 },
    /// Scene-linear input from 0 to about `2^max`, laid out by `log2(x + 2^min)`: evenly spaced in stops above
    /// `2^min` and close to linear below it, so black (and negative input) lands on the first lattice point
    /// exactly rather than on the colour of `2^min`.
    Log2 { min: f32, max: f32 },
}

impl Shaper {
    /// The shaper for SDR display codes: covers `[-0.1, 1.1]` evenly so super-whites and slight
    /// undershoots in float32 survive the input LUT unclipped.
    pub const SDR_EXTENDED: Self = Self::Linear {
        min: -0.1,
        max: 1.1,
    };

    /// The shaper for scene-linear input: from about 0.00006 to 256, a little over 22 stops.
    pub const SCENE_LINEAR: Self = Self::Log2 {
        min: -14.0,
        max: 8.0,
    };

    /// Maps an input value to its position in [0, 1] along the lattice.
    pub fn forward(self, x: f32) -> f32 {
        match self {
            Self::Identity => x.clamp(0.0, 1.0),
            Self::Linear { min, max } => ((x - min) / (max - min)).clamp(0.0, 1.0),
            Self::Log2 { min, max } => {
                (((x.max(0.0) + min.exp2()).log2() - min) / (max - min)).clamp(0.0, 1.0)
            }
        }
    }

    /// The input value at position `u` along the lattice.
    pub fn inverse(self, u: f32) -> f32 {
        match self {
            Self::Identity => u,
            Self::Linear { min, max } => min + u * (max - min),
            Self::Log2 { min, max } => (min + u * (max - min)).exp2() - min.exp2(),
        }
    }
}

/// A baked 3D LUT: `rgb[r + g * size + b * size * size]` holds the output at lattice point `(r, g, b)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut3d {
    pub size: u32,
    pub shaper: Shaper,
    pub rgb: Vec<[f32; 3]>,
}

impl Lut3d {
    /// Tetrahedral lookup, the same arithmetic as the GPU pass in `editor-gpu`. Tetrahedral rather than trilinear
    /// interpolation: a neutral input reads only lattice points on the neutral axis, so greys never pick up the
    /// bends of a gamut mapper from the saturated corners of their cell.
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size as usize;
        let last = (n - 1) as f32;
        let mut i0 = [0usize; 3];
        let mut f = [0f32; 3];
        for c in 0..3 {
            let p = self.shaper.forward(rgb[c]) * last;
            let cell = p.floor().min(last - 1.0);
            i0[c] = cell as usize;
            f[c] = p - cell;
        }
        let at = |dr: usize, dg: usize, db: usize| {
            self.rgb[(i0[0] + dr) + (i0[1] + dg) * n + (i0[2] + db) * n * n]
        };
        let [fr, fg, fb] = f;
        let (w, c1, c2) = tetrahedron(fr, fg, fb);
        let (p1, p2) = (at(c1[0], c1[1], c1[2]), at(c2[0], c2[1], c2[2]));
        let (p0, p3) = (at(0, 0, 0), at(1, 1, 1));
        [0, 1, 2].map(|c| w[0] * p0[c] + w[1] * p1[c] + w[2] * p2[c] + w[3] * p3[c])
    }
}

/// The tetrahedron of a unit cube cell holding the fraction `(fr, fg, fb)`: the weights of corners 000, `c1`, `c2`
/// and 111, and the two middle corners.
fn tetrahedron(fr: f32, fg: f32, fb: f32) -> ([f32; 4], [usize; 3], [usize; 3]) {
    if fr > fg {
        if fg > fb {
            ([1.0 - fr, fr - fg, fg - fb, fb], [1, 0, 0], [1, 1, 0])
        } else if fr > fb {
            ([1.0 - fr, fr - fb, fb - fg, fg], [1, 0, 0], [1, 0, 1])
        } else {
            ([1.0 - fb, fb - fr, fr - fg, fg], [0, 0, 1], [1, 0, 1])
        }
    } else if fb > fg {
        ([1.0 - fb, fb - fg, fg - fr, fr], [0, 0, 1], [0, 1, 1])
    } else if fb > fr {
        ([1.0 - fg, fg - fb, fb - fr, fr], [0, 1, 0], [0, 1, 1])
    } else {
        ([1.0 - fg, fg - fr, fr - fb, fb], [0, 1, 0], [1, 1, 0])
    }
}

#[cfg(test)]
mod tests;
