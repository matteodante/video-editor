#[cfg(windows)]
mod dx12;
#[cfg(target_os = "macos")]
mod iosurface;

use crate::wgpu_util;

#[cfg(windows)]
pub use dx12::SurfaceTable;
#[cfg(windows)]
pub type SharedTexturePresenter = SharedRingPresenter<dx12::Slot>;
#[cfg(target_os = "macos")]
pub use iosurface::SurfaceTable;
#[cfg(target_os = "macos")]
pub type SharedTexturePresenter = SharedRingPresenter<iosurface::Slot>;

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

pub trait SharedSlot: Sized {
    fn create(
        device: &wgpu::Device,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> Result<Self, PresentError>;

    fn texture(&self) -> wgpu::Texture;

    fn handle(&self) -> [u8; size_of::<usize>()];

    fn surface_id(&self) -> u32;
}

/// Ring-buffered presenter shared by platform shared-texture backends (IOSurface on macOS,
/// DX12 shared resources on Windows).
pub struct SharedRingPresenter<S> {
    slots: Vec<S>,
    ring: Ring,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    // Declared after `slots` and cleared explicitly in `Drop` so platform resources always drop
    // while the underlying wgpu device is still alive (required by DX12 `ManuallyDrop` slots).
    _device: wgpu::Device,
}

impl<S> Drop for SharedRingPresenter<S> {
    fn drop(&mut self) {
        self.slots.clear();
    }
}

impl<S: SharedSlot> SharedRingPresenter<S> {
    pub fn new(
        device: &wgpu::Device,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        slots: usize,
    ) -> Result<Self, PresentError> {
        if slots == 0 || size.0 == 0 || size.1 == 0 {
            return Err(PresentError(
                "a presenter needs at least one slot of at least 1x1".into(),
            ));
        }
        let made = (0..slots)
            .map(|_| S::create(device, size, format))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            slots: made,
            ring: Ring::new(slots),
            format,
            size,
            _device: device.clone(),
        })
    }

    pub fn electron_pixel_format(&self) -> &'static str {
        match self.format {
            wgpu::TextureFormat::Rgba16Float => "rgbaf16",
            _ => "bgra",
        }
    }

    pub fn surface_ids(&self) -> Vec<u32> {
        self.slots.iter().map(S::surface_id).collect()
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn slot(&self, idx: usize) -> &S {
        &self.slots[idx]
    }
}

impl<S: SharedSlot> FramePresenter for SharedRingPresenter<S> {
    type Delivery = SharedFrame;

    fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn acquire(&mut self) -> Option<Target> {
        let (slot, generation) = self.ring.acquire()?;
        Some(Target {
            slot,
            generation,
            texture: self.slots[slot].texture(),
        })
    }

    fn deliver(
        &mut self,
        device: &wgpu::Device,
        slot: usize,
        after: wgpu::SubmissionIndex,
    ) -> Result<SharedFrame, PresentError> {
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(after),
                timeout: None,
            })
            .map_err(|e| PresentError(format!("waiting for the frame's GPU work: {e}")))?;
        self.ring.deliver(slot)?;
        Ok(SharedFrame {
            slot,
            generation: self.ring.generation(slot),
            handle: self.slots[slot].handle(),
        })
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        self.ring.release(slot, generation)
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.ring.cancel(slot)
    }

    fn held(&self) -> usize {
        self.ring.held()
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

/// The extended-range blit: BT.2020 PQ codes to extended sRGB (BT.709 primaries, the sRGB curve mirrored below 0
/// and continued above 1), SDR white at `WHITE_NITS`. Colours outside BT.709 keep their negative channels.
fn pq_blit_wgsl() -> String {
    let m = crate::color::bt2020_to_bt709();
    let row = |r: [f64; 3]| {
        format!(
            "vec3f({:?}, {:?}, {:?})",
            r[0] as f32, r[1] as f32, r[2] as f32
        )
    };
    format!(
        r#"{blit}
{hdr}
override WHITE_NITS: f32 = 203.0;
@fragment
fn fs_pq(@builtin(position) position: vec4f) -> @location(0) vec4f {{
  let code = textureLoad(picture, vec2i(position.xy), 0).rgb;
  let relative = vec3f(pq_eotf(code.r), pq_eotf(code.g), pq_eotf(code.b)) * (10000.0 / WHITE_NITS);
  let linear = vec3f(dot({r0}, relative), dot({r1}, relative), dot({r2}, relative));
  return vec4f(srgb_encode(linear.r), srgb_encode(linear.g), srgb_encode(linear.b), 1.0);
}}
"#,
        blit = BLIT_WGSL,
        hdr = crate::hdr::HDR_WGSL,
        r0 = row(m[0]),
        r1 = row(m[1]),
        r2 = row(m[2]),
    )
}

/// What a picture handed to [`Blit::encode`] holds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Presentation {
    /// SDR display codes: the blit clamps them to [0, 1].
    #[default]
    Sdr,
    /// BT.2020 PQ codes. A `Rgba16Float` target gets them as extended sRGB with SDR white at `white_nits`; an 8-bit
    /// target, which cannot show them, gets the codes clamped.
    Pq { white_nits: f32 },
}

pub struct Blit {
    target: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    /// The extended-range pipeline of a `Rgba16Float` target, built for the white level it was last asked for.
    pq: Option<(u32, wgpu::RenderPipeline)>,
}

