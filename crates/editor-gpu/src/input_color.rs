use crate::compositing::Picture;
use crate::pool::TexturePool;
use crate::working::{self, WorkingFormat};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, RwLock};

/// What an input colour space's transform hands the pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputTarget {
    /// Display codes, as ordinary BT.709 video holds: shown as they are, and in a colour-managed project brought
    /// into its working space through the sRGB input transform.
    DisplayReferred,
    /// Scene-linear values already in a colour-managed project's working space: no input transform follows (an
    /// unmanaged project shows them as display codes).
    SceneLinear,
}

pub trait InputColorSpace: Send + Sync {
    fn id(&self) -> &'static str;

    fn display_name(&self) -> &'static str;

    /// WGSL defining `fn transformInput(c: vec3f) -> vec3f`, from the space's codes to the target of
    /// [`InputColorSpace::target`].
    fn wgsl_transform_fn(&self) -> &str;

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3];

    /// What [`InputColorSpace::wgsl_transform_fn`] gives: display codes unless the space says otherwise.
    fn target(&self) -> InputTarget {
        InputTarget::DisplayReferred
    }

    /// The OpenColorIO colour space name representing this input space directly when a project is
    /// colour managed (for example `"D-Log D-Gamut"` or `"Rec.2100-PQ - Display"`), if any.
    fn ocio_space(&self) -> Option<&'static str> {
        None
    }
}

/// Returns `true` when a declared HDR input space (`rec2020-pq` / `rec2020-hlg`) would duplicate
/// the transfer already tagged on the decoded video stream, avoiding double tone-mapping.
pub fn should_skip_declared_hdr(
    space_id: &str,
    stream_transfer: Option<editor_types::Transfer>,
) -> bool {
    matches!(
        (space_id, stream_transfer),
        ("rec2020-pq", Some(editor_types::Transfer::Pq))
            | ("rec2020-hlg", Some(editor_types::Transfer::Hlg))
    )
}

struct Rec709Space;
struct SrgbSpace;
struct Rec2020HlgSpace {
    wgsl: String,
}
struct Rec2020PqSpace {
    wgsl: String,
}

#[inline]
fn bt709_oetf(l: f64) -> f64 {
    let v = l.max(0.0);
    if v < 0.018 {
        4.5 * v
    } else {
        1.099 * v.powf(0.45) - 0.099
    }
}

impl InputColorSpace for Rec709Space {
    fn id(&self) -> &'static str {
        "rec709"
    }

    fn display_name(&self) -> &'static str {
        "Rec. 709"
    }

    fn wgsl_transform_fn(&self) -> &'static str {
        "fn transformInput(c: vec3f) -> vec3f { return max(c, vec3f(0.0)); }"
    }

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
        rgb.map(|v| v.max(0.0))
    }
}

impl InputColorSpace for SrgbSpace {
    fn id(&self) -> &'static str {
        "srgb"
    }

    fn display_name(&self) -> &'static str {
        "sRGB"
    }

    fn wgsl_transform_fn(&self) -> &'static str {
        r#"
fn srgbToLinear(v: f32) -> f32 {
  let x = max(v, 0.0);
  if (x <= 0.04045) { return x / 12.92; }
  return pow((x + 0.055) / 1.055, 2.4);
}
fn linearTo709(v: f32) -> f32 {
  let x = max(v, 0.0);
  if (x < 0.018) { return 4.5 * x; }
  return 1.099 * pow(x, 0.45) - 0.099;
}
fn transformInput(c: vec3f) -> vec3f {
  return vec3f(
    linearTo709(srgbToLinear(c.r)),
    linearTo709(srgbToLinear(c.g)),
    linearTo709(srgbToLinear(c.b))
  );
}
"#
    }

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
        rgb.map(|v| {
            let x = v.max(0.0);
            let lin = if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            };
            bt709_oetf(lin)
        })
    }

    fn ocio_space(&self) -> Option<&'static str> {
        Some("sRGB - Display")
    }
}

