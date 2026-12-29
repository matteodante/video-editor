use super::sequence_io::{
    write_exr_frame, write_exr16_from_f16_bytes, write_png8_rgba_bytes, write_png16_frame,
};
use super::{ExportCodec, ExportOptions, decode_rgba_readback_to_f32, readback_bytes_per_pixel};
use editor_gpu::color::{Conversion, LinearToYuv};
use editor_gpu::interop::{Plane, Planes};
use editor_gpu::pool::{PooledTexture, TexturePool};
use editor_media::encode::{SwInputFormat, SwVideoFrame};
use editor_types::{AlphaMode, ColorInfo, PixelFormat};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use wgpu::util::DeviceExt;

pub(super) const RING_DEPTH: usize = 3;

const ALPHA_PACK_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> mode: vec4<u32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let c = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(c * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = textureLoad(src_tex, vec2<i32>(pos.xy), 0);
    let rgb = clamp(px.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let a = clamp(px.a, 0.0, 1.0);
    if mode.x == 0u {
        return vec4<f32>(rgb, 1.0);
    }
    if mode.x == 2u {
        return vec4<f32>(rgb * a, a);
    }
    return vec4<f32>(rgb, a);
}
"#;

pub(super) struct AlphaPacker {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
}

impl AlphaPacker {
    fn new(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        alpha_mode: AlphaMode,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("export alpha pack"),
            source: wgpu::ShaderSource::Wgsl(ALPHA_PACK_WGSL.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("export alpha pack"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("export alpha pack"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("export alpha pack"),
            layout: Some(&pipeline_layout),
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
                targets: &[Some(target_format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let mode_id: u32 = match alpha_mode {
            AlphaMode::None => 0,
            AlphaMode::Straight => 1,
            AlphaMode::Premultiplied => 2,
        };
        let data: [u32; 4] = [mode_id, 0, 0, 0];
        let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("export alpha pack mode"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        Self {
            pipeline,
            layout,
            uniforms,
        }
    }

    fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        dst: &wgpu::Texture,
    ) {
        let src_view = src.create_view(&Default::default());
        let dst_view = dst.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("export alpha pack"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.uniforms.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("export alpha pack"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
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
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(super) type MapRx = mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>;

pub(super) struct YuvReadback {
    format: PixelFormat,
    conv: Conversion,
    to_yuv: LinearToYuv,
    luma_tex: PooledTexture,
    chroma_tex: PooledTexture,
    y_row_bytes: u32,
    uv_row_bytes: u32,
    chroma_h: u32,
    slots: Vec<(wgpu::Buffer, wgpu::Buffer)>,
}

pub(super) enum ReadbackTarget {
    Yuv(Box<YuvReadback>),
    Packed8 {
        is_bgra: bool,
        packer: AlphaPacker,
        dst_tex: Box<PooledTexture>,
        row_bytes: u32,
        slots: Vec<wgpu::Buffer>,
    },
    DirectCanvas {
        canvas_format: wgpu::TextureFormat,
        row_bytes: u32,
        slots: Vec<wgpu::Buffer>,
    },
}

pub(super) enum ExtractedFrame {
    SwVideo(SwVideoFrame),
    Png8(Vec<u8>),
    Png16(Vec<f32>),
    Exr16Raw { data: Vec<u8>, row_bytes: usize },
    Exr16F32(Vec<f32>),
    Exr32F32(Vec<f32>),
}

pub(super) struct InFlightReadback {
    pub(super) slot: usize,
    pub(super) sub: wgpu::SubmissionIndex,
    pub(super) index: usize,
    pub(super) audio: Vec<f32>,
    pub(super) rx_primary: MapRx,
    pub(super) rx_secondary: Option<MapRx>,
}

impl ReadbackTarget {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        device: &wgpu::Device,
        pool: &TexturePool,
        size: (u32, u32),
        canvas_format: wgpu::TextureFormat,
        out_color: ColorInfo,
        options: &ExportOptions,
        alpha_mode: AlphaMode,
        sw_input: Option<SwInputFormat>,
    ) -> Result<Self, String> {
        let make_buf = |label: &str, byte_len: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: byte_len,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        if let Some(fmt) = sw_input {
            match fmt {
                SwInputFormat::Nv12 | SwInputFormat::P010 | SwInputFormat::P210 => {
                    let pix_fmt = match fmt {
                        SwInputFormat::Nv12 => PixelFormat::Nv12,
                        SwInputFormat::P010 => PixelFormat::P010,
                        SwInputFormat::P210 => PixelFormat::P210,
                        _ => unreachable!(),
                    };
                    let conv = match options.hdr {
                        None => Conversion::display_referred(pix_fmt, out_color),
                        Some(_) => Conversion::source_codes(pix_fmt, out_color),
                    }
                    .map_err(|e| e.to_string())?;
                    let wide = pix_fmt.bytes_per_sample() == 2;
                    let (y_fmt, uv_fmt) = if wide {
                        (wgpu::TextureFormat::R16Uint, wgpu::TextureFormat::Rg16Uint)
                    } else {
                        (wgpu::TextureFormat::R8Uint, wgpu::TextureFormat::Rg8Uint)
                    };
                    let cw = size.0.div_ceil(2);
                    let ch = pix_fmt.chroma_height(size.1);
                    let usage =
                        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
                    let luma_tex = pool.take(device, "export sw luma", size, y_fmt, usage);
                    let chroma_tex = pool.take(device, "export sw chroma", (cw, ch), uv_fmt, usage);
                    let bps = pix_fmt.bytes_per_sample();
                    let y_row_bytes = (size.0 * bps).next_multiple_of(256);
                    let uv_row_bytes = (cw * 2 * bps).next_multiple_of(256);
                    let y_len = u64::from(y_row_bytes) * u64::from(size.1);
                    let uv_len = u64::from(uv_row_bytes) * u64::from(ch);
                    let slots = (0..RING_DEPTH)
                        .map(|_| {
                            (
                                make_buf("export sw y readback", y_len),
                                make_buf("export sw uv readback", uv_len),
                            )
                        })
                        .collect();
                    return Ok(Self::Yuv(Box::new(YuvReadback {
                        format: pix_fmt,
                        conv,
                        to_yuv: LinearToYuv::new(device),
                        luma_tex,
                        chroma_tex,
                        y_row_bytes,
                        uv_row_bytes,
                        chroma_h: ch,
                        slots,
                    })));
                }
                SwInputFormat::Bgra8 | SwInputFormat::Rgba8 => {
                    let is_bgra = fmt == SwInputFormat::Bgra8;
                    let tex_fmt = if is_bgra {
                        wgpu::TextureFormat::Bgra8Unorm
                    } else {
                        wgpu::TextureFormat::Rgba8Unorm
                    };
                    let usage =
                        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
                    let dst_tex = pool.take(device, "export sw packed8", size, tex_fmt, usage);
                    let row_bytes = (size.0 * 4).next_multiple_of(256);
                    let len = u64::from(row_bytes) * u64::from(size.1);
                    let slots = (0..RING_DEPTH)
                        .map(|_| make_buf("export sw packed8 readback", len))
                        .collect();
                    return Ok(Self::Packed8 {
                        is_bgra,
                        packer: AlphaPacker::new(device, tex_fmt, alpha_mode),
                        dst_tex: Box::new(dst_tex),
                        row_bytes,
                        slots,
                    });
                }
                SwInputFormat::RgbaF16 | SwInputFormat::RgbaF32 => {}
            }
        } else if options.codec == ExportCodec::PngSequence8 {
            let tex_fmt = wgpu::TextureFormat::Rgba8Unorm;
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
            let dst_tex = pool.take(device, "export png8 packed", size, tex_fmt, usage);
            let row_bytes = (size.0 * 4).next_multiple_of(256);
            let len = u64::from(row_bytes) * u64::from(size.1);
            let slots = (0..RING_DEPTH)
                .map(|_| make_buf("export png8 readback", len))
                .collect();
            return Ok(Self::Packed8 {
                is_bgra: false,
                packer: AlphaPacker::new(device, tex_fmt, alpha_mode),
                dst_tex: Box::new(dst_tex),
                row_bytes,
                slots,
            });
        }

        let bpp = readback_bytes_per_pixel(canvas_format);
        let row_bytes = (size.0 * bpp).next_multiple_of(256);
        let len = u64::from(row_bytes) * u64::from(size.1);
        let slots = (0..RING_DEPTH)
            .map(|_| make_buf("export rgba readback", len))
            .collect();
        Ok(Self::DirectCanvas {
            canvas_format,
            row_bytes,
            slots,
        })
    }

    pub(super) fn encode_copy(
        &self,
        device: &wgpu::Device,
        commands: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        slot: usize,
        size: (u32, u32),
    ) {
        match self {
            Self::Yuv(y) => {
                let planes = Planes {
                    luma: Plane::whole(y.luma_tex.texture().clone()),
                    chroma: Plane::whole(y.chroma_tex.texture().clone()),
                };
                y.to_yuv
                    .encode(device, commands, canvas, &planes, y.format, &y.conv);
                let (ref y_buf, ref uv_buf) = y.slots[slot];
                commands.copy_texture_to_buffer(
                    y.luma_tex.texture().as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: y_buf,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(y.y_row_bytes),
                            rows_per_image: Some(size.1),
                        },
                    },
                    y.luma_tex.texture().size(),
                );
                commands.copy_texture_to_buffer(
                    y.chroma_tex.texture().as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: uv_buf,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(y.uv_row_bytes),
                            rows_per_image: Some(y.chroma_h),
                        },
                    },
                    y.chroma_tex.texture().size(),
                );
            }
            Self::Packed8 {
                packer,
                dst_tex,
                row_bytes,
                slots,
                ..
            } => {
                packer.encode(device, commands, canvas, dst_tex.texture());
                commands.copy_texture_to_buffer(
                    dst_tex.texture().as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &slots[slot],
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(*row_bytes),
                            rows_per_image: Some(size.1),
                        },
                    },
                    dst_tex.texture().size(),
                );
            }
            Self::DirectCanvas {
                row_bytes, slots, ..
            } => {
                commands.copy_texture_to_buffer(
                    canvas.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &slots[slot],
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(*row_bytes),
                            rows_per_image: Some(size.1),
                        },
                    },
                    canvas.size(),
                );
            }
        }
    }

    pub(super) fn start_map(&self, slot: usize) -> (MapRx, Option<MapRx>) {
        match self {
            Self::Yuv(y) => {
                let (tx1, rx1) = mpsc::channel();
                y.slots[slot]
                    .0
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |r| {
                        let _ = tx1.send(r);
                    });
                let (tx2, rx2) = mpsc::channel();
                y.slots[slot]
                    .1
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |r| {
                        let _ = tx2.send(r);
                    });
                (rx1, Some(rx2))
            }
            Self::Packed8 { slots, .. } | Self::DirectCanvas { slots, .. } => {
                let (tx, rx) = mpsc::channel();
                slots[slot]
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |r| {
                        let _ = tx.send(r);
                    });
                (rx, None)
            }
        }
    }

    pub(super) fn finish_slot(
        &self,
        device: &wgpu::Device,
        item: InFlightReadback,
        size: (u32, u32),
        codec: ExportCodec,
        alpha_mode: AlphaMode,
        sw_input: Option<SwInputFormat>,
    ) -> Result<ExtractedFrame, String> {
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(item.sub),
                timeout: None,
            })
            .map_err(|e| format!("gpu poll readback: {e}"))?;
        item.rx_primary
            .recv()
            .map_err(|_| "gpu readback map channel closed".to_string())?
            .map_err(|e| format!("gpu readback map failed: {e}"))?;
        if let Some(rx2) = item.rx_secondary {
            rx2.recv()
                .map_err(|_| "gpu readback chroma channel closed".to_string())?
                .map_err(|e| format!("gpu readback chroma map failed: {e}"))?;
        }

        let (w, h) = (size.0 as usize, size.1 as usize);
        match self {
            Self::Yuv(yr) => {
                let (ref y_buf, ref uv_buf) = yr.slots[item.slot];
                let y_view = y_buf
                    .slice(..)
                    .get_mapped_range()
                    .map_err(|e| format!("gpu readback y range: {e}"))?;
                let uv_view = uv_buf
                    .slice(..)
                    .get_mapped_range()
                    .map_err(|e| format!("gpu readback uv range: {e}"))?;
                let bps = yr.format.bytes_per_sample() as usize;
                let cw = w.div_ceil(2);
                let ch = yr.chroma_h as usize;
                let y_tight = w * bps;
                let uv_tight = cw * 2 * bps;
                let y_stride = yr.y_row_bytes as usize;
                let uv_stride = yr.uv_row_bytes as usize;
                let mut y = Vec::with_capacity(y_tight * h);
                for row in 0..h {
                    y.extend_from_slice(&y_view[row * y_stride..row * y_stride + y_tight]);
                }
                let mut uv = Vec::with_capacity(uv_tight * ch);
                for cy in 0..ch {
                    uv.extend_from_slice(&uv_view[cy * uv_stride..cy * uv_stride + uv_tight]);
                }
                drop(y_view);
                drop(uv_view);
                y_buf.unmap();
                uv_buf.unmap();
                Ok(ExtractedFrame::SwVideo(SwVideoFrame::YuvPlanes {
                    format: yr.format,
                    y,
                    y_stride: y_tight,
                    uv,
                    uv_stride: uv_tight,
                }))
            }
            Self::Packed8 {
                is_bgra,
                row_bytes,
                slots,
                ..
            } => {
                let buf = &slots[item.slot];
                let view = buf
                    .slice(..)
                    .get_mapped_range()
                    .map_err(|e| format!("gpu readback packed8 range: {e}"))?;
                let stride = *row_bytes as usize;
                let tight = w * 4;
                let mut data = Vec::with_capacity(tight * h);
                for row in 0..h {
                    data.extend_from_slice(&view[row * stride..row * stride + tight]);
                }
                drop(view);
                buf.unmap();
                if sw_input.is_some() {
                    if *is_bgra {
                        Ok(ExtractedFrame::SwVideo(SwVideoFrame::Bgra8 {
                            data,
                            stride: tight,
                        }))
                    } else {
                        Ok(ExtractedFrame::SwVideo(SwVideoFrame::Rgba8 {
                            data,
                            stride: tight,
                        }))
                    }
                } else {
                    Ok(ExtractedFrame::Png8(data))
                }
            }
            Self::DirectCanvas {
                canvas_format,
                row_bytes,
                slots,
            } => {
                let buf = &slots[item.slot];
                let view = buf
                    .slice(..)
                    .get_mapped_range()
                    .map_err(|e| format!("gpu readback range: {e}"))?;
                let stride = *row_bytes as usize;
                let extracted = if let Some(sw_fmt) = sw_input {
                    if sw_fmt == SwInputFormat::RgbaF16
                        && *canvas_format == wgpu::TextureFormat::Rgba16Float
                    {
                        let tight = w * 8;
                        let mut data = Vec::with_capacity(tight * h);
                        for row in 0..h {
                            data.extend_from_slice(&view[row * stride..row * stride + tight]);
                        }
                        ExtractedFrame::SwVideo(SwVideoFrame::RgbaF16 {
                            data,
                            stride: tight,
                            alpha_mode,
                        })
                    } else {
                        let rgba = decode_rgba_readback_to_f32(
                            *canvas_format,
                            &view,
                            size.0,
                            size.1,
                            *row_bytes,
                        );
                        ExtractedFrame::SwVideo(SwVideoFrame::RgbaF32 {
                            data: rgba,
                            alpha_mode,
                        })
                    }
                } else {
                    match codec {
                        ExportCodec::OpenExrSequence16f
                            if *canvas_format == wgpu::TextureFormat::Rgba16Float =>
                        {
                            let tight = w * 8;
                            let mut data = Vec::with_capacity(tight * h);
                            for row in 0..h {
                                data.extend_from_slice(&view[row * stride..row * stride + tight]);
                            }
                            ExtractedFrame::Exr16Raw {
                                data,
                                row_bytes: tight,
                            }
                        }
                        ExportCodec::OpenExrSequence16f => {
                            ExtractedFrame::Exr16F32(decode_rgba_readback_to_f32(
                                *canvas_format,
                                &view,
                                size.0,
                                size.1,
                                *row_bytes,
                            ))
                        }
                        ExportCodec::OpenExrSequence32f => {
                            ExtractedFrame::Exr32F32(decode_rgba_readback_to_f32(
                                *canvas_format,
                                &view,
                                size.0,
                                size.1,
                                *row_bytes,
                            ))
                        }
                        ExportCodec::PngSequence16 => {
                            ExtractedFrame::Png16(decode_rgba_readback_to_f32(
                                *canvas_format,
                                &view,
                                size.0,
                                size.1,
                                *row_bytes,
                            ))
                        }
                        _ => {
                            drop(view);
                            buf.unmap();
                            return Err("unexpected direct canvas codec".into());
                        }
                    }
                };
                drop(view);
                buf.unmap();
                Ok(extracted)
            }
        }
    }

    pub(super) fn abandon_all(&self, device: &wgpu::Device, queue: VecDeque<InFlightReadback>) {
        if queue.is_empty() {
            return;
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        for item in queue {
            let _ = item.rx_primary.recv();
            if let Some(rx2) = item.rx_secondary {
                let _ = rx2.recv();
            }
            match self {
                Self::Yuv(y) => {
                    y.slots[item.slot].0.unmap();
                    y.slots[item.slot].1.unmap();
                }
                Self::Packed8 { slots, .. } | Self::DirectCanvas { slots, .. } => {
                    slots[item.slot].unmap();
                }
            }
        }
    }
}

