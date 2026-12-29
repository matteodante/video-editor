//! A colour-managed project's OpenColorIO pipeline on the GPU (`metadata.colorManagement`). Every layer enters the
//! working space through an input transform, effects and compositing run there, and the frame leaves through the
//! output transform of what it is rendered for: the project's display and view, or the config's PQ or HLG display
//! under the HDR view. Each transform is baked once into a 3D LUT ([`LUT_SIZE`]³, tetrahedral lookup) and applied by
//! [`Lut3dPass`]; a project without colour management never builds a kit and draws as it always did.
//!
//! The input transforms are colorimetric (the config's colour space to the working space): SDR display codes come in
//! as sRGB with code 1.0 at scene 1.0, PQ and HLG video as their BT.2020 display light with 100 cd/m² at scene 1.0.

use editor_color::{Config, ConfigSource, Processor, Shaper};
use editor_core::project::{ColorManagement, Project};
use editor_core::render_plan::{COLOR_CONFIG_FINGERPRINT_KEY, MediaFingerprint, sha256_hex};
use editor_gpu::color::{Lut3dPass, Lut3dTexture, LutShaper};
use editor_gpu::compositing::Picture;
use editor_gpu::pool::TexturePool;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

/// Lattice points along each axis of a baked transform.
pub const LUT_SIZE: u32 = 65;

/// The colour space SDR display codes enter through, by the names the ACES 2.0 studio and CG configs give it.
const SDR_SPACES: [&str; 2] = ["sRGB - Display", "sRGB Encoded Rec.709 (sRGB)"];
/// The config's PQ display (and colour space): PQ video enters through it, and HDR viewing and PQ export use it.
pub const PQ_DISPLAY: &str = "Rec.2100-PQ - Display";
/// The config's HLG display (and colour space): HLG video enters through it, and HLG export uses it.
pub const HLG_DISPLAY: &str = "Rec.2100-HLG - Display";

/// What a layer's picture holds before its input transform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Signal {
    /// Display codes: ordinary video, pictures, text, shapes, and HDR video already tone mapped for SDR.
    #[default]
    Sdr,
    /// BT.2020 R'G'B' codes under the PQ transfer (SMPTE ST 2084).
    Pq,
    /// BT.2020 R'G'B' codes under the HLG transfer (ARIB STD-B67).
    Hlg,
}

/// What a frame is rendered for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OutputTarget {
    /// The project's display through its view.
    #[default]
    Sdr,
    /// BT.2020 PQ codes: the config's PQ display through the HDR view.
    Pq,
    /// BT.2020 HLG codes: the config's HLG display through the HDR view.
    Hlg,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Lut {
    Input(Signal),
    InputSpace(String),
    Output(OutputTarget),
}

/// The names a config holds for a colour-managed project, found once.
struct Checked {
    config: Config,
    sdr_space: &'static str,
    pq: bool,
    hlg: bool,
}

fn check(settings: &ColorManagement) -> Result<Checked, String> {
    let config = Config::load(&ConfigSource::parse(&settings.config)?)?;
    let spaces = config.color_spaces()?;
    let has_space = |name: &str| spaces.iter().any(|s| s.name == name);
    let working = spaces
        .iter()
        .find(|s| s.name == settings.working_space)
        .ok_or_else(|| {
            format!(
                "the colour config has no working space `{}`",
                settings.working_space
            )
        })?;
    if !working.scene_linear || working.display_referred || working.is_data {
        return Err(format!(
            "the working space `{}` is not scene-linear (encoding `{}`); pick a scene-linear working space",
            settings.working_space, working.encoding
        ));
    }
    let displays = config.displays()?;
    let has_view = |display: &str, view: &str| -> Result<bool, String> {
        Ok(displays.iter().any(|d| d == display)
            && config.views(display)?.iter().any(|v| v == view))
    };
    if !has_view(&settings.display, &settings.view)? {
        return Err(format!(
            "the colour config has no view `{}` on the display `{}`",
            settings.view, settings.display
        ));
    }
    let sdr_space = SDR_SPACES
        .into_iter()
        .find(|name| has_space(name))
        .ok_or_else(|| {
            format!(
                "the colour config has no sRGB colour space for pictures, text and SDR video (`{}` or `{}`)",
                SDR_SPACES[0], SDR_SPACES[1]
            )
        })?;
    let pq = has_space(PQ_DISPLAY) && has_view(PQ_DISPLAY, &settings.hdr_view)?;
    let hlg = has_space(HLG_DISPLAY) && has_view(HLG_DISPLAY, &settings.hdr_view)?;
    if displays.iter().any(|d| d == PQ_DISPLAY) && !pq {
        return Err(format!(
            "the colour config has no HDR view `{}` on the display `{PQ_DISPLAY}`",
            settings.hdr_view
        ));
    }
    Ok(Checked {
        config,
        sdr_space,
        pq,
        hlg,
    })
}