/// The WGSL of a BT.2020 PQ or HLG signal shown on an SDR display: the BT.2390 tone map of `hdr.rs`, the same the
/// decoder gives tagged PQ and HLG streams, so declaring a mis-tagged clip's space gives what its tags would have.
fn hdr_transform_wgsl(hlg: bool) -> String {
    let m = crate::color::bt2020_to_bt709();
    let row = |r: [f64; 3]| {
        format!(
            "vec3f({:?}, {:?}, {:?})",
            r[0] as f32, r[1] as f32, r[2] as f32
        )
    };
    format!(
        "{}\nfn transformInput(c: vec3f) -> vec3f {{ return hdr_to_sdr(c, {hlg}, {}, {}, {}); }}\n",
        crate::hdr::HDR_WGSL,
        row(m[0]),
        row(m[1]),
        row(m[2]),
    )
}

impl InputColorSpace for Rec2020HlgSpace {
    fn id(&self) -> &'static str {
        "rec2020-hlg"
    }

    fn display_name(&self) -> &'static str {
        "Rec. 2020 HLG"
    }

    fn wgsl_transform_fn(&self) -> &str {
        &self.wgsl
    }

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
        crate::hdr::hdr_to_sdr(rgb, true, crate::color::bt2020_to_bt709())
    }

    fn ocio_space(&self) -> Option<&'static str> {
        Some("Rec.2100-HLG - Display")
    }
}

impl InputColorSpace for Rec2020PqSpace {
    fn id(&self) -> &'static str {
        "rec2020-pq"
    }

    fn display_name(&self) -> &'static str {
        "Rec. 2020 PQ"
    }

    fn wgsl_transform_fn(&self) -> &str {
        &self.wgsl
    }

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
        crate::hdr::hdr_to_sdr(rgb, false, crate::color::bt2020_to_bt709())
    }

    fn ocio_space(&self) -> Option<&'static str> {
        Some("Rec.2100-PQ - Display")
    }
}

pub struct ColorSpaceRegistry {
    spaces: RwLock<BTreeMap<String, Arc<dyn InputColorSpace>>>,
}

impl ColorSpaceRegistry {
    pub fn empty() -> Self {
        Self {
            spaces: RwLock::new(BTreeMap::new()),
        }
    }

    pub fn with_defaults() -> Self {
        let reg = Self::empty();
        reg.register(Arc::new(Rec709Space));
        reg.register(Arc::new(SrgbSpace));
        reg.register(Arc::new(Rec2020HlgSpace {
            wgsl: hdr_transform_wgsl(true),
        }));
        reg.register(Arc::new(Rec2020PqSpace {
            wgsl: hdr_transform_wgsl(false),
        }));
        reg
    }

    pub fn register(&self, space: Arc<dyn InputColorSpace>) {
        if let Ok(mut map) = self.spaces.write() {
            map.insert(space.id().to_owned(), space);
        }
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn InputColorSpace>> {
        self.spaces.read().ok().and_then(|map| map.get(id).cloned())
    }

    pub fn list(&self) -> Vec<(&'static str, &'static str)> {
        self.spaces
            .read()
            .map(|map| map.values().map(|s| (s.id(), s.display_name())).collect())
            .unwrap_or_default()
    }
}

impl Default for ColorSpaceRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

const INPUT_COLOR_PRELUDE: &str = r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4f {
  var pos = array<vec2f, 3>(
    vec2f(-1.0, -3.0),
    vec2f(3.0, 1.0),
    vec2f(-1.0, 1.0)
  );
  return vec4f(pos[idx], 0.0, 1.0);
}
@group(0) @binding(0) var inputTex: texture_2d<f32>;
"#;

const INPUT_COLOR_EPILOGUE: &str = r#"
@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let px = textureLoad(inputTex, vec2i(pos.xy), 0);
  return vec4f(transformInput(px.rgb), px.a);
}
"#;

pub struct InputColorPass {
    working: WorkingFormat,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: Mutex<HashMap<String, wgpu::RenderPipeline>>,
}

