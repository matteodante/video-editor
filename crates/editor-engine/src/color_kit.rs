//! A colour-managed project's OpenColorIO pipeline on the GPU (`metadata.colorManagement`). Every layer enters the
//! working space through an input transform, effects and compositing run there, and the frame leaves through the
//! output transform of what it is rendered for: the project's display and view, or the config's PQ or HLG display
//! under the HDR view. Each transform is baked once into a 3D LUT ([`LUT_SIZE`]³, tetrahedral lookup) and applied by
//! [`Lut3dPass`]; a project without colour management never builds a kit and draws as it always did.
//!
//! The input transforms are colorimetric (the config's colour space to the working space): SDR display codes come in
//! as sRGB with code 1.0 at scene 1.0, PQ and HLG video as their BT.2020 display light with 100 cd/m² at scene 1.0.

use editor_color::{Config, ConfigSource, Processor, Shaper};
use editor_core::project::ColorManagement;
use editor_gpu::color::{Lut3dPass, Lut3dTexture, LutShaper};
use editor_gpu::compositing::Picture;
use editor_gpu::pool::TexturePool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Lut {
    Input(Signal),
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
    if !has_space(&settings.working_space) {
        return Err(format!(
            "the colour config has no working space `{}`",
            settings.working_space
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

/// A colour-managed project's baked transforms and the pass that applies them.
pub struct ColorKit {
    settings: ColorManagement,
    config: Config,
    sdr_space: &'static str,
    pq: bool,
    hlg: bool,
    sdr_to_working: Processor,
    hdr_white_nits: f32,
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
        Ok(Self {
            settings: settings.clone(),
            config,
            sdr_space,
            pq,
            hlg,
            sdr_to_working,
            hdr_white_nits,
            pass: Lut3dPass::new(device),
            luts: Mutex::new(HashMap::new()),
        })
    }

    pub fn settings(&self) -> &ColorManagement {
        &self.settings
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

    /// The transform `which` bakes, and the lattice layout of its input: display codes evenly, scene-linear values
    /// in stops.
    fn processor(&self, which: Lut) -> Result<(Processor, Shaper), String> {
        let s = &self.settings;
        match which {
            Lut::Input(signal) => {
                let space = match signal {
                    Signal::Sdr => self.sdr_space,
                    Signal::Pq => PQ_DISPLAY,
                    Signal::Hlg => HLG_DISPLAY,
                };
                let processor = self.config.processor(space, &s.working_space)?;
                Ok((processor, Shaper::Identity))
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
        let (processor, shaper) = self.processor(which)?;
        let baked = processor.bake(LUT_SIZE, shaper)?;
        let shaper = match baked.shaper {
            Shaper::Identity => LutShaper::Identity,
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
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let target = pool.take(device, "working-space layer", size, format, usage);
        self.pass
            .encode(device, encoder, picture.level(0), target.texture(), &lut);
        Ok(Picture::from_pooled(target))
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
    project: &editor_core::project::Project,
    videos: &crate::video::Videos<'_>,
) -> Result<Option<ColorKit>, String> {
    let Some(settings) = &project.color_management else {
        return Ok(None);
    };
    let kit = ColorKit::new(device, settings)?;
    videos.set_hdr_signals(kit.accepts(Signal::Pq), kit.accepts(Signal::Hlg));
    Ok(Some(kit))
}

/// What a colour config offers a project's settings: its scene-referred colour spaces (working-space choices), its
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
            .filter(|s| !s.display_referred && !s.is_data)
            .map(|s| s.name.clone())
            .collect(),
        pq: has_space(PQ_DISPLAY) && has_display(PQ_DISPLAY),
        hlg: has_space(HLG_DISPLAY) && has_display(HLG_DISPLAY),
        displays,
    })
}