/// Checks a colour-managed project's settings against its config: the config loads and holds the working space,
/// the view on the display, an sRGB space for display codes, and the HDR view on the PQ display where it has one.
pub fn check_settings(settings: &ColorManagement) -> Result<(), String> {
    check(settings).map(|_| ())
}

/// Structured diagnostic emitted when a project's colour management config cannot be loaded and
/// playback falls back to unmanaged rendering instead of blocking project open.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ColorConfigWarning {
    pub config: String,
    pub working_space: String,
    pub reason: String,
}

/// Outcome of resolving a project's colour kit with fallback to unmanaged rendering.
pub struct ResolvedColorKit {
    pub kit: Option<ColorKit>,
    pub warning: Option<ColorConfigWarning>,
}

/// Builds a content-addressed fingerprint for a local `.ocio` config file (metadata + SHA-256 of
/// file bytes), so edits to a custom `.ocio` file invalidate render-graph and disk caches.
pub fn color_config_file_fingerprint(path: &Path) -> Option<MediaFingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    let bytes = std::fs::read(path).ok()?;
    let digest = sha256_hex(&bytes);
    let (modified_unix_secs, modified_nanos) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
    Some(MediaFingerprint {
        path: format!("{}#sha256:{digest}", path.to_string_lossy()),
        byte_len: meta.len(),
        modified_unix_secs,
        modified_nanos,
    })
}

/// Inserts a project's custom local `.ocio` file path into `media_paths` under
/// [`COLOR_CONFIG_FINGERPRINT_KEY`] so the render graph hashes its file content.
pub fn insert_color_config_path(project: &Project, media_paths: &mut HashMap<String, PathBuf>) {
    if let Some(settings) = &project.color_management
        && let Ok(ConfigSource::File(path)) = ConfigSource::parse(&settings.config)
    {
        media_paths.insert(COLOR_CONFIG_FINGERPRINT_KEY.to_owned(), path);
    }
}

/// A colour-managed project's baked transforms and the pass that applies them.
pub struct ColorKit {
    settings: ColorManagement,
    config: Config,
    sdr_space: &'static str,
    pq: bool,
    hlg: bool,
    sdr_to_working: Processor,
    hdr_white_nits: f32,
    cache_salt: String,
    pass: Lut3dPass,
    luts: Mutex<HashMap<Lut, Arc<Lut3dTexture>>>,
}

/// Scene mid grey, at which the HDR viewport matches the SDR view.
const MID_GREY: f32 = 0.18;
/// The range a matched SDR white may take; outside it the views are too far apart to match, and the BT.2408
/// reference white stands.
const WHITE_NITS_RANGE: std::ops::RangeInclusive<f64> = 80.0..=400.0;

