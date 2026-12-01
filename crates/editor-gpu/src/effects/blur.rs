//! The vector motion blur (design 9.2, section 5), ported from 0.1.11's
//! `studio/src/studio/motion-blur/vector-stage.ts`: the same WGSL (copied unchanged into `wgsl/`), the same passes,
//! bindings and uniform words. One source frame of an output frame's plan is blurred along each pixel's motion over
//! the shutter time it stands for and added into the output frame with its weight. The pipeline calls [`VectorBlur::pass`]
//! once per sample of the plan, in order, with the gather's [`GatherStep`]s:
//!
//! - `Only`: the plan has one sample; the blurred frame is encoded straight into the output, and a pixel with no
//!   motion is passed through bit for bit;
//! - `First`: the weighted blurred frame into the accumulator;
//! - `Middle`: added to the accumulator (an additive blend);
//! - `Last`: added to the accumulator it reads, and encoded into the output.
//!
//! Each pass records the staged picture to linear light, the velocity from the gaps' flows (at the flow's size), the
//! tile maxima and the blur. The CPU twin of 0.1.11 is the oracle (`v2/gates/b1-vector-blur`).

use crate::effects::flow::{FlowSize, GapFlow};
use std::cell::OnceCell;
use wgpu::util::DeviceExt;

/// The tiles of the reconstruction's foreground term are about this many frame pixels on a side (design 9.2, 5.2).
const TILE_FRAME_PIXELS: f64 = 48.0;
/// The longest half-length of a pixel's blur, in frame pixels.
pub const MAX_BLUR_RADIUS: f32 = 96.0;
/// The blur takes one tap per this many frame pixels of its length.
pub const TAP_SPACING: f32 = 1.0;
/// The most taps one pixel's blur (and its foreground search, each side) takes.
pub const MAX_TAPS: f32 = 96.0;
/// The round trip's tolerance in frame pixels: a side whose flow there and back misses by this much weighs e^-1.
pub const CONSISTENCY_SIGMA: f32 = 2.0;
const VELOCITY_UNIFORM_BYTES: u64 = 32;
const TILE_UNIFORM_BYTES: u64 = 32;
const BLUR_UNIFORM_BYTES: u64 = 64;

const LINEAR_WGSL: &str = include_str!("wgsl/blur_linear.wgsl");
const VELOCITY_WGSL: &str = include_str!("wgsl/blur_velocity.wgsl");
const TILEMAX_WGSL: &str = include_str!("wgsl/blur_tilemax.wgsl");
const NEIGHBOR_WGSL: &str = include_str!("wgsl/blur_neighbor.wgsl");
const BLUR_WGSL: &str = include_str!("wgsl/blur_gather.wgsl");

/// Where a sample's pass goes in the gather of an output frame (see the module's header).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatherStep {
    Only,
    First,
    Middle,
    Last,
}

/// The flows of one gap, in pixels of the flow's size: from the optical flow's [`GapFlow`].
#[derive(Clone, Copy)]
pub struct FlowPair<'a> {
    pub forward: &'a wgpu::Buffer,
    pub backward: &'a wgpu::Buffer,
}

impl<'a> From<&'a GapFlow> for FlowPair<'a> {
    fn from(gap: &'a GapFlow) -> Self {
        Self {
            forward: &gap.forward,
            backward: &gap.backward,
        }
    }
}

/// One sample of a plan.
pub struct VectorSample<'a> {
    /// The staged picture: an `rgba16float` texture of the stage's size, code values.
    pub picture: &'a wgpu::Texture,
    /// The gap from the frame before to this one; absent at the file's first frame.
    pub before: Option<FlowPair<'a>>,
    /// The gap from this frame to the next; absent at the file's last frame.
    pub after: Option<FlowPair<'a>>,
    /// The shutter time it stands for, in source frames (> 0).
    pub extent: f32,
    /// Its share of the output frame, in (0, 1].
    pub weight: f32,
}

/// The tile side in flow pixels: about 48 frame pixels, at least one flow pixel.
pub fn tile_side_for(frame: FlowSize, flow: FlowSize) -> u32 {
    let side = (TILE_FRAME_PIXELS / (frame.width as f64 / flow.width as f64)).round();
    (side as u32).max(1)
}

/// The format the sum is held in between passes: `rgba32float` where the device blends it, else `rgba16float`.
pub fn accumulator_format_for(device: &wgpu::Device) -> wgpu::TextureFormat {
    if device
        .features()
        .contains(wgpu::Features::FLOAT32_BLENDABLE)
    {
        wgpu::TextureFormat::Rgba32Float
    } else {
        wgpu::TextureFormat::Rgba16Float
    }
}

