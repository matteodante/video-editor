#[cfg(windows)]
mod dx12;
#[cfg(target_os = "macos")]
mod iosurface;

#[cfg(windows)]
pub use dx12::{SharedTexturePresenter, SurfaceTable};
#[cfg(target_os = "macos")]
pub use iosurface::{SharedTexturePresenter, SurfaceTable};

#[derive(Clone, Debug)]
pub struct SharedFrame {
    pub slot: usize,
    pub generation: u64,
    pub handle: [u8; size_of::<usize>()],
}

pub struct Target {
    pub slot: usize,
    pub generation: u64,
    pub texture: wgpu::Texture,
}

#[derive(Debug)]
pub struct PresentError(pub String);

impl std::fmt::Display for PresentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PresentError {}

pub trait FramePresenter {
    type Delivery;

    fn format(&self) -> wgpu::TextureFormat;

    fn size(&self) -> (u32, u32);

    fn acquire(&mut self) -> Option<Target>;

    fn deliver(
        &mut self,
        device: &wgpu::Device,
        slot: usize,
        after: wgpu::SubmissionIndex,
    ) -> Result<Self::Delivery, PresentError>;

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError>;

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError>;

    fn held(&self) -> usize;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotState {
    Free,
    Drawing,
    Held,
}

#[derive(Debug)]
pub(crate) struct Ring {
    states: Vec<SlotState>,
    generations: Vec<u64>,
}

impl Ring {
    pub(crate) fn new(slots: usize) -> Self {
        Self {
            states: vec![SlotState::Free; slots],
            generations: vec![0; slots],
        }
    }

    pub(crate) fn acquire(&mut self) -> Option<(usize, u64)> {
        let slot = self.states.iter().position(|s| *s == SlotState::Free)?;
        self.states[slot] = SlotState::Drawing;
        self.generations[slot] += 1;
        Some((slot, self.generations[slot]))
    }

    pub(crate) fn generation(&self, slot: usize) -> u64 {
        self.generations[slot]
    }

    fn step(&mut self, slot: usize, from: SlotState, to: SlotState) -> Result<(), PresentError> {
        let state = self
            .states
            .get_mut(slot)
            .ok_or_else(|| PresentError(format!("there is no slot {slot}")))?;
        if *state != from {
            return Err(PresentError(format!(
                "slot {slot} is {state:?}, not {from:?}: a slot goes free, drawing, held and back"
            )));
        }
        *state = to;
        Ok(())
    }

    pub(crate) fn deliver(&mut self, slot: usize) -> Result<(), PresentError> {
        self.step(slot, SlotState::Drawing, SlotState::Held)
    }

    pub(crate) fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        if let Some(current) = self.generations.get(slot)
            && *current != generation
        {
            return Err(PresentError(format!(
                "a release of slot {slot} names round {generation}, but the slot is in round {current}: a stale release"
            )));
        }
        self.step(slot, SlotState::Held, SlotState::Free)
    }

    pub(crate) fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.step(slot, SlotState::Drawing, SlotState::Free)
    }

    pub(crate) fn held(&self) -> usize {
        self.states
            .iter()
            .filter(|s| **s == SlotState::Held)
            .count()
    }
}

const BLIT_WGSL: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}
@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
  return vec4f(clamp(textureLoad(picture, vec2i(position.xy), 0).rgb, vec3f(0.0), vec3f(1.0)), 1.0);
}
"#;

pub struct Blit {
    pipeline: wgpu::RenderPipeline,
}

impl Blit {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("present blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present blit"),
            layout: None,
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
                targets: &[Some(target.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        picture: &wgpu::Texture,
        target: &wgpu::Texture,
    ) -> Result<(), PresentError> {
        if picture.size() != target.size() {
            return Err(PresentError(format!(
                "the picture is {}x{}, the target {}x{}: the blit copies pixel for pixel",
                picture.width(),
                picture.height(),
                target.width(),
                target.height()
            )));
        }
        let view = picture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("present blit"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let target_view = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("present blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_goes_free_drawing_held_and_back() {
        let mut ring = Ring::new(2);
        assert_eq!(ring.acquire(), Some((0, 1)));
        assert_eq!(ring.acquire(), Some((1, 1)));
        assert_eq!(ring.acquire(), None, "both slots are being drawn into");
        assert!(
            ring.release(0, 1).is_err(),
            "a slot being drawn into is not released"
        );
        ring.deliver(0).unwrap();
        assert!(ring.deliver(0).is_err(), "a slot is delivered once");
        assert_eq!(ring.held(), 1);
        ring.release(0, 1).unwrap();
        assert!(ring.release(0, 1).is_err(), "a slot is released once");
        assert_eq!(ring.acquire(), Some((0, 2)), "a new round");
        ring.deliver(0).unwrap();
        assert!(
            ring.release(0, 1).is_err(),
            "a stale release of round 1 cannot free round 2"
        );
        assert_eq!(ring.held(), 1);
        ring.release(0, 2).unwrap();
        assert!(ring.deliver(5).is_err(), "there is no slot 5");
    }

    #[test]
    fn a_slot_never_delivered_is_cancelled_back_into_the_ring() {
        let mut ring = Ring::new(1);
        assert_eq!(ring.acquire(), Some((0, 1)));
        assert_eq!(ring.acquire(), None);
        ring.cancel(0).unwrap();
        assert!(ring.cancel(0).is_err(), "a free slot is not cancelled");
        assert_eq!(
            ring.acquire(),
            Some((0, 2)),
            "back in the ring, a new round"
        );
        ring.deliver(0).unwrap();
        assert!(
            ring.cancel(0).is_err(),
            "a delivered slot is the shell's: only its release frees it"
        );
        assert_eq!(ring.held(), 1);
    }

    #[test]
    fn shared_texture_presenter_drops_cleanly_after_gpu_is_dropped() {
        let gpu = crate::device::Gpu::new(false).expect("the GPU");
        let mut presenter =
            SharedTexturePresenter::new(&gpu.device, (64, 64), wgpu::TextureFormat::Bgra8Unorm, 2)
                .expect("the shared-texture presenter");
        let target = presenter.acquire().expect("acquire slot");
        presenter.cancel(target.slot).expect("cancel slot");
        drop(target);
        drop(gpu);
        drop(presenter);
    }
}
