//! Optical flow and the frame between two frames (designs 11.12 and 11.24), ported from 0.1.11's
//! `studio/src/studio/optical-flow/{flow,scale}.ts`: the same WGSL (copied unchanged into `wgsl/` by
//! `v2/tools/extract-wgsl.ts`), the same dispatches in the same order, the same uniforms. A coarse-to-fine
//! Lucas-Kanade flow on luma both ways (`measure`), then a forward warp to the phase and the made frame
//! (`interpolate`). The CPU twin of 0.1.11 is the oracle (`v2/gates/b1-optical-flow`).

use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowSize {
    pub width: u32,
    pub height: u32,
}

/// How finely the flow follows the motion: `High` measures at twice the size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowDetail {
    Normal,
    High,
}

/// What is shown where neither frame can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowEdges {
    Mix,
    Nearest,
}

const QUARTER_ABOVE_PIXELS: u64 = 2 * 1920 * 1080;
const COARSEST_SIDE: u32 = 32;
pub const LK_MAX_STEP: f32 = 1.5;
pub const CONSISTENCY_SIGMA: f32 = 2.0;
pub const FILL_PASSES: usize = 8;
const WORKGROUP: u32 = 16;
const WORKGROUP_1D: u32 = 256;
const UNIFORM_STRIDE: u64 = 256;

pub fn flow_scale_for(frame: FlowSize, detail: FlowDetail) -> u32 {
    let large = frame.width as u64 * frame.height as u64 > QUARTER_ABOVE_PIXELS;
    match detail {
        FlowDetail::High => {
            if large {
                2
            } else {
                1
            }
        }
        FlowDetail::Normal => {
            if large {
                4
            } else {
                2
            }
        }
    }
}

pub fn flow_size_for(frame: FlowSize, detail: FlowDetail) -> FlowSize {
    let scale = flow_scale_for(frame, detail);
    FlowSize {
        width: (frame.width / scale).max(1),
        height: (frame.height / scale).max(1),
    }
}

pub fn flow_levels(finest: FlowSize) -> Vec<FlowSize> {
    let mut levels = vec![finest];
    loop {
        let l = *levels.last().unwrap();
        if (l.width.min(l.height) >> 1) < COARSEST_SIDE {
            break;
        }
        levels.push(FlowSize {
            width: l.width >> 1,
            height: l.height >> 1,
        });
    }
    levels
}

/// Lucas-Kanade rounds and window radius at a level (`level` 0 is the finest).
pub fn level_work(level: usize, count: usize) -> (usize, i32) {
    let from_top = count - 1 - level;
    let rounds = if from_top < 3 {
        6
    } else if level >= 2 {
        4
    } else {
        3
    };
    (rounds, if level <= 1 { 2 } else { 3 })
}

/// How the splat packs its 32-bit key: (index bits, difference steps a level, largest difference).
pub fn splat_packing_for(flow_pixels: u32) -> (u32, f32, u32) {
    if flow_pixels <= 1 << 21 {
        (21, 4.0, 1023)
    } else if flow_pixels <= 1 << 22 {
        (22, 2.0, 511)
    } else {
        panic!(
            "optical flow: a flow of {flow_pixels} pixels is more than the forward warp addresses (2^22)"
        );
    }
}

#[derive(Clone, Copy)]
enum Kernel {
    Luma,
    Down,
    Grad,
    Warpdiff,
    Lk,
    Median,
    Up,
    Clear,
    Splat,
    Resolve,
    Fill,
    Zero,
}