pub(super) struct SeqJob {
    pub(super) index: usize,
    pub(super) path: PathBuf,
    pub(super) payload: ExtractedFrame,
}

const MAX_SEQUENCE_QUEUE_BYTES: usize = 512 * 1024 * 1024;

pub(super) fn sequence_frame_bytes(
    size: (u32, u32),
    codec: ExportCodec,
    canvas_format: wgpu::TextureFormat,
) -> usize {
    let bpp: usize = match codec {
        ExportCodec::PngSequence8 => 4,
        ExportCodec::OpenExrSequence16f if canvas_format == wgpu::TextureFormat::Rgba16Float => 8,
        _ => 16,
    };
    (size.0 as usize)
        .saturating_mul(size.1 as usize)
        .saturating_mul(bpp)
}

pub(super) fn sequence_channel_capacity(frame_bytes: usize, worker_count: usize) -> usize {
    let max_cap = worker_count.saturating_mul(2).max(2);
    (MAX_SEQUENCE_QUEUE_BYTES / frame_bytes.max(1)).clamp(2, max_cap)
}

pub(super) struct SequenceWorkerPool {
    tx: Option<mpsc::SyncSender<SeqJob>>,
    abort: Arc<AtomicBool>,
    first_err: Arc<Mutex<Option<(usize, String)>>>,
    total_bytes: Arc<AtomicU64>,
    completed: Arc<AtomicUsize>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl SequenceWorkerPool {
    pub(super) fn spawn(
        size: (u32, u32),
        frame_bytes: usize,
        alpha_mode: AlphaMode,
    ) -> Result<Self, String> {
        let count = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 6));
        let (tx, rx) = mpsc::sync_channel::<SeqJob>(sequence_channel_capacity(frame_bytes, count));
        let shared_rx = Arc::new(Mutex::new(rx));
        let abort = Arc::new(AtomicBool::new(false));
        let first_err: Arc<Mutex<Option<(usize, String)>>> = Arc::new(Mutex::new(None));
        let total_bytes = Arc::new(AtomicU64::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let mut pool = Self {
            tx: Some(tx),
            abort,
            first_err,
            total_bytes,
            completed,
            workers: Vec::with_capacity(count),
        };
        for id in 0..count {
            let rx_c = Arc::clone(&shared_rx);
            let abort_c = Arc::clone(&pool.abort);
            let err_c = Arc::clone(&pool.first_err);
            let bytes_c = Arc::clone(&pool.total_bytes);
            let done_c = Arc::clone(&pool.completed);
            let h = std::thread::Builder::new()
                .name(format!("export-seq-{id}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let Ok(guard) = rx_c.lock() else { break };
                            match guard.recv() {
                                Ok(j) => j,
                                Err(_) => break,
                            }
                        };
                        if abort_c.load(Ordering::Acquire) {
                            continue;
                        }
                        let res = match job.payload {
                            ExtractedFrame::Png8(rgba8) => {
                                write_png8_rgba_bytes(&job.path, size.0, size.1, &rgba8)
                            }
                            ExtractedFrame::Png16(rgba) => {
                                write_png16_frame(&job.path, size.0, size.1, &rgba, alpha_mode)
                            }
                            ExtractedFrame::Exr16Raw { data, row_bytes } => {
                                write_exr16_from_f16_bytes(
                                    &job.path, size.0, size.1, &data, row_bytes, alpha_mode,
                                )
                            }
                            ExtractedFrame::Exr16F32(rgba) => {
                                write_exr_frame(&job.path, size.0, size.1, &rgba, alpha_mode, false)
                            }
                            ExtractedFrame::Exr32F32(rgba) => {
                                write_exr_frame(&job.path, size.0, size.1, &rgba, alpha_mode, true)
                            }
                            ExtractedFrame::SwVideo(_) => {
                                Err("unexpected software video payload in sequence pool".into())
                            }
                        };
                        match res {
                            Ok(written) => {
                                bytes_c.fetch_add(written, Ordering::Relaxed);
                                done_c.fetch_add(1, Ordering::Release);
                            }
                            Err(e) => {
                                if let Ok(mut slot) = err_c.lock()
                                    && slot.as_ref().is_none_or(|(prev, _)| job.index < *prev)
                                {
                                    *slot = Some((job.index, e));
                                }
                                abort_c.store(true, Ordering::Release);
                            }
                        }
                    }
                })
                .map_err(|e| format!("spawn sequence worker: {e}"))?;
            pool.workers.push(h);
        }
        Ok(pool)
    }

    pub(super) fn send(&self, job: SeqJob) -> Result<(), (Option<usize>, String)> {
        if self.abort.load(Ordering::Acquire) {
            return Err(self
                .take_error()
                .map(|(idx, e)| (Some(idx), e))
                .unwrap_or_else(|| (None, "sequence export aborted".to_string())));
        }
        if let Some(ref tx) = self.tx {
            tx.send(job)
                .map_err(|_| (None, "sequence worker pool terminated early".to_string()))?;
        }
        Ok(())
    }

    fn take_error(&self) -> Option<(usize, String)> {
        self.first_err.lock().ok().and_then(|g| g.clone())
    }

    pub(super) fn cancel_and_join(mut self) -> Option<(usize, String)> {
        self.abort.store(true, Ordering::Release);
        drop(self.tx.take());
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
        self.take_error()
    }

    pub(super) fn finish(mut self) -> Result<(u64, usize), String> {
        drop(self.tx.take());
        for w in self.workers.drain(..) {
            w.join()
                .map_err(|_| "sequence worker panicked".to_string())?;
        }
        if let Some((_, err)) = self.take_error() {
            return Err(err);
        }
        Ok((
            self.total_bytes.load(Ordering::Acquire),
            self.completed.load(Ordering::Acquire),
        ))
    }
}