/// The SDR white level, in cd/m², at which the HDR view shows scene mid grey as bright, relative to SDR white, as
/// the SDR view does (its display read with the sRGB curve). Turning the HDR viewport on then keeps the mid-tones
/// and only lets the highlights rise above SDR white; the ACES 2.0 1,000 cd/m² view matches at about 145 cd/m²,
/// where BT.2408's 203 would show the picture half a stop darker.
fn matched_white_nits(config: &Config, settings: &ColorManagement) -> f32 {
    let grey = |display: &str, view: &str| -> Option<f32> {
        let mut px = [[MID_GREY; 3]];
        config
            .display_view(&settings.working_space, display, view)
            .ok()?
            .apply(&mut px)
            .ok()?;
        Some(px[0][1])
    };
    let hdr_nits = grey(PQ_DISPLAY, &settings.hdr_view)
        .map(|code| editor_gpu::hdr::pq_eotf(f64::from(code)) * 10_000.0);
    let sdr_relative = grey(&settings.display, &settings.view)
        .map(|code| editor_gpu::hdr::srgb_decode(f64::from(code)));
    match (hdr_nits, sdr_relative) {
        (Some(nits), Some(relative))
            if relative > 0.0 && WHITE_NITS_RANGE.contains(&(nits / relative)) =>
        {
            (nits / relative) as f32
        }
        _ => editor_gpu::hdr::REFERENCE_WHITE_NITS as f32,
    }
}

impl ColorKit {
    pub fn new(device: &wgpu::Device, settings: &ColorManagement) -> Result<Self, String> {
        let Checked {
            config,
            sdr_space,
            pq,
            hlg,
        } = check(settings)?;
        let sdr_to_working = config.processor(sdr_space, &settings.working_space)?;
        let hdr_white_nits = if pq {
            matched_white_nits(&config, settings)
        } else {
            editor_gpu::hdr::REFERENCE_WHITE_NITS as f32
        };
        let file_digest = match ConfigSource::parse(&settings.config) {
            Ok(ConfigSource::File(path)) => std::fs::read(&path).ok().map(|b| sha256_hex(&b)),
            _ => None,
        };
        let salt_input = format!(
            "{}|{}|{}|{}",
            config.cache_id(),
            file_digest.as_deref().unwrap_or(""),
            settings.working_space,
            sdr_space
        );
        let cache_salt = sha256_hex(salt_input.as_bytes());
        Ok(Self {
            settings: settings.clone(),
            config,
            sdr_space,
            pq,
            hlg,
            sdr_to_working,
            hdr_white_nits,
            cache_salt,
            pass: Lut3dPass::new(device),
            luts: Mutex::new(HashMap::new()),
        })
    }

    pub fn settings(&self) -> &ColorManagement {
        &self.settings
    }

    /// Content-addressed salt identifying this config's content (including local `.ocio` bytes),
    /// working space, and SDR input space; used to salt effect LUT caches (e.g. gradient map).
    pub fn cache_salt(&self) -> &str {
        &self.cache_salt
    }

    /// Whether the loaded config defines a colour space named `name`.
    pub fn has_space(&self, name: &str) -> bool {
        self.config.color_space(name).is_ok()
    }

    /// Whether `signal` enters through its own colour space; where it does not (a config without a PQ or HLG
    /// display), HDR video is tone mapped for SDR before it enters, as an unmanaged project shows it.
    pub fn accepts(&self, signal: Signal) -> bool {
        match signal {
            Signal::Sdr => true,
            Signal::Pq => self.pq,
            Signal::Hlg => self.hlg,
        }
    }

    /// Whether the config can render for `target`.
    pub fn renders(&self, target: OutputTarget) -> bool {
        match target {
            OutputTarget::Sdr => true,
            OutputTarget::Pq => self.pq,
            OutputTarget::Hlg => self.hlg,
        }
    }

    /// The SDR white level, in cd/m², the HDR viewport shows PQ frames with (see [`matched_white_nits`]).
    pub fn hdr_white_nits(&self) -> f32 {
        self.hdr_white_nits
    }

    /// The project background (display codes) in the working space.
    pub fn background(&self, rgb: [u8; 3]) -> Result<[f32; 3], String> {
        self.picked(rgb.map(|c| f32::from(c) / 255.0))
    }

    /// A picked colour (straight display codes in 0..1, as a layer style or a transition hands it to the GPU) in the
    /// working space, through the exact transform the input LUT bakes, so it matches the same colour painted as a
    /// picture.
    pub fn picked(&self, rgb: [f32; 3]) -> Result<[f32; 3], String> {
        let mut px = [rgb];
        self.sdr_to_working.apply(&mut px)?;
        Ok(px[0])
    }