impl InputColorPass {
    pub fn new(device: &wgpu::Device, working: WorkingFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("input color layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("input color pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        Self {
            working,
            layout,
            pipeline_layout,
            pipelines: Mutex::new(HashMap::new()),
        }
    }

    pub fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        source: &Picture,
        size: (u32, u32),
        space: &dyn InputColorSpace,
    ) -> Result<Picture, String> {
        if should_skip_declared_hdr(space.id(), source.stream_transfer()) {
            return Ok(source.clone());
        }
        let id = space.id();
        let pipeline = {
            let mut guard = self
                .pipelines
                .lock()
                .map_err(|_| "input color pipelines poisoned")?;
            if let Some(p) = guard.get(id) {
                p.clone()
            } else {
                let wgsl = format!(
                    "{INPUT_COLOR_PRELUDE}\n{}\n{INPUT_COLOR_EPILOGUE}",
                    space.wgsl_transform_fn()
                );
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(id),
                    source: wgpu::ShaderSource::Wgsl(working::shader_source(self.working, &wgsl)),
                });
                let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(id),
                    layout: Some(&self.pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: working::texture_format(self.working),
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                });
                if let Some(e) = pollster::block_on(scope.pop()) {
                    return Err(format!("input color space `{id}` shader failed: {e}"));
                }
                guard.insert(id.to_owned(), pipeline.clone());
                pipeline
            }
        };

        let out = pool.take(
            device,
            "input color picture",
            size,
            working::texture_format(self.working),
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("input color bind"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(source.level(0)),
            }],
        });
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("input color"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rpass.set_pipeline(&pipeline);
        rpass.set_bind_group(0, &group, &[]);
        rpass.draw(0..3, 0..1);
        Ok(Picture::from_pooled(out).with_has_alpha_opt(source.has_alpha()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    struct CustomGammaDouble;
    impl InputColorSpace for CustomGammaDouble {
        fn id(&self) -> &'static str {
            "custom-test-gain"
        }
        fn display_name(&self) -> &'static str {
            "Custom Test"
        }
        fn wgsl_transform_fn(&self) -> &'static str {
            "fn transformInput(c: vec3f) -> vec3f { return c * 0.5 + vec3f(0.1, 0.2, 0.05); }"
        }
        fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
            [rgb[0] * 0.5 + 0.1, rgb[1] * 0.5 + 0.2, rgb[2] * 0.5 + 0.05]
        }
    }

    fn f32_to_f16_word(v: f32) -> u16 {
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        if exp <= 0 {
            return sign;
        }
        if exp >= 31 {
            return sign | 0x7c00;
        }
        sign | ((exp as u16) << 10) | (((bits >> 13) & 0x3ff) as u16)
    }

    fn f16_to_f32(lo: u8, hi: u8) -> f32 {
        let h = u16::from_le_bytes([lo, hi]);
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = ((h >> 10) & 0x1f) as i32;
        let frac = f32::from(h & 0x3ff);
        sign * match exp {
            0 => frac * 2f32.powi(-24),
            31 => f32::INFINITY,
            _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    #[test]
    fn defaults_and_custom_registered_space_match_cpu_reference_on_gpu() {
        let registry = ColorSpaceRegistry::with_defaults();
        registry.register(Arc::new(CustomGammaDouble));
        assert!(registry.get("rec709").is_some());
        assert!(registry.get("srgb").is_some());
        assert!(registry.get("rec2020-hlg").is_some());
        assert!(registry.get("rec2020-pq").is_some());
        assert!(registry.get("custom-test-gain").is_some());

        let gpu = Gpu::new(true).expect("GPU");
        let pool = TexturePool::default();
        let pass = InputColorPass::new(&gpu.device, WorkingFormat::Float16);
        let comp = crate::compositing::Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );

        let sample_rgb = [0.4f32, 0.6f32, 0.3f32];
        let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ic src"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut raw = vec![0u8; 256 * 4];
        for y in 0..4 {
            for x in 0..4 {
                let off = y * 256 + x * 8;
                let vals = [sample_rgb[0], sample_rgb[1], sample_rgb[2], 0.85];
                for (c, v) in vals.iter().enumerate() {
                    raw[off + c * 2..off + c * 2 + 2]
                        .copy_from_slice(&f32_to_f16_word(*v).to_le_bytes());
                }
            }
        }
        gpu.queue.write_texture(
            src_tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(4),
            },
            src_tex.size(),
        );
        let src_pic = Picture::from_view(src_tex.create_view(&Default::default()));

        let f16_quant = |v: f32| -> f64 {
            let b = f32_to_f16_word(v).to_le_bytes();
            f16_to_f32(b[0], b[1]) as f64
        };
        let quantized_in = [
            f16_quant(sample_rgb[0]),
            f16_quant(sample_rgb[1]),
            f16_quant(sample_rgb[2]),
        ];

        for id in [
            "rec709",
            "srgb",
            "rec2020-hlg",
            "rec2020-pq",
            "custom-test-gain",
        ] {
            let space = registry.get(id).unwrap();
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let out_pic = pass
                .apply(
                    &gpu.device,
                    &mut enc,
                    &pool,
                    &src_pic,
                    (4, 4),
                    space.as_ref(),
                )
                .unwrap();
            let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ic out"),
                size: wgpu::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let placement = crate::compositing::LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, 4.0, 4.0],
                viewport: [0.0, 0.0, 4.0, 4.0],
                opacity: 1.0,
                blend_mode: 0,
                rounded: None,
                mip_level: 0,
                feather: [0.0; 4],
                masks: Default::default(),
            };
            comp.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, &out_pic)]);
            let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ic read"),
                size: 256 * 4,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            enc.copy_texture_to_buffer(
                out_tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(4),
                    },
                },
                out_tex.size(),
            );
            gpu.queue.submit([enc.finish()]);
            let slice = readback.slice(..);
            slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let got = [
                f16_to_f32(mapped[0], mapped[1]) as f64,
                f16_to_f32(mapped[2], mapped[3]) as f64,
                f16_to_f32(mapped[4], mapped[5]) as f64,
            ];
            let expected = space.cpu_reference(quantized_in);
            for c in 0..3 {
                assert!(
                    (got[c] - expected[c]).abs() < 0.002,
                    "{id} channel {c}: got {}, expected {}",
                    got[c],
                    expected[c]
                );
            }
        }
    }

    struct SceneLinearUnclampedSpace;
    impl InputColorSpace for SceneLinearUnclampedSpace {
        fn id(&self) -> &'static str {
            "test-scene-linear"
        }
        fn display_name(&self) -> &'static str {
            "Test Scene Linear"
        }
        fn wgsl_transform_fn(&self) -> &'static str {
            "fn transformInput(c: vec3f) -> vec3f { return c * 2.5; }"
        }
        fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
            rgb.map(|v| v * 2.5)
        }
        fn target(&self) -> InputTarget {
            InputTarget::SceneLinear
        }
        fn ocio_space(&self) -> Option<&'static str> {
            Some("D-Log D-Gamut")
        }
    }

    #[test]
    fn input_color_space_contract_declares_ocio_spaces_and_scene_linear_preserves_super_whites() {
        let reg = ColorSpaceRegistry::with_defaults();
        assert_eq!(
            reg.get("rec2020-pq").unwrap().ocio_space(),
            Some("Rec.2100-PQ - Display")
        );
        assert_eq!(
            reg.get("rec2020-hlg").unwrap().ocio_space(),
            Some("Rec.2100-HLG - Display")
        );
        assert_eq!(
            reg.get("srgb").unwrap().ocio_space(),
            Some("sRGB - Display")
        );
        assert_eq!(reg.get("rec709").unwrap().ocio_space(), None);

        let linear = SceneLinearUnclampedSpace;
        assert_eq!(linear.target(), InputTarget::SceneLinear);
        assert_eq!(linear.ocio_space(), Some("D-Log D-Gamut"));

        let gpu = Gpu::new(true).expect("GPU");
        let working = crate::working::resolve(&gpu.device, WorkingFormat::Float32).0;
        let fmt = crate::working::texture_format(working);
        let pool = TexturePool::default();
        let pass = InputColorPass::new(&gpu.device, working);
        let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sl src"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bpp = if working == WorkingFormat::Float32 {
            16
        } else {
            8
        };
        let mut raw = vec![0u8; 256 * 2];
        for y in 0..2 {
            for x in 0..2 {
                let off = y * 256 + x * bpp;
                let px = [0.8f32, 0.5, 1.0, 1.0];
                if working == WorkingFormat::Float32 {
                    for (c, v) in px.iter().enumerate() {
                        raw[off + c * 4..off + c * 4 + 4].copy_from_slice(&v.to_le_bytes());
                    }
                } else {
                    for (c, v) in px.iter().enumerate() {
                        raw[off + c * 2..off + c * 2 + 2]
                            .copy_from_slice(&f32_to_f16_word(*v).to_le_bytes());
                    }
                }
            }
        }
        gpu.queue.write_texture(
            src_tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(2),
            },
            src_tex.size(),
        );
        let src_pic = Picture::from_view(src_tex.create_view(&Default::default()));
        let comp = crate::compositing::Compositor::new(&gpu.device, fmt, working);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out_pic = pass
            .apply(&gpu.device, &mut enc, &pool, &src_pic, (2, 2), &linear)
            .unwrap();
        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sl out"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let placement = crate::compositing::LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, 2.0, 2.0],
            viewport: [0.0, 0.0, 2.0, 2.0],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        comp.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, &out_pic)]);
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sl read"),
            size: 256 * 2,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            out_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(2),
                },
            },
            out_tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let r = if working == WorkingFormat::Float32 {
            f32::from_le_bytes(mapped[0..4].try_into().unwrap())
        } else {
            f16_to_f32(mapped[0], mapped[1])
        };
        assert!(
            (r - 2.0).abs() < 0.01,
            "scene-linear super-white 0.8 * 2.5 = 2.0 must survive unclipped, got {r}"
        );
    }

    #[test]
    fn skips_declared_hdr_transform_on_already_tagged_hdr_streams() {
        use editor_types::Transfer;

        assert!(should_skip_declared_hdr("rec2020-pq", Some(Transfer::Pq)));
        assert!(should_skip_declared_hdr("rec2020-hlg", Some(Transfer::Hlg)));
        assert!(!should_skip_declared_hdr("rec2020-pq", Some(Transfer::Hlg)));
        assert!(!should_skip_declared_hdr(
            "rec2020-pq",
            Some(Transfer::Bt709)
        ));
        assert!(!should_skip_declared_hdr("rec2020-pq", None));
        assert!(!should_skip_declared_hdr("srgb", Some(Transfer::Pq)));

        // End-to-end GPU check: a PQ-tagged picture passed through `rec2020-pq` is returned
        // untouched (no double tone-map), while an untagged picture is tone-mapped.
        let reg = ColorSpaceRegistry::with_defaults();
        let pq_space = reg.get("rec2020-pq").unwrap();
        let hlg_space = reg.get("rec2020-hlg").unwrap();
        let gpu = Gpu::new(true).expect("GPU");
        let pool = TexturePool::default();
        let pass = InputColorPass::new(&gpu.device, WorkingFormat::Float16);
        let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hdr tag src"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let tagged_pq = Picture::from_view(src_tex.create_view(&Default::default()))
            .with_stream_transfer(Transfer::Pq);
        let tagged_hlg = Picture::from_view(src_tex.create_view(&Default::default()))
            .with_stream_transfer(Transfer::Hlg);
        let untagged = Picture::from_view(src_tex.create_view(&Default::default()));

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let skipped_pq = pass
            .apply(
                &gpu.device,
                &mut enc,
                &pool,
                &tagged_pq,
                (2, 2),
                pq_space.as_ref(),
            )
            .unwrap();
        // Skipped pass returns the original picture without allocating a new pooled texture.
        assert!(skipped_pq.texture().is_none());
        let skipped_hlg = pass
            .apply(
                &gpu.device,
                &mut enc,
                &pool,
                &tagged_hlg,
                (2, 2),
                hlg_space.as_ref(),
            )
            .unwrap();
        assert!(skipped_hlg.texture().is_none());
        let applied_untagged = pass
            .apply(
                &gpu.device,
                &mut enc,
                &pool,
                &untagged,
                (2, 2),
                pq_space.as_ref(),
            )
            .unwrap();
        assert!(applied_untagged.texture().is_some());
    }
}