impl Drop for SequenceWorkerPool {
    fn drop(&mut self) {
        self.abort.store(true, Ordering::Release);
        drop(self.tx.take());
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_channel_capacity_bounds_4k_float32_memory_and_drop_joins_workers() {
        let fb_4k_f32 = sequence_frame_bytes(
            (3840, 2160),
            ExportCodec::OpenExrSequence32f,
            wgpu::TextureFormat::Rgba32Float,
        );
        assert_eq!(fb_4k_f32, 3840 * 2160 * 16);
        assert_eq!(sequence_channel_capacity(fb_4k_f32, 6), 4);
        let fb_8k_f32 = sequence_frame_bytes(
            (7680, 4320),
            ExportCodec::PngSequence16,
            wgpu::TextureFormat::Rgba32Float,
        );
        assert_eq!(sequence_channel_capacity(fb_8k_f32, 6), 2);
        let fb_1080_png8 = sequence_frame_bytes(
            (1920, 1080),
            ExportCodec::PngSequence8,
            wgpu::TextureFormat::Rgba16Float,
        );
        assert_eq!(sequence_channel_capacity(fb_1080_png8, 6), 12);

        // Dropping an active pool without calling `finish` or `cancel_and_join` must abort and join cleanly.
        let pool = SequenceWorkerPool::spawn((2, 2), 64, AlphaMode::Straight).expect("spawn pool");
        drop(pool);
    }
}