const KERNELS: [(Kernel, &str); 12] = [
    (Kernel::Luma, include_str!("wgsl/flow_luma.wgsl")),
    (Kernel::Down, include_str!("wgsl/flow_down.wgsl")),
    (Kernel::Grad, include_str!("wgsl/flow_grad.wgsl")),
    (Kernel::Warpdiff, include_str!("wgsl/flow_warpdiff.wgsl")),
    (Kernel::Lk, include_str!("wgsl/flow_lk.wgsl")),
    (Kernel::Median, include_str!("wgsl/flow_median.wgsl")),
    (Kernel::Up, include_str!("wgsl/flow_up.wgsl")),
    (Kernel::Clear, include_str!("wgsl/flow_clear.wgsl")),
    (Kernel::Splat, include_str!("wgsl/flow_splat.wgsl")),
    (Kernel::Resolve, include_str!("wgsl/flow_resolve.wgsl")),
    (Kernel::Fill, include_str!("wgsl/flow_fill.wgsl")),
    (Kernel::Zero, include_str!("wgsl/flow_zero.wgsl")),
];
const INTERPOLATE_WGSL: &str = include_str!("wgsl/flow_interpolate.wgsl");

/// A uniform word: unsigned, signed or float, written little-endian like 0.1.11's `writeWords`.
#[derive(Clone, Copy)]
enum Word {
    U(u32),
    I(i32),
    F(f32),
}

fn words_bytes(words: &[Word]) -> Vec<u8> {
    words
        .iter()
        .flat_map(|w| match *w {
            Word::U(v) => v.to_le_bytes(),
            Word::I(v) => v.to_le_bytes(),
            Word::F(v) => v.to_le_bytes(),
        })
        .collect()
}

struct Dispatch {
    kernel: Kernel,
    words: Vec<Word>,
    buffers: Vec<usize>,
    width: u32,
    height: u32,
    one_d: bool,
}

struct Recorded {
    kernel: Kernel,
    group: wgpu::BindGroup,
    x: u32,
    y: u32,
}

/// The four buffers one gap's flow lives in: both directions at the finest level and both lumas.
pub struct GapFlow {
    pub forward: wgpu::Buffer,
    pub backward: wgpu::Buffer,
    pub first_luma: wgpu::Buffer,
    pub second_luma: wgpu::Buffer,
}

pub struct OpticalFlow {
    pub frame_size: FlowSize,
    pub flow_size: FlowSize,
    pub detail: FlowDetail,
    pipelines: Vec<wgpu::ComputePipeline>,
    interpolate_layout: wgpu::BindGroupLayout,
    interpolate: wgpu::RenderPipeline,
    buffers: Vec<wgpu::Buffer>,
    uniforms: wgpu::Buffer,
    luma_offset: u64,
    resolve_offset: u64,
    pyramid0: Vec<usize>,
    pyramid1: Vec<usize>,
    flows: [Vec<usize>; 2],
    splat_keys: usize,
    at_phase: [usize; 2],
    pyramid_recorded: Vec<Recorded>,
    direction_recorded: [Vec<Recorded>; 2],
    clear_recorded: Recorded,
    fill_recorded: Vec<Recorded>,
    packing: (u32, f32, u32),
}

const SCRATCH: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_SRC)
    .union(wgpu::BufferUsages::COPY_DST);