fn blit_pipeline(
    device: &wgpu::Device,
    target: wgpu::TextureFormat,
    source: &str,
    entry: &str,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("present blit"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: &[Some(target.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl Blit {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        Self {
            target,
            pipeline: blit_pipeline(device, target, BLIT_WGSL, "fs", &[]),
            pq: None,
        }
    }

    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        picture: &wgpu::Texture,
        target: &wgpu::Texture,
        presentation: Presentation,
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
        let pipeline = match presentation {
            Presentation::Pq { white_nits } if self.target == wgpu::TextureFormat::Rgba16Float => {
                let key = white_nits.to_bits();
                if self.pq.as_ref().is_none_or(|(k, _)| *k != key) {
                    let pipeline = blit_pipeline(
                        device,
                        self.target,
                        &pq_blit_wgsl(),
                        "fs_pq",
                        &[("WHITE_NITS", f64::from(white_nits))],
                    );
                    self.pq = Some((key, pipeline));
                }
                match &self.pq {
                    Some((_, pipeline)) => pipeline,
                    None => &self.pipeline,
                }
            }
            _ => &self.pipeline,
        };
        let view = picture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("present blit"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu_util::bg_view(0, &view)],
        });
        let target_view = target.create_view(&Default::default());
        wgpu_util::draw_fullscreen(
            encoder,
            Some("present blit"),
            &target_view,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            pipeline,
            &group,
        );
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

    /// Blits one row of `codes` (an `Rgba32Float` picture) into a `target` texture and reads it back as floats.
    fn blit_row(
        gpu: &crate::device::Gpu,
        codes: &[[f32; 3]],
        target: wgpu::TextureFormat,
        presentation: Presentation,
    ) -> Vec<[f32; 3]> {
        let width = codes.len() as u32;
        let pixels: Vec<[f32; 4]> = codes.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
        let picture = crate::test_support::upload_float_texture(
            gpu,
            "codes",
            (width, 1),
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::TEXTURE_BINDING,
            &pixels,
        );
        let shown =
            crate::test_support::make_render_target(&gpu.device, "shown", (width, 1), target);
        let mut blit = Blit::new(&gpu.device, target);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        blit.encode(&gpu.device, &mut encoder, &picture, &shown, presentation)
            .expect("the blit");
        gpu.queue.submit([encoder.finish()]);
        crate::test_support::readback_rgba_f32(gpu, &shown)
            .into_iter()
            .map(|[r, g, b, _]| [r, g, b])
            .collect()
    }

    #[test]
    fn the_extended_blit_shows_pq_codes_as_extended_srgb_and_sdr_codes_as_they_are() {
        let gpu = crate::device::Gpu::new(false).expect("the GPU");
        let white_nits = 145.0f32;
        let to_709 = crate::color::bt2020_to_bt709();
        // Black, 100 and 145 cd/m² white, 1,000 cd/m² white, a saturated BT.2020 green (negative red in BT.709) and
        // a mid colour.
        let codes: Vec<[f32; 3]> = [0.0, 100.0, 145.0, 1000.0]
            .map(|nits: f64| [crate::hdr::pq_inverse_eotf(nits / 10_000.0) as f32; 3])
            .into_iter()
            .chain([[0.2, 0.6, 0.25], [0.45, 0.4, 0.3]])
            .collect();
        let shown = blit_row(
            &gpu,
            &codes,
            wgpu::TextureFormat::Rgba16Float,
            Presentation::Pq { white_nits },
        );
        for (code, got) in codes.iter().zip(&shown) {
            let relative =
                code.map(|e| crate::hdr::pq_eotf(f64::from(e)) * 10_000.0 / f64::from(white_nits));
            let want = to_709.map(|r| {
                crate::hdr::srgb_encode(
                    r[0] * relative[0] + r[1] * relative[1] + r[2] * relative[2],
                )
            });
            for c in 0..3 {
                let tolerance = 2e-3 * want[c].abs().max(1.0);
                assert!(
                    (f64::from(got[c]) - want[c]).abs() <= tolerance,
                    "{code:?} channel {c}: {} against {}",
                    got[c],
                    want[c]
                );
            }
        }
        assert!(
            (shown[2][1] - 1.0).abs() < 2e-3,
            "SDR white reads 1.0: {:?}",
            shown[2]
        );
        assert!(
            shown[3][1] > 2.0,
            "1,000 cd/m² reads above SDR white: {:?}",
            shown[3]
        );
        assert!(
            shown[4][0] < 0.0,
            "a BT.2020 green keeps its negative red: {:?}",
            shown[4]
        );

        // SDR codes, and any picture on an 8-bit target, are clamped to [0, 1] as before.
        let sdr = [[0.25f32, 0.5, 1.5]];
        let wide = blit_row(
            &gpu,
            &sdr,
            wgpu::TextureFormat::Rgba16Float,
            Presentation::Sdr,
        );
        assert_eq!(wide[0], [0.25, 0.5, 1.0]);
        let narrow = blit_row(
            &gpu,
            &sdr,
            wgpu::TextureFormat::Bgra8Unorm,
            Presentation::Pq { white_nits },
        );
        let bytes = narrow[0].map(|v| (v * 255.0).round());
        assert_eq!(bytes[0], 64.0, "0.25 SDR channel: {bytes:?}");
        // 0.5 * 255 = 127.5: Metal rounds to 128, DX12 rounds to 127 (both within 0.5 LSB).
        assert!(
            (bytes[1] - 127.5).abs() <= 0.5,
            "0.5 SDR channel within 0.5 LSB: {bytes:?}"
        );
        assert_eq!(bytes[2], 255.0, "1.5 SDR channel clamps to 255: {bytes:?}");
    }
}