fn words_bytes(u: &[u32], f: &[f32]) -> Vec<u8> {
    u.iter()
        .flat_map(|w| w.to_le_bytes())
        .chain(f.iter().flat_map(|w| w.to_le_bytes()))
        .collect()
}

pub struct VectorBlur {
    pub size: FlowSize,
    pub flow_size: FlowSize,
    pub accumulator_format: wgpu::TextureFormat,
    tiles_wide: u32,
    tiles_high: u32,
    side: u32,
    linear_layout: wgpu::BindGroupLayout,
    linear: wgpu::RenderPipeline,
    velocity: wgpu::ComputePipeline,
    tilemax: wgpu::ComputePipeline,
    neighbor: wgpu::ComputePipeline,
    blur_layout: wgpu::BindGroupLayout,
    only: wgpu::RenderPipeline,
    first: wgpu::RenderPipeline,
    middle: wgpu::RenderPipeline,
    last: wgpu::RenderPipeline,
    light_view: wgpu::TextureView,
    velocity_texture: wgpu::Texture,
    velocity_view: wgpu::TextureView,
    neighbors_view: wgpu::TextureView,
    accumulator: OnceCell<wgpu::TextureView>,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    tilemax_group: wgpu::BindGroup,
    neighbor_group: wgpu::BindGroup,
}