    /// The transform `which` bakes, and the lattice layout of its input: SDR display codes with
    /// extended headroom (`[-0.1, 1.1]`) so float32 super-whites survive unclipped, PQ/HLG/log
    /// codes in `[0, 1]`, and scene-linear values in stops.
    fn processor(&self, which: &Lut) -> Result<(Processor, Shaper), String> {
        let s = &self.settings;
        match which {
            Lut::Input(signal) => {
                let (space, shaper) = match signal {
                    Signal::Sdr => (self.sdr_space, Shaper::SDR_EXTENDED),
                    Signal::Pq => (PQ_DISPLAY, Shaper::Identity),
                    Signal::Hlg => (HLG_DISPLAY, Shaper::Identity),
                };
                let processor = self.config.processor(space, &s.working_space)?;
                Ok((processor, shaper))
            }
            Lut::InputSpace(space_name) => {
                let sp = self.config.color_space(space_name)?;
                let shaper = if sp.scene_linear {
                    Shaper::SCENE_LINEAR
                } else if sp.encoding == "sdr-video" || space_name == self.sdr_space {
                    Shaper::SDR_EXTENDED
                } else {
                    Shaper::Identity
                };
                let processor = self.config.processor(space_name, &s.working_space)?;
                Ok((processor, shaper))
            }
            Lut::Output(target) => {
                let (display, view) = match target {
                    OutputTarget::Sdr => (s.display.as_str(), s.view.as_str()),
                    OutputTarget::Pq => (PQ_DISPLAY, s.hdr_view.as_str()),
                    OutputTarget::Hlg => (HLG_DISPLAY, s.hdr_view.as_str()),
                };
                let processor = self.config.display_view(&s.working_space, display, view)?;
                Ok((processor, Shaper::SCENE_LINEAR))
            }
        }
    }

    /// The baked LUT of `which`, baked on first use.
    fn lut(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        which: Lut,
    ) -> Result<Arc<Lut3dTexture>, String> {
        let mut luts = self
            .luts
            .lock()
            .map_err(|_| "the colour LUTs are poisoned".to_string())?;
        if let Some(lut) = luts.get(&which) {
            return Ok(Arc::clone(lut));
        }
        let (processor, shaper) = self.processor(&which)?;
        let baked = processor.bake(LUT_SIZE, shaper)?;
        let shaper = match baked.shaper {
            Shaper::Identity => LutShaper::Identity,
            Shaper::Linear { min, max } => LutShaper::Linear { min, max },
            Shaper::Log2 { min, max } => LutShaper::Log2 { min, max },
        };
        let texture = Arc::new(
            Lut3dTexture::new(device, queue, baked.size, shaper, &baked.rgb).map_err(|e| e.0)?,
        );
        luts.insert(which, Arc::clone(&texture));
        Ok(texture)
    }

    /// `picture` (holding `signal`, `size` texels) in the working space, on a picture of `format` from `pool`.
    #[allow(clippy::too_many_arguments)]
    pub fn to_working(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        picture: &Picture,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        signal: Signal,
    ) -> Result<Picture, String> {
        if !self.accepts(signal) {
            return Err(format!(
                "the colour config has no colour space for {signal:?} video"
            ));
        }
        let lut = self.lut(device, queue, Lut::Input(signal))?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let target = pool.take(device, "working-space layer", size, format, usage);
        self.pass
            .encode(device, encoder, picture.level(0), target.texture(), &lut);
        Ok(Picture::from_pooled(target).with_has_alpha_opt(picture.has_alpha()))
    }

    /// Converts `picture` directly from a named OpenColorIO colour space (e.g. a camera log space
    /// declared via `InputColorSpace::ocio_space`) into the project's scene-linear working space,
    /// preserving full scene highlight range without passing through SDR display codes.
    #[allow(clippy::too_many_arguments)]
    pub fn to_working_from_space(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        picture: &Picture,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        space_name: &str,
    ) -> Result<Picture, String> {
        let lut = self.lut(device, queue, Lut::InputSpace(space_name.to_owned()))?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let target = pool.take(device, "working-space layer", size, format, usage);
        self.pass
            .encode(device, encoder, picture.level(0), target.texture(), &lut);
        Ok(Picture::from_pooled(target).with_has_alpha_opt(picture.has_alpha()))
    }

