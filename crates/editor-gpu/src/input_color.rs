//! Extensible input color-space transform registry (`ColorSpaceRegistry`, Wave 7C).
//!
//! Converts camera/stream log or HDR input encodings (`rec709`, `srgb`, `rec2020-hlg`, `rec2020-pq`,
//! plus vertical-registered transforms such as DJI D-Log/D-Log M in M11) into the engine's
//! `Rgba16Float` display-referred working space before creative LUT looks and effect chains run.

use crate::compositing::Picture;
use crate::pool::TexturePool;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, RwLock};

/// A single input color transform pluggable into [`ColorSpaceRegistry`].
pub trait InputColorSpace: Send + Sync {
    /// Wire identifier stored in `VideoItem.inputColor` (e.g. `"rec709"`, `"dlog-m"`).
    fn id(&self) -> &'static str;

    /// Human-readable name for UI menus.
    fn display_name(&self) -> &'static str;

    /// WGSL function body implementing `fn transformInput(c: vec3f) -> vec3f { ... }`.
    fn wgsl_transform_fn(&self) -> &'static str;

    /// CPU f64 reference transform for verification against GPU `Rgba16Float` output.
    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3];
}

struct Rec709Space;
struct SrgbSpace;
struct Rec2020HlgSpace;
struct Rec2020PqSpace;

#[inline]
fn bt709_oetf(l: f64) -> f64 {
    let v = l.max(0.0);
    if v < 0.018 {
        4.5 * v
    } else {
        1.099 * v.powf(0.45) - 0.099
    }
}

#[inline]
fn bt2020_to_bt709(rgb: [f64; 3]) -> [f64; 3] {
    [
        (1.6604910 * rgb[0] - 0.5876411 * rgb[1] - 0.0728499 * rgb[2]).max(0.0),
        (-0.1245505 * rgb[0] + 1.1328999 * rgb[1] - 0.0083494 * rgb[2]).max(0.0),
        (-0.0181508 * rgb[0] - 0.1005789 * rgb[1] + 1.1187297 * rgb[2]).max(0.0),
    ]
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
}

impl InputColorSpace for Rec2020HlgSpace {
    fn id(&self) -> &'static str {
        "rec2020-hlg"
    }

    fn display_name(&self) -> &'static str {
        "Rec. 2020 HLG"
    }

    fn wgsl_transform_fn(&self) -> &'static str {
        r#"
fn hlgInv(e: f32) -> f32 {
  let x = clamp(e, 0.0, 1.0);
  if (x <= 0.5) { return (x * x) / 3.0; }
  return (exp((x - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;
}
fn linearTo709(v: f32) -> f32 {
  let x = max(v, 0.0);
  if (x < 0.018) { return 4.5 * x; }
  return 1.099 * pow(x, 0.45) - 0.099;
}
fn transformInput(c: vec3f) -> vec3f {
  let lin2020 = vec3f(hlgInv(c.r), hlgInv(c.g), hlgInv(c.b));
  let m0 = dot(lin2020, vec3f(1.6604910, -0.5876411, -0.0728499));
  let m1 = dot(lin2020, vec3f(-0.1245505, 1.1328999, -0.0083494));
  let m2 = dot(lin2020, vec3f(-0.0181508, -0.1005789, 1.1187297));
  return vec3f(linearTo709(m0), linearTo709(m1), linearTo709(m2));
}
"#
    }

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
        let lin2020 = rgb.map(|e| {
            let x = e.clamp(0.0, 1.0);
            if x <= 0.5 {
                (x * x) / 3.0
            } else {
                (((x - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.0
            }
        });
        bt2020_to_bt709(lin2020).map(bt709_oetf)
    }
}

impl InputColorSpace for Rec2020PqSpace {
    fn id(&self) -> &'static str {
        "rec2020-pq"
    }

    fn display_name(&self) -> &'static str {
        "Rec. 2020 PQ"
    }

    fn wgsl_transform_fn(&self) -> &'static str {
        r#"
fn pqToLinear100(e: f32) -> f32 {
  let x = clamp(e, 0.0, 1.0);
  let m1 = 0.1593017578125;
  let m2 = 78.84375;
  let c1 = 0.8359375;
  let c2 = 18.8515625;
  let c3 = 18.6875;
  let p = pow(x, 1.0 / m2);
  let num = max(p - c1, 0.0);
  let den = max(c2 - c3 * p, 1.0e-5);
  let nits100 = pow(num / den, 1.0 / m1) * 100.0;
  return nits100 / (1.0 + nits100 * 0.1);
}
fn linearTo709(v: f32) -> f32 {
  let x = max(v, 0.0);
  if (x < 0.018) { return 4.5 * x; }
  return 1.099 * pow(x, 0.45) - 0.099;
}
fn transformInput(c: vec3f) -> vec3f {
  let lin2020 = vec3f(pqToLinear100(c.r), pqToLinear100(c.g), pqToLinear100(c.b));
  let m0 = dot(lin2020, vec3f(1.6604910, -0.5876411, -0.0728499));
  let m1 = dot(lin2020, vec3f(-0.1245505, 1.1328999, -0.0083494));
  let m2 = dot(lin2020, vec3f(-0.0181508, -0.1005789, 1.1187297));
  return vec3f(linearTo709(m0), linearTo709(m1), linearTo709(m2));
}
"#
    }

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
        let lin2020 = rgb.map(|e| {
            let x = e.clamp(0.0, 1.0);
            let m1 = 0.1593017578125;
            let m2 = 78.84375;
            let c1 = 0.8359375;
            let c2 = 18.8515625;
            let c3 = 18.6875;
            let p = x.powf(1.0 / m2);
            let num = (p - c1).max(0.0);
            let den = (c2 - c3 * p).max(1.0e-5);
            let nits100 = (num / den).powf(1.0 / m1) * 100.0;
            nits100 / (1.0 + nits100 * 0.1)
        });
        bt2020_to_bt709(lin2020).map(bt709_oetf)
    }
}

/// Thread-safe registry of input color transforms. Verticals register proprietary or camera-specific
/// transforms (such as DJI D-Log/D-Log M) here at startup without modifying `video-editor/`.
pub struct ColorSpaceRegistry {
    spaces: RwLock<BTreeMap<String, Arc<dyn InputColorSpace>>>,
}

impl ColorSpaceRegistry {
    pub fn empty() -> Self {
        Self {
            spaces: RwLock::new(BTreeMap::new()),
        }
    }

    /// Registry pre-populated with MIT built-in standards (`rec709`, `srgb`, `rec2020-hlg`, `rec2020-pq`).
    pub fn with_defaults() -> Self {
        let reg = Self::empty();
        reg.register(Arc::new(Rec709Space));
        reg.register(Arc::new(SrgbSpace));
        reg.register(Arc::new(Rec2020HlgSpace));
        reg.register(Arc::new(Rec2020PqSpace));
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

/// Lazily compiles and runs input color transform pipelines into pooled `Rgba16Float` pictures.
pub struct InputColorPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: Mutex<HashMap<String, wgpu::RenderPipeline>>,
}

impl InputColorPass {
    pub fn new(device: &wgpu::Device) -> Self {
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
                    source: wgpu::ShaderSource::Wgsl(wgsl.into()),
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
                            format: wgpu::TextureFormat::Rgba16Float,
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
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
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
        Ok(Picture::from_pooled(out))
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
        let pass = InputColorPass::new(&gpu.device);
        let comp =
            crate::compositing::Compositor::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);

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
}