impl VectorBlur {
    /// The blur for staged frames of `size`, drawing in `format` (the pipeline's `rgba16float`), whose gaps are measured
    /// at `flow_size` (`OpticalFlow::flow_size`).
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: FlowSize,
        flow_size: FlowSize,
    ) -> Self {
        assert!(
            size.width >= 1 && size.height >= 1 && flow_size.width >= 1 && flow_size.height >= 1,
            "vector blur: sizes must be whole pixels"
        );
        let accumulator_format = accumulator_format_for(device);
        let texture_entry = |binding, filterable: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let linear_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vector-blur-linear-layout"),
            entries: &[texture_entry(0, false)],
        });
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vector-blur-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(BLUR_UNIFORM_BYTES),
                    },
                    count: None,
                },
                texture_entry(1, false),
                texture_entry(2, true),
                texture_entry(3, true),
                texture_entry(4, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(6, false),
            ],
        });
        let linear_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vector-blur-linear"),
            source: wgpu::ShaderSource::Wgsl(LINEAR_WGSL.into()),
        });
        let blur_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vector-blur"),
            source: wgpu::ShaderSource::Wgsl(BLUR_WGSL.into()),
        });
        let render = |label: &str,
                      layout: &wgpu::BindGroupLayout,
                      module: &wgpu::ShaderModule,
                      entry: &str,
                      target: wgpu::TextureFormat,
                      blend: Option<wgpu::BlendState>| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vertexMain"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let compute = |label: &str, code: &str| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(code.into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let linear = render(
            "vector-blur-linear",
            &linear_layout,
            &linear_module,
            "fragmentMain",
            wgpu::TextureFormat::Rgba16Float,
            None,
        );
        let velocity = compute("vector-blur-velocity", VELOCITY_WGSL);
        let tilemax = compute("vector-blur-tilemax", TILEMAX_WGSL);
        let neighbor = compute("vector-blur-neighbor", NEIGHBOR_WGSL);
        let only = render(
            "vector-blur-only",
            &blur_layout,
            &blur_module,
            "onlyMain",
            format,
            None,
        );
        let first = render(
            "vector-blur-first",
            &blur_layout,
            &blur_module,
            "sumMain",
            accumulator_format,
            None,
        );
        let middle = render(
            "vector-blur-middle",
            &blur_layout,
            &blur_module,
            "sumMain",
            accumulator_format,
            Some(wgpu::BlendState {
                color: add,
                alpha: add,
            }),
        );
        let last = render(
            "vector-blur-last",
            &blur_layout,
            &blur_module,
            "lastMain",
            format,
            None,
        );

        let side = tile_side_for(size, flow_size);
        let tiles_wide = flow_size.width.div_ceil(side);
        let tiles_high = flow_size.height.div_ceil(side);
        let rx = size.width as f32 / flow_size.width as f32;
        let ry = size.height as f32 / flow_size.height as f32;
        let texture =
            |label: &str, s: FlowSize, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: s.width,
                        height: s.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            };
        use wgpu::TextureUsages as U;
        let light = texture(
            "vector-blur-light",
            size,
            wgpu::TextureFormat::Rgba16Float,
            U::TEXTURE_BINDING | U::RENDER_ATTACHMENT | U::COPY_SRC,
        );
        let velocity_texture = texture(
            "vector-blur-velocity",
            flow_size,
            wgpu::TextureFormat::Rgba16Float,
            U::TEXTURE_BINDING | U::STORAGE_BINDING | U::COPY_SRC,
        );
        let tile_size = FlowSize {
            width: tiles_wide,
            height: tiles_high,
        };
        let tiles = texture(
            "vector-blur-tiles",
            tile_size,
            wgpu::TextureFormat::Rgba16Float,
            U::TEXTURE_BINDING | U::STORAGE_BINDING,
        );
        let neighbors = texture(
            "vector-blur-neighbors",
            tile_size,
            wgpu::TextureFormat::Rgba16Float,
            U::TEXTURE_BINDING | U::STORAGE_BINDING | U::COPY_SRC,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vector-blur-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        // The fixed uniforms: the three velocity modes and the tiles' share one buffer at 256-byte offsets.
        let mut fixed = vec![0u8; 4 * 256];
        for mode in 0..3u32 {
            let b = words_bytes(
                &[flow_size.width, flow_size.height, mode, 0],
                &[rx, ry, CONSISTENCY_SIGMA, 0.0],
            );
            fixed[mode as usize * 256..mode as usize * 256 + b.len()].copy_from_slice(&b);
        }
        let b = words_bytes(
            &[
                flow_size.width,
                flow_size.height,
                side,
                tiles_wide,
                tiles_high,
                0,
                0,
                0,
            ],
            &[],
        );
        fixed[3 * 256..3 * 256 + b.len()].copy_from_slice(&b);
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vector-blur-uniforms"),
            contents: &fixed,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let tile_group = |pipeline: &wgpu::ComputePipeline,
                          input: &wgpu::TextureView,
                          out: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vector-blur-tiles"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &uniforms,
                            offset: 3 * 256,
                            size: wgpu::BufferSize::new(TILE_UNIFORM_BYTES),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(input),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(out),
                    },
                ],
            })
        };
        let velocity_view = velocity_texture.create_view(&Default::default());
        let neighbors_view = neighbors.create_view(&Default::default());
        let tilemax_group = tile_group(
            &tilemax,
            &velocity_view,
            &tiles.create_view(&Default::default()),
        );
        let neighbor_group = tile_group(
            &neighbor,
            &tiles.create_view(&Default::default()),
            &neighbors_view,
        );
        Self {
            size,
            flow_size,
            accumulator_format,
            tiles_wide,
            tiles_high,
            side,
            linear_layout,
            linear,
            velocity,
            tilemax,
            neighbor,
            blur_layout,
            only,
            first,
            middle,
            last,
            light_view: light.create_view(&Default::default()),
            velocity_texture,
            velocity_view,
            neighbors_view,
            accumulator: OnceCell::new(),
            sampler,
            uniforms,
            tilemax_group,
            neighbor_group,
        }
    }

    /// The velocity texture of the last pass that had a gap (F.xy, B.xy in frame pixels per source frame), for checks.
    pub fn velocity_texture(&self) -> &wgpu::Texture {
        &self.velocity_texture
    }

    fn accumulator_view(&self, device: &wgpu::Device) -> &wgpu::TextureView {
        self.accumulator.get_or_init(|| {
            use wgpu::TextureUsages as U;
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("vector-blur-accumulator"),
                    size: wgpu::Extent3d {
                        width: self.size.width,
                        height: self.size.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.accumulator_format,
                    usage: U::TEXTURE_BINDING | U::RENDER_ATTACHMENT | U::COPY_SRC | U::COPY_DST,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        })
    }

    /// Records one sample. `output` (this size, the pipeline's format) is needed by the steps that encode, `Only` and
    /// `Last`. A sample with neither gap (a one-frame file) is drawn unblurred.
    pub fn pass(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sample: &VectorSample,
        step: GatherStep,
        output: Option<&wgpu::TextureView>,
    ) -> Result<(), String> {
        if !sample.extent.is_finite() || sample.extent <= 0.0 {
            return Err(format!(
                "vector blur: a sample's extent must be a number > 0, got {}",
                sample.extent
            ));
        }
        if !sample.weight.is_finite() || sample.weight <= 0.0 || sample.weight > 1.0 {
            return Err(format!(
                "vector blur: a sample's weight must be in (0, 1], got {}",
                sample.weight
            ));
        }
        let encodes = matches!(step, GatherStep::Only | GatherStep::Last);
        if encodes && output.is_none() {
            return Err(format!("vector blur: a {step:?} pass needs an output"));
        }
        if (sample.picture.width(), sample.picture.height()) != (self.size.width, self.size.height)
        {
            return Err(format!(
                "vector blur: the picture is {}x{}, the blur was made for {}x{}",
                sample.picture.width(),
                sample.picture.height(),
                self.size.width,
                self.size.height
            ));
        }
        let picture_view = sample.picture.create_view(&Default::default());
        self.record_linear(device, encoder, &picture_view);
        let before = sample.before.or(sample.after);
        let after = sample.after.or(sample.before);
        let moving = match (before, after) {
            (Some(b), Some(a)) => {
                let mode = match (sample.before.is_some(), sample.after.is_some()) {
                    (true, true) => 0,
                    (false, true) => 1,
                    _ => 2,
                };
                self.record_velocity(device, encoder, b, a, mode);
                true
            }
            _ => false,
        };
        let target = if encodes {
            output.unwrap()
        } else {
            self.accumulator_view(device)
        };
        let half = if moving { sample.extent / 2.0 } else { 0.0 };
        let words = words_bytes(
            &[
                self.size.width,
                self.size.height,
                self.flow_size.width,
                self.flow_size.height,
                self.tiles_wide,
                self.tiles_high,
                self.side,
                0,
            ],
            &[
                self.size.width as f32 / self.flow_size.width as f32,
                self.size.height as f32 / self.flow_size.height as f32,
                half,
                MAX_BLUR_RADIUS,
                TAP_SPACING,
                MAX_TAPS,
                sample.weight,
                0.0,
            ],
        );
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vector-blur"),
            contents: &words,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        // The accumulator is read only by the last pass; it cannot be bound while it is the pass's target.
        let sum_view = if step == GatherStep::Last {
            self.accumulator_view(device)
        } else {
            &picture_view
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vector-blur"),
            layout: &self.blur_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&picture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.light_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.velocity_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&self.neighbors_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(sum_view),
                },
            ],
        });
        let pipeline = match step {
            GatherStep::Only => &self.only,
            GatherStep::First => &self.first,
            GatherStep::Middle => &self.middle,
            GatherStep::Last => &self.last,
        };
        let load = if step == GatherStep::Middle {
            wgpu::LoadOp::Load
        } else {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("vector-blur"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    /// The staged picture to linear light, into `light`.
    fn record_linear(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        picture: &wgpu::TextureView,
    ) {
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vector-blur-linear"),
            layout: &self.linear_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(picture),
            }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("vector-blur-linear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.light_view,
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
        pass.set_pipeline(&self.linear);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The velocity from the gaps (mode 0 both, 1 the gap after only, 2 the gap before only), then the tiles.
    fn record_velocity(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        before: FlowPair,
        after: FlowPair,
        mode: u64,
    ) {
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vector-blur-velocity"),
            layout: &self.velocity.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.uniforms,
                        offset: mode * 256,
                        size: wgpu::BufferSize::new(VELOCITY_UNIFORM_BYTES),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: before.forward.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: before.backward.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: after.forward.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: after.backward.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&self.velocity_view),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("vector-blur-velocity"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.velocity);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(
            self.flow_size.width.div_ceil(16),
            self.flow_size.height.div_ceil(16),
            1,
        );
        pass.set_pipeline(&self.tilemax);
        pass.set_bind_group(0, &self.tilemax_group, &[]);
        pass.dispatch_workgroups(self.tiles_wide.div_ceil(8), self.tiles_high.div_ceil(8), 1);
        pass.set_pipeline(&self.neighbor);
        pass.set_bind_group(0, &self.neighbor_group, &[]);
        pass.dispatch_workgroups(self.tiles_wide.div_ceil(8), self.tiles_high.div_ceil(8), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_follow_0_1_11() {
        let frame = FlowSize {
            width: 3840,
            height: 2880,
        };
        assert_eq!(
            tile_side_for(
                frame,
                FlowSize {
                    width: 960,
                    height: 720
                }
            ),
            12
        );
        assert_eq!(
            tile_side_for(
                FlowSize {
                    width: 256,
                    height: 160
                },
                FlowSize {
                    width: 128,
                    height: 80
                }
            ),
            24
        );
    }
}