    /// Renders `src` (a working-space frame) for `target` onto `dst`, a texture of the same size.
    pub fn to_target(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::TextureView,
        dst: &wgpu::Texture,
        target: OutputTarget,
    ) -> Result<(), String> {
        if !self.renders(target) {
            return Err(format!(
                "the colour config `{}` has no display for {target:?} output",
                self.settings.config
            ));
        }
        let lut = self.lut(device, queue, Lut::Output(target))?;
        self.pass.encode(device, encoder, src, dst, &lut);
        Ok(())
    }
}

/// The kit for `project` (`None` without colour management), with `videos` set to decode the HDR signals it takes.
pub fn kit_for(
    device: &wgpu::Device,
    project: &Project,
    videos: &crate::video::Videos<'_>,
) -> Result<Option<ColorKit>, String> {
    let Some(settings) = &project.color_management else {
        return Ok(None);
    };
    let kit = ColorKit::new(device, settings)?;
    videos.set_hdr_signals(kit.accepts(Signal::Pq), kit.accepts(Signal::Hlg));
    Ok(Some(kit))
}

/// Like [`kit_for`], but if the project's colour config fails to load (for example a missing custom
/// `.ocio` file on another machine), falls back cleanly to unmanaged rendering and returns a
/// structured [`ColorConfigWarning`] instead of blocking project open.
pub fn kit_for_or_fallback(
    device: &wgpu::Device,
    project: &Project,
    videos: &crate::video::Videos<'_>,
) -> ResolvedColorKit {
    let Some(settings) = &project.color_management else {
        videos.set_hdr_signals(false, false);
        return ResolvedColorKit {
            kit: None,
            warning: None,
        };
    };
    match ColorKit::new(device, settings) {
        Ok(kit) => {
            videos.set_hdr_signals(kit.accepts(Signal::Pq), kit.accepts(Signal::Hlg));
            ResolvedColorKit {
                kit: Some(kit),
                warning: None,
            }
        }
        Err(reason) => {
            eprintln!(
                "[color] falling back to unmanaged rendering for `{}`: {reason}",
                settings.config
            );
            videos.set_hdr_signals(false, false);
            ResolvedColorKit {
                kit: None,
                warning: Some(ColorConfigWarning {
                    config: settings.config.clone(),
                    working_space: settings.working_space.clone(),
                    reason,
                }),
            }
        }
    }
}

/// What a colour config offers a project's settings: its scene-linear colour spaces (working-space choices), its
/// displays with their views, and whether it can take and render PQ and HLG.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigDescription {
    pub working_spaces: Vec<String>,
    pub displays: Vec<(String, Vec<String>)>,
    pub pq: bool,
    pub hlg: bool,
}

/// The built-in configs, by their versioned `ocio://` URIs.
pub fn builtin_configs() -> Vec<&'static str> {
    editor_color::BUILTIN_CONFIGS.to_vec()
}

/// Describes the config at `source` (a built-in's versioned `ocio://` URI or a `.ocio` file's absolute path).
pub fn describe_config(source: &str) -> Result<ConfigDescription, String> {
    let config = Config::load(&ConfigSource::parse(source)?)?;
    let spaces = config.color_spaces()?;
    let has_space = |name: &str| spaces.iter().any(|s| s.name == name);
    let mut displays = Vec::new();
    for display in config.displays()? {
        let views = config.views(&display)?;
        displays.push((display, views));
    }
    let has_display = |name: &str| displays.iter().any(|(d, _)| d == name);
    Ok(ConfigDescription {
        working_spaces: spaces
            .iter()
            .filter(|s| s.scene_linear && !s.display_referred && !s.is_data)
            .map(|s| s.name.clone())
            .collect(),
        pq: has_space(PQ_DISPLAY) && has_display(PQ_DISPLAY),
        hlg: has_space(HLG_DISPLAY) && has_display(HLG_DISPLAY),
        displays,
    })
}
