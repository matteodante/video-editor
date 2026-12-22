use crate::effects::flow::{FlowSize, GapFlow};
use crate::working::{self, WorkingFormat};
use std::cell::{Cell, OnceCell};
use wgpu::util::DeviceExt;

const TILE_FRAME_PIXELS: f64 = 48.0;
pub const MAX_BLUR_RADIUS: f32 = 96.0;
pub const TAP_SPACING: f32 = 1.0;
pub const MAX_TAPS: f32 = 128.0;
pub const CONSISTENCY_SIGMA: f32 = 2.0;
pub const VELOCITY_UNIFORM_BYTES: u64 = 32;
const TILE_UNIFORM_BYTES: u64 = 32;
pub const BLUR_UNIFORM_BYTES: u64 = 64;

const LINEAR_WGSL: &str = include_str!("wgsl/blur_linear.wgsl");
pub const VELOCITY_WGSL: &str = include_str!("wgsl/blur_velocity.wgsl");
const TILEMAX_WGSL: &str = include_str!("wgsl/blur_tilemax.wgsl");
const NEIGHBOR_WGSL: &str = include_str!("wgsl/blur_neighbor.wgsl");
pub const BLUR_WGSL: &str = include_str!("wgsl/blur_gather.wgsl");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatherStep {
    Only,
    First,
    Middle,
    Last,
}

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

pub struct VectorSample<'a> {
    pub picture: &'a wgpu::Texture,
    pub before: Option<FlowPair<'a>>,
    pub after: Option<FlowPair<'a>>,
    pub extent: f32,
    pub weight: f32,
}

pub fn tile_side_for(frame: FlowSize, flow: FlowSize) -> u32 {
    let side = (TILE_FRAME_PIXELS / (frame.width as f64 / flow.width as f64)).round();
    (side as u32).max(1)
}

/// The format the gather passes sum their samples in. A `Float16` project sums in `Rgba32Float` where the device
/// blends it and in `Rgba16Float` otherwise; a `Float32` project always sums in `Rgba32Float`, in the shader where
/// the device does not blend it.
pub fn accumulator_format_for(
    device: &wgpu::Device,
    working: WorkingFormat,
) -> wgpu::TextureFormat {
    if working == WorkingFormat::Float32
        || device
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
    /// Whether the middle passes add to the sum in the shader (reading one accumulator, writing the other) because
    /// the device does not blend the accumulator's format.
    shader_sum: bool,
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
    accumulators: [OnceCell<wgpu::TextureView>; 2],
    sum_in: Cell<usize>,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    tilemax_group: wgpu::BindGroup,
    neighbor_group: wgpu::BindGroup,
}

