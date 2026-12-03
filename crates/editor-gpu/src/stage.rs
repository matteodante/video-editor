use std::any::Any;

#[derive(Debug)]
pub struct StageError(pub String);

impl std::fmt::Display for StageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StageError {}

pub struct StageFrame(Box<dyn Any + Send + Sync>);

impl StageFrame {
    pub fn new<T: Any + Send + Sync>(value: T) -> Self {
        Self(Box::new(value))
    }

    pub fn get<T: Any>(&self) -> Option<&T> {
        self.0.downcast_ref()
    }
}

pub trait ClipStage: Send + Sync {
    fn prepare(
        &self,
        position: f64,
        input: (u32, u32),
        output: (u32, u32),
    ) -> Result<StageFrame, StageError>;

    fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        frame: &StageFrame,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) -> Result<(), StageError>;

    fn output_size(&self, input: (u32, u32)) -> (u32, u32);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    struct Grey;

    struct GreyFrame {
        level: f64,
        output: (u32, u32),
    }

    impl ClipStage for Grey {
        fn prepare(
            &self,
            position: f64,
            _input: (u32, u32),
            output: (u32, u32),
        ) -> Result<StageFrame, StageError> {
            Ok(StageFrame::new(GreyFrame {
                level: position / 10.0,
                output,
            }))
        }

        fn record(
            &self,
            _device: &wgpu::Device,
            encoder: &mut wgpu::CommandEncoder,
            frame: &StageFrame,
            _input: &wgpu::Texture,
            output: &wgpu::Texture,
        ) -> Result<(), StageError> {
            let frame = frame
                .get::<GreyFrame>()
                .ok_or_else(|| StageError("not a frame of this stage".into()))?;
            if frame.output != (output.width(), output.height()) {
                return Err(StageError("prepared for another size".into()));
            }
            let view = output.create_view(&Default::default());
            let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("grey"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: frame.level,
                            g: frame.level,
                            b: frame.level,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            Ok(())
        }

        fn output_size(&self, input: (u32, u32)) -> (u32, u32) {
            (input.0, input.1 / 2)
        }
    }

    fn texture(gpu: &Gpu, (w, h): (u32, u32)) -> wgpu::Texture {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("stage test"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    #[test]
    fn the_render_path_drives_a_stage_it_does_not_know() {
        let gpu = Gpu::new(true).expect("the GPU");
        let stage: Box<dyn ClipStage> = Box::new(Grey);
        let input = texture(&gpu, (64, 64));
        let size = stage.output_size((64, 64));
        assert_eq!(size, (64, 32));
        let output = texture(&gpu, size);
        let frame = stage.prepare(5.0, (64, 64), size).expect("prepared");
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        stage
            .record(&gpu.device, &mut encoder, &frame, &input, &output)
            .expect("recorded");
        let row = 64 * 4;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (256 * 32) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(32),
                },
            },
            output.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let first = slice.get_mapped_range().expect("mapped")[0];
        assert!(
            (127..=128).contains(&first),
            "position 5 is grey 0.5, got {first}"
        );
        let wrong = stage.prepare(5.0, (64, 64), (64, 64)).unwrap();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        assert!(
            stage
                .record(&gpu.device, &mut encoder, &wrong, &input, &output)
                .is_err()
        );
        assert!(
            stage
                .record(
                    &gpu.device,
                    &mut encoder,
                    &StageFrame::new(1u8),
                    &input,
                    &output
                )
                .is_err()
        );
    }
}