impl OpticalFlow {
    /// The flow for frames of `frame_size` (`rgba16float` textures), drawing made frames in `format`.
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        frame_size: FlowSize,
        detail: FlowDetail,
    ) -> Self {
        let flow_size = flow_size_for(frame_size, detail);
        let packing = splat_packing_for(flow_size.width * flow_size.height);
        let pipelines: Vec<wgpu::ComputePipeline> = KERNELS
            .iter()
            .map(|(_, code)| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("optical-flow"),
                    source: wgpu::ShaderSource::Wgsl((*code).into()),
                });
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("optical-flow"),
                    layout: None,
                    module: &module,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let interpolate_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("optical-flow-interpolate"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    texture(1),
                    texture(2),
                    storage(3),
                    storage(4),
                    storage(5),
                ],
            });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("optical-flow-interpolate"),
            source: wgpu::ShaderSource::Wgsl(INTERPOLATE_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("optical-flow-interpolate"),
            bind_group_layouts: &[Some(&interpolate_layout)],
            immediate_size: 0,
        });
        let interpolate = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("optical-flow-interpolate"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertexMain"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragmentMain"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let levels = flow_levels(flow_size);
        let count = levels.len();
        let mut buffers: Vec<wgpu::Buffer> = Vec::new();
        let mut buffer = |bytes: u64| {
            buffers.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("optical-flow"),
                size: bytes.max(16),
                usage: SCRATCH,
                mapped_at_creation: false,
            }));
            buffers.len() - 1
        };
        let per_level = |bpp: u64, buffer: &mut dyn FnMut(u64) -> usize| {
            levels
                .iter()
                .map(|l| buffer(l.width as u64 * l.height as u64 * bpp))
                .collect::<Vec<_>>()
        };
        let pyramid0 = per_level(4, &mut buffer);
        let pyramid1 = per_level(4, &mut buffer);
        let forward = per_level(8, &mut buffer);
        let backward = per_level(8, &mut buffer);
        let gradient = per_level(8, &mut buffer);
        let difference = per_level(4, &mut buffer);
        let step = per_level(8, &mut buffer);
        let flow_pixels = flow_size.width * flow_size.height;
        let splat_keys = buffer(flow_pixels as u64 * 4);
        let at_phase = [
            buffer(flow_pixels as u64 * 16),
            buffer(flow_pixels as u64 * 16),
        ];

        let mut fixed: Vec<Dispatch> = Vec::new();
        let pyramids = [&pyramid0, &pyramid1];
        let mut pyramid_count = 0;
        for pyramid in pyramids {
            for level in 0..count.saturating_sub(1) {
                let (from, to) = (levels[level], levels[level + 1]);
                fixed.push(Dispatch {
                    kernel: Kernel::Down,
                    words: vec![
                        Word::U(from.width),
                        Word::U(from.height),
                        Word::U(to.width),
                        Word::U(to.height),
                    ],
                    buffers: vec![pyramid[level], pyramid[level + 1]],
                    width: to.width,
                    height: to.height,
                    one_d: false,
                });
                pyramid_count += 1;
            }
        }
        let flows = [forward.clone(), backward.clone()];
        let mut direction_counts = [0usize; 2];
        for direction in 0..2 {
            let a = pyramids[direction];
            let b = pyramids[1 - direction];
            let flow = &flows[direction];
            for level in (0..count).rev() {
                let FlowSize { width, height } = levels[level];
                if level == count - 1 {
                    fixed.push(Dispatch {
                        kernel: Kernel::Zero,
                        words: vec![Word::U(width * height), Word::U(0), Word::U(0), Word::U(0)],
                        buffers: vec![flow[level]],
                        width: width * height,
                        height: 1,
                        one_d: true,
                    });
                } else {
                    let coarse = levels[level + 1];
                    fixed.push(Dispatch {
                        kernel: Kernel::Up,
                        words: vec![
                            Word::U(width),
                            Word::U(height),
                            Word::U(coarse.width),
                            Word::U(coarse.height),
                        ],
                        buffers: vec![flow[level + 1], flow[level]],
                        width,
                        height,
                        one_d: false,
                    });
                }
                fixed.push(Dispatch {
                    kernel: Kernel::Grad,
                    words: vec![Word::U(width), Word::U(height), Word::U(0), Word::U(0)],
                    buffers: vec![a[level], gradient[level]],
                    width,
                    height,
                    one_d: false,
                });
                direction_counts[direction] += 2;
                let (rounds, radius) = level_work(level, count);
                for _ in 0..rounds {
                    fixed.push(Dispatch {
                        kernel: Kernel::Warpdiff,
                        words: vec![Word::U(width), Word::U(height), Word::U(0), Word::U(0)],
                        buffers: vec![a[level], b[level], flow[level], difference[level]],
                        width,
                        height,
                        one_d: false,
                    });
                    fixed.push(Dispatch {
                        kernel: Kernel::Lk,
                        words: vec![
                            Word::U(width),
                            Word::U(height),
                            Word::I(radius),
                            Word::F(LK_MAX_STEP),
                        ],
                        buffers: vec![gradient[level], difference[level], flow[level], step[level]],
                        width,
                        height,
                        one_d: false,
                    });
                    fixed.push(Dispatch {
                        kernel: Kernel::Median,
                        words: vec![Word::U(width), Word::U(height), Word::U(0), Word::U(0)],
                        buffers: vec![step[level], flow[level]],
                        width,
                        height,
                        one_d: false,
                    });
                    direction_counts[direction] += 3;
                }
            }
        }
        fixed.push(Dispatch {
            kernel: Kernel::Clear,
            words: vec![Word::U(flow_pixels), Word::U(0), Word::U(0), Word::U(0)],
            buffers: vec![splat_keys],
            width: flow_pixels,
            height: 1,
            one_d: true,
        });
        for pass in 0..FILL_PASSES {
            fixed.push(Dispatch {
                kernel: Kernel::Fill,
                words: vec![
                    Word::U(flow_size.width),
                    Word::U(flow_size.height),
                    Word::U(0),
                    Word::U(0),
                ],
                buffers: vec![at_phase[pass % 2], at_phase[(pass + 1) % 2]],
                width: flow_size.width,
                height: flow_size.height,
                one_d: false,
            });
        }
        let luma_words = [
            Word::U(frame_size.width),
            Word::U(frame_size.height),
            Word::U(flow_size.width),
            Word::U(flow_size.height),
            Word::U(flow_scale_for(frame_size, detail)),
            Word::U(0),
            Word::U(0),
            Word::U(0),
        ];
        let resolve_words = [
            Word::U(flow_pixels),
            Word::U(packing.0),
            Word::U(0),
            Word::U(0),
        ];
        let mut uniform_bytes = vec![0u8; (fixed.len() + 2) * UNIFORM_STRIDE as usize];
        for (i, d) in fixed.iter().enumerate() {
            let b = words_bytes(&d.words);
            uniform_bytes[i * UNIFORM_STRIDE as usize..i * UNIFORM_STRIDE as usize + b.len()]
                .copy_from_slice(&b);
        }
        let luma_offset = fixed.len() as u64 * UNIFORM_STRIDE;
        let resolve_offset = (fixed.len() as u64 + 1) * UNIFORM_STRIDE;
        let lb = words_bytes(&luma_words);
        uniform_bytes[luma_offset as usize..luma_offset as usize + lb.len()].copy_from_slice(&lb);
        let rb = words_bytes(&resolve_words);
        uniform_bytes[resolve_offset as usize..resolve_offset as usize + rb.len()]
            .copy_from_slice(&rb);
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("optical-flow-uniforms"),
            contents: &uniform_bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let recorded: Vec<Recorded> = fixed
            .iter()
            .enumerate()
            .map(|(index, d)| {
                let pipeline = &pipelines[d.kernel as usize];
                let size = 16 * (d.words.len() as u64 * 4).div_ceil(16);
                let mut entries = vec![wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniforms,
                        offset: index as u64 * UNIFORM_STRIDE,
                        size: std::num::NonZeroU64::new(size),
                    }),
                }];
                for (slot, b) in d.buffers.iter().enumerate() {
                    entries.push(wgpu::BindGroupEntry {
                        binding: slot as u32 + 1,
                        resource: buffers[*b].as_entire_binding(),
                    });
                }
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("optical-flow"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &entries,
                });
                let (x, y) = if d.one_d {
                    (d.width.div_ceil(WORKGROUP_1D), 1)
                } else {
                    (d.width.div_ceil(WORKGROUP), d.height.div_ceil(WORKGROUP))
                };
                Recorded {
                    kernel: d.kernel,
                    group,
                    x,
                    y,
                }
            })
            .collect();
        let mut recorded = recorded.into_iter();
        let pyramid_recorded: Vec<Recorded> = recorded.by_ref().take(pyramid_count).collect();
        let forward_recorded: Vec<Recorded> = recorded.by_ref().take(direction_counts[0]).collect();
        let backward_recorded: Vec<Recorded> =
            recorded.by_ref().take(direction_counts[1]).collect();
        let clear_recorded = recorded.next().unwrap();
        let fill_recorded: Vec<Recorded> = recorded.collect();
        Self {
            frame_size,
            flow_size,
            detail,
            pipelines,
            interpolate_layout,
            interpolate,
            buffers,
            uniforms,
            luma_offset,
            resolve_offset,
            pyramid0,
            pyramid1,
            flows,
            splat_keys,
            at_phase,
            pyramid_recorded,
            direction_recorded: [forward_recorded, backward_recorded],
            clear_recorded,
            fill_recorded,
            packing,
        }
    }

    fn run(&self, encoder: &mut wgpu::CommandEncoder, label: &str, list: &[&Recorded]) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: None,
        });
        for item in list {
            pass.set_pipeline(&self.pipelines[item.kernel as usize]);
            pass.set_bind_group(0, &item.group, &[]);
            pass.dispatch_workgroups(item.x, item.y, 1);
        }
    }

    fn luma_group(&self, device: &wgpu::Device, frame: &wgpu::Texture, into: usize) -> Recorded {
        let pipeline = &self.pipelines[Kernel::Luma as usize];
        let view = frame.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("optical-flow-luma"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.uniforms,
                        offset: self.luma_offset,
                        size: std::num::NonZeroU64::new(32),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.buffers[into].as_entire_binding(),
                },
            ],
        });
        Recorded {
            kernel: Kernel::Luma,
            group,
            x: self.flow_size.width.div_ceil(WORKGROUP),
            y: self.flow_size.height.div_ceil(WORKGROUP),
        }
    }

    /// Both directions of the flow between `first` and `second` (rgba16float frames of `frame_size`).
    pub fn measure(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        first: &wgpu::Texture,
        second: &wgpu::Texture,
    ) -> GapFlow {
        self.measure_into(device, encoder, first, second, None)
    }

    /// As [`Self::measure`], into `reuse`'s buffers when given (a gap of this flow no longer needed; every byte of them
    /// is written again) instead of four new ones.
    pub fn measure_into(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        first: &wgpu::Texture,
        second: &wgpu::Texture,
        reuse: Option<GapFlow>,
    ) -> GapFlow {
        assert_eq!(
            (first.width(), first.height()),
            (self.frame_size.width, self.frame_size.height),
            "the first frame's size"
        );
        assert_eq!(
            (second.width(), second.height()),
            (self.frame_size.width, self.frame_size.height),
            "the second frame's size"
        );
        let l0 = self.luma_group(device, first, self.pyramid0[0]);
        let l1 = self.luma_group(device, second, self.pyramid1[0]);
        let mut list = vec![&l0, &l1];
        list.extend(self.pyramid_recorded.iter());
        self.run(encoder, "optical-flow-pyramids", &list);
        let finest = self.flow_size.width as u64 * self.flow_size.height as u64 * 8;
        let luma = self.flow_size.width as u64 * self.flow_size.height as u64 * 4;
        let gap = |bytes: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("optical-flow-gap"),
                size: bytes.max(16),
                usage: SCRATCH,
                mapped_at_creation: false,
            })
        };
        let flow = match reuse {
            Some(g)
                if g.forward.size() == finest.max(16)
                    && g.backward.size() == finest.max(16)
                    && g.first_luma.size() == luma.max(16)
                    && g.second_luma.size() == luma.max(16) =>
            {
                g
            }
            _ => GapFlow {
                forward: gap(finest),
                backward: gap(finest),
                first_luma: gap(luma),
                second_luma: gap(luma),
            },
        };
        encoder.copy_buffer_to_buffer(
            &self.buffers[self.pyramid0[0]],
            0,
            &flow.first_luma,
            0,
            luma,
        );
        encoder.copy_buffer_to_buffer(
            &self.buffers[self.pyramid1[0]],
            0,
            &flow.second_luma,
            0,
            luma,
        );
        self.run(
            encoder,
            "optical-flow-forward",
            &self.direction_recorded[0].iter().collect::<Vec<_>>(),
        );
        encoder.copy_buffer_to_buffer(&self.buffers[self.flows[0][0]], 0, &flow.forward, 0, finest);
        self.run(
            encoder,
            "optical-flow-backward",
            &self.direction_recorded[1].iter().collect::<Vec<_>>(),
        );
        encoder.copy_buffer_to_buffer(
            &self.buffers[self.flows[1][0]],
            0,
            &flow.backward,
            0,
            finest,
        );
        flow
    }

    /// The frame at `phase` (strictly between 0 and 1) between `first` and `second`, drawn into `output`.
    #[allow(clippy::too_many_arguments)]
    pub fn interpolate(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        first: &wgpu::Texture,
        second: &wgpu::Texture,
        gap: &GapFlow,
        phase: f32,
        output: &wgpu::TextureView,
        edges: FlowEdges,
    ) {
        assert!(
            phase > 0.0 && phase < 1.0,
            "optical flow: a phase must be inside (0, 1), got {phase}"
        );
        let (fw, fh) = (self.flow_size.width, self.flow_size.height);
        let splat_words = [
            Word::U(fw),
            Word::U(fh),
            Word::F(phase),
            Word::U(self.packing.0),
            Word::F(self.packing.1),
            Word::U(self.packing.2),
            Word::U(0),
            Word::U(0),
        ];
        let splat_uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("optical-flow-splat"),
            contents: &words_bytes(&splat_words),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let splat_pipeline = &self.pipelines[Kernel::Splat as usize];
        let splat = Recorded {
            kernel: Kernel::Splat,
            group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("optical-flow-splat"),
                layout: &splat_pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: splat_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: gap.first_luma.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: gap.second_luma.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: gap.forward.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: gap.backward.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: self.buffers[self.splat_keys].as_entire_binding(),
                    },
                ],
            }),
            x: fw.div_ceil(WORKGROUP),
            y: fh.div_ceil(WORKGROUP),
        };
        let resolve_pipeline = &self.pipelines[Kernel::Resolve as usize];
        let resolve = Recorded {
            kernel: Kernel::Resolve,
            group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("optical-flow-resolve"),
                layout: &resolve_pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.uniforms,
                            offset: self.resolve_offset,
                            size: std::num::NonZeroU64::new(16),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.buffers[self.splat_keys].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: gap.forward.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: gap.backward.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: self.buffers[self.at_phase[0]].as_entire_binding(),
                    },
                ],
            }),
            x: (fw * fh).div_ceil(WORKGROUP_1D),
            y: 1,
        };
        let mut list = vec![&self.clear_recorded, &splat, &resolve];
        list.extend(self.fill_recorded.iter());
        self.run(encoder, "optical-flow-at-phase", &list);

        let (w, h) = (self.frame_size.width, self.frame_size.height);
        let words = [
            Word::U(w),
            Word::U(h),
            Word::U(fw),
            Word::U(fh),
            Word::F(phase),
            Word::F(CONSISTENCY_SIGMA),
            Word::F(w as f32 / fw as f32),
            Word::F(h as f32 / fh as f32),
            Word::U(if edges == FlowEdges::Nearest { 1 } else { 0 }),
            Word::U(0),
            Word::U(0),
            Word::U(0),
        ];
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("optical-flow-interpolate"),
            contents: &words_bytes(&words),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let (v0, v1) = (
            first.create_view(&Default::default()),
            second.create_view(&Default::default()),
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("optical-flow-interpolate"),
            layout: &self.interpolate_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&v0),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&v1),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: gap.forward.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: gap.backward.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.buffers[self.at_phase[FILL_PASSES % 2]].as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("optical-flow-interpolate"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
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
        pass.set_pipeline(&self.interpolate);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_levels_follow_0_1_11() {
        let uhd = FlowSize {
            width: 3840,
            height: 2880,
        };
        assert_eq!(flow_scale_for(uhd, FlowDetail::Normal), 4);
        assert_eq!(
            flow_size_for(uhd, FlowDetail::Normal),
            FlowSize {
                width: 960,
                height: 720
            }
        );
        assert_eq!(
            flow_levels(FlowSize {
                width: 128,
                height: 80
            }),
            vec![
                FlowSize {
                    width: 128,
                    height: 80
                },
                FlowSize {
                    width: 64,
                    height: 40
                }
            ]
        );
        assert_eq!(level_work(0, 2), (6, 2));
        assert_eq!(splat_packing_for(960 * 720), (21, 4.0, 1023));
    }
}