impl VectorBlur {
    /// Blurs pictures of the `working` format into pictures of that format.
    pub fn new(
        device: &wgpu::Device,
        working: WorkingFormat,
        size: FlowSize,
        flow_size: FlowSize,
    ) -> Self {
        assert!(
            size.width >= 1 && size.height >= 1 && flow_size.width >= 1 && flow_size.height >= 1,
            "vector blur: sizes must be whole pixels"
        );
        let accumulator_format = accumulator_format_for(device, working);
        let shader_sum = !working::blends(device, accumulator_format);
        let format = working::texture_format(working);
        let light_format = format;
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
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, LINEAR_WGSL)),
        });
        let blur_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vector-blur"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, BLUR_WGSL)),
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
            light_format,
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
        let middle = if shader_sum {
            render(
                "vector-blur-middle",
                &blur_layout,
                &blur_module,
                "addMain",
                accumulator_format,
                None,
            )
        } else {
            render(
                "vector-blur-middle",
                &blur_layout,
                &blur_module,
                "sumMain",
                accumulator_format,
                Some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
            )
        };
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
            light_format,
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
            shader_sum,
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
            accumulators: [OnceCell::new(), OnceCell::new()],
            sum_in: Cell::new(0),
            sampler,
            uniforms,
            tilemax_group,
            neighbor_group,
        }
    }

    pub fn velocity_texture(&self) -> &wgpu::Texture {
        &self.velocity_texture
    }

    fn accumulator_view(&self, device: &wgpu::Device, index: usize) -> &wgpu::TextureView {
        self.accumulators[index].get_or_init(|| {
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

    pub fn pass(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sample: &VectorSample,
        step: GatherStep,
        output: Option<&wgpu::TextureView>,
    ) -> Result<(), String> {
        self.pass_inner(device, encoder, sample, None, step, output)
    }

    pub fn pass_at_phase(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sample: &VectorSample,
        phase: f32,
        step: GatherStep,
        output: Option<&wgpu::TextureView>,
    ) -> Result<(), String> {
        self.pass_inner(
            device,
            encoder,
            sample,
            Some(phase.clamp(0.0, 1.0)),
            step,
            output,
        )
    }

    fn pass_inner(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sample: &VectorSample,
        phase: Option<f32>,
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
                if let Some(t) = phase {
                    self.record_velocity_interpolated(device, encoder, b, a, t);
                } else {
                    let mode = match (sample.before.is_some(), sample.after.is_some()) {
                        (true, true) => 0,
                        (false, true) => 1,
                        _ => 2,
                    };
                    self.record_velocity(device, encoder, b, a, mode);
                }
                true
            }
            _ => false,
        };
        // `First` starts the sum in accumulator 0. A `Middle` pass adds to it in place by blending, or, in the shader,
        // reads the accumulator that holds the sum and writes the other one. `Last` reads the one that holds it.
        let (sum_index, target_index) = match step {
            GatherStep::First => (0, 0),
            GatherStep::Middle if self.shader_sum => (self.sum_in.get(), 1 - self.sum_in.get()),
            _ => (self.sum_in.get(), self.sum_in.get()),
        };
        let target = match (encodes, output) {
            (true, Some(out)) => out,
            (false, _) => self.accumulator_view(device, target_index),
            (true, None) => return Err("vector blur: missing output view".into()),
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
        let reads_sum = step == GatherStep::Last || (step == GatherStep::Middle && self.shader_sum);
        let sum_view = if reads_sum {
            self.accumulator_view(device, sum_index)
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
        let load = if step == GatherStep::Middle && !self.shader_sum {
            wgpu::LoadOp::Load
        } else {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        };
        if !encodes {
            self.sum_in.set(target_index);
        }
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

    fn record_velocity_interpolated(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        before: FlowPair,
        after: FlowPair,
        phase: f32,
    ) {
        let rx = self.size.width as f32 / self.flow_size.width as f32;
        let ry = self.size.height as f32 / self.flow_size.height as f32;
        let words = words_bytes(
            &[self.flow_size.width, self.flow_size.height, 3, 0],
            &[rx, ry, CONSISTENCY_SIGMA, phase.clamp(0.0, 1.0)],
        );
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vector-blur-velocity-phase"),
            contents: &words,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vector-blur-velocity-phase"),
            layout: &self.velocity.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniform,
                        offset: 0,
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
            label: Some("vector-blur-velocity-phase"),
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
    use crate::device::Gpu;
    use crate::effects::flow::{FlowDetail, FlowEdges, OpticalFlow};

    fn f32_to_f16(v: f32) -> u16 {
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff) as i32;
        let mant = bits & 0x007f_ffff;
        if exp == 255 {
            return sign | 0x7c00 | if mant != 0 { 0x0200 } else { 0 };
        }
        let unb = exp - 127 + 15;
        if unb >= 31 {
            return sign | 0x7c00;
        }
        if unb <= 0 {
            if unb < -10 {
                return sign;
            }
            let m = (mant | 0x0080_0000) >> (1 - unb);
            return sign | ((m + 0x1000) >> 13) as u16;
        }
        sign | ((unb as u16) << 10) | ((mant + 0x1000) >> 13) as u16
    }

    fn f16_to_f32(lo: u8, hi: u8) -> f32 {
        let h = u16::from_le_bytes([lo, hi]);
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = i32::from((h >> 10) & 0x1f);
        let frac = f32::from(h & 0x3ff);
        if exp == 31 {
            return if frac == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            };
        }
        sign * match exp {
            0 => frac * 2f32.powi(-24),
            _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    fn upload_rgba16f(
        gpu: &Gpu,
        w: u32,
        h: u32,
        pixels: &[[f32; 4]],
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-rgba16f"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: usage | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut raw = Vec::with_capacity(pixels.len() * 8);
        for px in pixels {
            for &c in px {
                raw.extend_from_slice(&f32_to_f16(c).to_le_bytes());
            }
        }
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 8),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        tex
    }

    fn read_rgba16f(gpu: &Gpu, tex: &wgpu::Texture) -> Vec<[f32; 4]> {
        let (w, h) = (tex.width(), tex.height());
        let row_bytes = (w as usize) * 8;
        let padded = row_bytes.div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-readback"),
            size: (padded * h as usize) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(encoder.finish()));
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            let row = &data[y * padded..y * padded + row_bytes];
            for x in 0..w as usize {
                let b = &row[x * 8..x * 8 + 8];
                out.push([
                    f16_to_f32(b[0], b[1]),
                    f16_to_f32(b[2], b[3]),
                    f16_to_f32(b[4], b[5]),
                    f16_to_f32(b[6], b[7]),
                ]);
            }
        }
        drop(data);
        readback.unmap();
        out
    }

    fn lcg_noise(seed: &mut u64) -> f32 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u0 = (((*seed >> 33) as u32) as f32) / (u32::MAX as f32 * 0.5);
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u1 = (((*seed >> 33) as u32) as f32) / (u32::MAX as f32 * 0.5);
        // Zero-mean triangular noise in [-1, 1] scaled by 6/255 (~0.0235)
        (u0 + u1 - 1.0) * (6.0 / 255.0)
    }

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

    #[test]
    fn noisy_static_flat_frames_keep_velocity_near_zero() {
        let gpu = Gpu::new(true).expect("GPU with validation");
        let (w, h) = (128u32, 96u32);
        let frame_size = FlowSize {
            width: w,
            height: h,
        };
        let mut seed = 0x5EED_1234_ABCD_EF01_u64;
        let mut make_noisy = || {
            let pixels: Vec<[f32; 4]> = (0..(w * h) as usize)
                .map(|_| {
                    let v = (45.0 / 255.0 + lcg_noise(&mut seed)).clamp(0.0, 1.0);
                    [v, v, v, 1.0]
                })
                .collect();
            upload_rgba16f(
                &gpu,
                w,
                h,
                &pixels,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            )
        };
        let t0 = make_noisy();
        let t1 = make_noisy();
        let t2 = make_noisy();

        let flow = OpticalFlow::new(
            &gpu.device,
            WorkingFormat::Float16,
            frame_size,
            FlowDetail::High,
        );
        let blur = VectorBlur::new(
            &gpu.device,
            WorkingFormat::Float16,
            frame_size,
            flow.flow_size,
        );
        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("out"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());

        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let g01 = flow.measure(&gpu.device, &mut encoder, &t0, &t1);
        let g12 = flow.measure(&gpu.device, &mut encoder, &t1, &t2);
        gpu.queue.submit(Some(encoder.finish()));

        let modes: [(Option<FlowPair>, Option<FlowPair>, Option<f32>); 4] = [
            (Some(FlowPair::from(&g01)), Some(FlowPair::from(&g12)), None),
            (None, Some(FlowPair::from(&g12)), None),
            (Some(FlowPair::from(&g01)), None, None),
            (
                Some(FlowPair::from(&g01)),
                Some(FlowPair::from(&g12)),
                Some(0.5),
            ),
        ];

        for (idx, (before, after, phase)) in modes.into_iter().enumerate() {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let sample = VectorSample {
                picture: &t1,
                before,
                after,
                extent: 0.5,
                weight: 1.0,
            };
            if let Some(p) = phase {
                blur.pass_at_phase(
                    &gpu.device,
                    &mut enc,
                    &sample,
                    p,
                    GatherStep::Only,
                    Some(&out_view),
                )
                .expect("pass_at_phase");
            } else {
                blur.pass(
                    &gpu.device,
                    &mut enc,
                    &sample,
                    GatherStep::Only,
                    Some(&out_view),
                )
                .expect("pass");
            }
            gpu.queue.submit(Some(enc.finish()));
            let vel = read_rgba16f(&gpu, blur.velocity_texture());
            let mut mags: Vec<f32> = vel
                .iter()
                .map(|v| {
                    let f = (v[0] * v[0] + v[1] * v[1]).sqrt();
                    let b = (v[2] * v[2] + v[3] * v[3]).sqrt();
                    assert!(
                        f.is_finite() && b.is_finite(),
                        "mode {idx} produced non-finite velocity"
                    );
                    f.max(b)
                })
                .collect();
            let mean = mags.iter().sum::<f32>() / mags.len() as f32;
            mags.sort_by(|a, b| a.total_cmp(b));
            let p99 = mags[(mags.len() * 99) / 100];
            assert!(
                mean < 0.25 && p99 < 1.0,
                "mode {idx} noisy static velocity exceeded threshold: mean={mean:.4}, p99={p99:.4}"
            );
        }
    }

    #[test]
    fn opposing_motion_occlusion_remains_bounded_and_finite() {
        let gpu = Gpu::new(true).expect("GPU with validation");
        let (w, h) = (256u32, 192u32);
        let frame_size = FlowSize {
            width: w,
            height: h,
        };
        let draw_scene = |bar1_x: i32, bar2_x: i32| {
            let mut pixels = vec![[0.18, 0.18, 0.18, 1.0]; (w * h) as usize];
            for y in 32..160 {
                for x in bar1_x.max(0)..(bar1_x + 32).min(w as i32) {
                    let tx = (x - bar1_x) as f32 / 31.0;
                    let ty = (y - 32) as f32 / 127.0;
                    let tex = 0.72 + 0.12 * (0.6 * tx + 0.4 * ty);
                    pixels[y as usize * w as usize + x as usize] = [tex, tex, tex, 1.0];
                }
            }
            for y in 72..120 {
                for x in bar2_x.max(0)..(bar2_x + 36).min(w as i32) {
                    // Only paint bar2 where it does not overwrite bar1's occlusion side after crossing
                    if x >= bar1_x + 32 || x < bar1_x {
                        pixels[y as usize * w as usize + x as usize] = [0.65, 0.65, 0.65, 1.0];
                    }
                }
            }
            upload_rgba16f(
                &gpu,
                w,
                h,
                &pixels,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            )
        };
        let t0 = draw_scene(80, 124);
        let t1 = draw_scene(92, 108);

        let flow = OpticalFlow::new(
            &gpu.device,
            WorkingFormat::Float16,
            frame_size,
            FlowDetail::Normal,
        );
        let blur = VectorBlur::new(
            &gpu.device,
            WorkingFormat::Float16,
            frame_size,
            flow.flow_size,
        );
        let interp_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("interp"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let interp_view = interp_tex.create_view(&Default::default());
        let blur_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("blurred"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let blur_view = blur_tex.create_view(&Default::default());

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let gap = flow.measure(&gpu.device, &mut enc, &t0, &t1);
        flow.interpolate(
            &gpu.device,
            &mut enc,
            &t0,
            &t1,
            &gap,
            0.5,
            &interp_view,
            FlowEdges::Mix,
        );
        let pair = FlowPair::from(&gap);
        blur.pass_at_phase(
            &gpu.device,
            &mut enc,
            &VectorSample {
                picture: &interp_tex,
                before: Some(pair),
                after: Some(pair),
                extent: 0.5,
                weight: 1.0,
            },
            0.5,
            GatherStep::Only,
            Some(&blur_view),
        )
        .expect("blur pass_at_phase");
        gpu.queue.submit(Some(enc.finish()));

        for (label, tex) in [("interp", &interp_tex), ("blurred", &blur_tex)] {
            let px = read_rgba16f(&gpu, tex);
            for (i, p) in px.iter().enumerate() {
                for c in p {
                    assert!(c.is_finite(), "{label} pixel {i} not finite: {p:?}");
                }
                // Background is 0.18 and max foreground is 0.85; nothing should drop into clipped black or overshoot.
                assert!(
                    p[0] >= 0.15
                        && p[0] <= 0.88
                        && p[1] >= 0.15
                        && p[1] <= 0.88
                        && p[2] >= 0.15
                        && p[2] <= 0.88,
                    "{label} pixel {i} escaped intensity bounds at occlusion: {p:?}"
                );
            }
        }
        let interp_px = read_rgba16f(&gpu, &interp_tex);
        for y in 40..60 {
            for x in 92..112 {
                let p = interp_px[y * w as usize + x];
                assert!(
                    p[0] >= 0.70 && p[1] >= 0.70 && p[2] >= 0.70,
                    "moving bar1 edge worm or washout at ({x},{y}): {p:?}"
                );
            }
        }
        let vel = read_rgba16f(&gpu, blur.velocity_texture());
        let (fw, fh) = (
            blur.flow_size.width as usize,
            blur.flow_size.height as usize,
        );
        let rx = w as f32 / fw as f32;
        let ry = h as f32 / fh as f32;
        let mut vx_sum = 0.0_f32;
        let mut vx_max = 0.0_f32;
        let mut vx_count = 0usize;
        for fy in 0..fh {
            let py = fy as f32 * ry;
            if !(40.0..=60.0).contains(&py) {
                continue;
            }
            for fx in 0..fw {
                let px = fx as f32 * rx;
                if (86.0..=118.0).contains(&px) {
                    let vx = vel[fy * fw + fx][0];
                    vx_sum += vx;
                    vx_max = vx_max.max(vx);
                    vx_count += 1;
                }
            }
        }
        assert!(vx_count > 0, "expected flow samples inside upper bar1");
        let vx_mean = vx_sum / vx_count as f32;
        assert!(
            vx_mean >= 3.0 && vx_max >= 6.0,
            "smooth bar1 motion propagation collapsed (mean vx={vx_mean:.2} >= 3.0, max vx={vx_max:.2} >= 6.0)"
        );
    }

    fn upload_rgba32f(gpu: &Gpu, w: u32, h: u32, pixels: &[[f32; 4]]) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-rgba32f"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let raw: Vec<u8> = pixels
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 16),
                rows_per_image: Some(h),
            },
            tex.size(),
        );
        tex
    }

    fn read_rgba32f(gpu: &Gpu, tex: &wgpu::Texture) -> Vec<[f32; 4]> {
        let (w, h) = (tex.width(), tex.height());
        let row_bytes = (w as usize) * 16;
        let padded = row_bytes.div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-readback-32f"),
            size: (padded * h as usize) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            tex.size(),
        );
        gpu.queue.submit(Some(encoder.finish()));
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = slice.get_mapped_range().unwrap();
        let word = |at: usize| f32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let at = y * padded + x * 16;
                out.push([word(at), word(at + 4), word(at + 8), word(at + 12)]);
            }
        }
        out
    }

    /// Four equal samples of a still `picture` gathered First, Middle, Middle, Last into a picture of its format (the
    /// blur's working format).
    fn gather_four(gpu: &Gpu, blur: &VectorBlur, picture: &wgpu::Texture) -> wgpu::Texture {
        let out = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gathered"),
            size: picture.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: picture.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out.create_view(&Default::default());
        let sample = VectorSample {
            picture,
            before: None,
            after: None,
            extent: 1.0,
            weight: 0.25,
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for step in [
            GatherStep::First,
            GatherStep::Middle,
            GatherStep::Middle,
            GatherStep::Last,
        ] {
            let output = (step == GatherStep::Last).then_some(&out_view);
            blur.pass(&gpu.device, &mut encoder, &sample, step, output)
                .expect("gather pass");
        }
        gpu.queue.submit(Some(encoder.finish()));
        out
    }

    #[test]
    fn float32_gathers_keep_super_whites_with_and_without_float32_blending() {
        // 4 + 1/1024 is exact in f32 and lands on 4.0 in f16 (step 1/256 at 4); the gather's sRGB round trip costs
        // well under 5e-4, so a float32 sum within 5e-4 of it never passed through half float.
        const SUPER: f32 = 4.0 + 1.0 / 1024.0;
        let (w, h) = (64u32, 48u32);
        let size = FlowSize {
            width: w,
            height: h,
        };
        let plate: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                if i % w < w / 2 {
                    [SUPER, SUPER, SUPER, 1.0]
                } else {
                    [0.0, 0.0, 0.0, 1.0]
                }
            })
            .collect();
        let blended = Gpu::new(true).expect("GPU with validation");
        let unblended = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
            .expect("a device without FLOAT32_BLENDABLE");
        assert!(
            !unblended
                .device
                .features()
                .contains(wgpu::Features::FLOAT32_BLENDABLE)
        );
        for gpu in [&blended, &unblended] {
            let float32_blends = gpu
                .device
                .features()
                .contains(wgpu::Features::FLOAT32_BLENDABLE);
            let flow = OpticalFlow::new(
                &gpu.device,
                WorkingFormat::Float32,
                size,
                FlowDetail::Normal,
            );
            let blur = VectorBlur::new(&gpu.device, WorkingFormat::Float32, size, flow.flow_size);
            assert_eq!(blur.shader_sum, !float32_blends);
            let picture = upload_rgba32f(gpu, w, h, &plate);
            let out = read_rgba32f(gpu, &gather_four(gpu, &blur, &picture));
            for (i, px) in out.iter().enumerate() {
                let expected = if i as u32 % w < w / 2 { SUPER } else { 0.0 };
                assert!(
                    px[..3].iter().all(|c| (c - expected).abs() < 5e-4)
                        && (px[3] - 1.0).abs() < 1e-6,
                    "float32 gather (blends {float32_blends}) pixel {i}: {px:?}, expected {expected}"
                );
            }
        }

        // A float16 project on the device that does not blend Rgba32Float sums in Rgba16Float with the fixed-function
        // blend it always had.
        assert_eq!(
            accumulator_format_for(&unblended.device, WorkingFormat::Float16),
            wgpu::TextureFormat::Rgba16Float
        );
        let flow = OpticalFlow::new(
            &unblended.device,
            WorkingFormat::Float16,
            size,
            FlowDetail::Normal,
        );
        let blur = VectorBlur::new(
            &unblended.device,
            WorkingFormat::Float16,
            size,
            flow.flow_size,
        );
        assert!(!blur.shader_sum);
        let picture = upload_rgba16f(
            &unblended,
            w,
            h,
            &plate,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let out = read_rgba16f(&unblended, &gather_four(&unblended, &blur, &picture));
        let far = out[0];
        assert!(
            (far[0] - 4.0).abs() <= 1.0 / 256.0,
            "float16 gather far pixel: {far:?}"
        );
    }
}
