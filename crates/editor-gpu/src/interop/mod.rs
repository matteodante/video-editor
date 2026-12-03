//! Decoder surfaces as GPU textures, without a CPU copy (Master Plan v8, section 4.1).
//!
//! A [`FrameLease`] is the `FrameLease` contract's GPU half: the imported planes, what the frame is, and everything
//! that keeps the decoder's surface alive (the decoder's own frame, the platform's texture wrappers). It is given back
//! with [`FrameLease::retire`] after the last command buffer that reads it was submitted, and is dropped only when the
//! GPU reports that work complete, never on submit alone. The decoder's frame reaches this module as an opaque
//! keep-alive value, so `editor-gpu` never depends on `editor-media` and `editor-types` carries no platform type.

use editor_types::FrameInfo;
use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_os = "macos")]
pub mod corevideo;
#[cfg(windows)]
pub mod d3d11;

static LIVE_LEASES: AtomicUsize = AtomicUsize::new(0);

/// The platform's import of decoded frames into the engine's device: CoreVideo on macOS, the D3D11VA bridge on Windows
/// (plan §15.5). What the decoder must decode with comes from here too ([`Importer::decoder_device`]).
pub struct Importer {
    #[cfg(target_os = "macos")]
    inner: corevideo::CoreVideoImporter,
    #[cfg(windows)]
    inner: d3d11::D3d11Bridge,
}

impl Importer {
    pub fn new(gpu: &crate::device::Gpu) -> Result<Self, ImportError> {
        #[cfg(target_os = "macos")]
        let inner = corevideo::CoreVideoImporter::new(&gpu.device)?;
        #[cfg(windows)]
        let inner = d3d11::D3d11Bridge::new(&gpu.adapter, &gpu.device, &gpu.queue)?;
        Ok(Self { inner })
    }

    /// The frame `surface` (a frame of a decoder opened for this importer, which moves into the lease) on the
    /// engine's device.
    pub fn import_surface<S: editor_types::NativeSurface + Send + 'static>(
        &self,
        device: &wgpu::Device,
        surface: S,
        info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        #[cfg(target_os = "macos")]
        return self.inner.import_surface(device, surface, info);
        #[cfg(windows)]
        {
            let _ = device;
            self.inner.import_surface(surface, info)
        }
    }

    /// A frame decoded in software (its planes in memory, in the layout a hardware frame's have: luma, then interleaved
    /// CbCr; 8 bits a sample for NV12, little-endian words with the code in the high bits for P010) uploaded into
    /// textures of its own: the plan's explicit upload, said as such by the lease's [`ImportPath::Upload`].
    pub fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        planes: &[Vec<u8>; 2],
        info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        let wide = info.format.bytes_per_sample() == 2;
        let (w, h) = (info.width, info.height);
        let (cw, ch) = (w.div_ceil(2), info.format.chroma_height(h));
        let bytes = info.format.bytes_per_sample();
        let plane =
            |data: &[u8], width: u32, height: u32, channels: u32, format: wgpu::TextureFormat| {
                let expected = (width * height * channels * bytes) as usize;
                if data.len() != expected {
                    return Err(ImportError(format!(
                        "a {width}x{height} plane of {} bytes, not {expected}",
                        data.len()
                    )));
                }
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("uploaded plane"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    texture.as_image_copy(),
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * channels * bytes),
                        rows_per_image: Some(height),
                    },
                    texture.size(),
                );
                Ok(Plane::whole(texture))
            };
        use wgpu::TextureFormat as F;
        let (luma_format, chroma_format) = if wide {
            (F::R16Unorm, F::Rg16Unorm)
        } else {
            (F::R8Unorm, F::Rg8Unorm)
        };
        let planes = Planes {
            luma: plane(&planes[0], w, h, 1, luma_format)?,
            chroma: plane(&planes[1], cw, ch, 2, chroma_format)?,
        };
        Ok(FrameLease::new(
            info,
            planes,
            ImportPath::Upload,
            Vec::new(),
        ))
    }

    /// Lets the platform drop the texture wrappers of frames already given back (CoreVideo's texture cache on macOS;
    /// nothing to do on Windows, whose shared textures are pooled).
    pub fn flush(&self) {
        #[cfg(target_os = "macos")]
        self.inner.flush();
    }

    /// Windows' D3D11 bridge, for what goes the other way: a frame exported to the encoder (`D3d11Bridge::export_slot`,
    /// `export_frame`).
    #[cfg(windows)]
    pub fn d3d11(&self) -> &d3d11::D3d11Bridge {
        &self.inner
    }

    /// The device the decoder must decode on, as a raw COM pointer with one reference of its own for one decoder
    /// (Windows: the bridge's D3D11 device); `None` where the decoder makes its own (macOS' VideoToolbox).
    pub fn decoder_device(&self) -> Option<*mut std::ffi::c_void> {
        #[cfg(target_os = "macos")]
        return None;
        #[cfg(windows)]
        return Some(self.inner.decoder_device());
    }
}

/// How many leases exist now: imported and not yet dropped after their GPU work. A bounded pipeline keeps this
/// bounded; a leak shows here first.
pub fn live_leases() -> usize {
    LIVE_LEASES.load(Ordering::Relaxed)
}

/// Gives back what a closed project leaves committed in the process: on Windows the decoding device's driver memory
/// when no bridge is on it ([`d3d11::trim_if_idle`]) and the heaps' free pages ([`decommit_free_heap_pages`]);
/// macOS keeps nothing to give back. For after a closed project's last lease was dropped, which is after its device
/// was polled.
pub fn trim_after_close() {
    #[cfg(windows)]
    {
        d3d11::trim_if_idle();
        decommit_free_heap_pages();
    }
}

/// Asks Windows to decommit the free pages of every heap of the process now (`HeapOptimizeResources`). Windows does
/// so by itself within ~3 s; until then what a closed project freed stays committed (70-90 MB after a 1080x1920
/// project played).
#[cfg(windows)]
fn decommit_free_heap_pages() {
    use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
    use windows::Win32::System::SystemServices::{
        HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
    };
    let info = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
        Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
        Flags: 0,
    };
    // SAFETY: no heap handle asks for every heap of the process; `info` is the structure this class takes.
    let result = unsafe {
        HeapSetInformation(
            None,
            HeapOptimizeResources,
            Some((&raw const info).cast()),
            std::mem::size_of::<HEAP_OPTIMIZE_RESOURCES_INFORMATION>(),
        )
    };
    // a failure only leaves the pages to Windows' own decommit, but says so in the log
    if let Err(error) = result {
        eprintln!("[rust-diag] heap_decommit_failed {error}");
    }
}

/// The two planes of a 4:2:0 frame (NV12 / P010 layout) on the engine's device.
pub struct Planes {
    /// Full-size luma: viewed as `R8Unorm` (NV12) or `R16Unorm` (P010).
    pub luma: Plane,
    /// Half-size interleaved CbCr: viewed as `Rg8Unorm` or `Rg16Unorm`.
    pub chroma: Plane,
}

/// One plane of a frame: a texture of its own (macOS: a Metal texture per plane of the `CVPixelBuffer`), or one plane
/// of a two-plane texture (Direct3D 12: an NV12 or P010 resource, viewed plane by plane), and how to view it.
pub struct Plane {
    pub texture: wgpu::Texture,
    /// `All` for a texture of its own, `Plane0` / `Plane1` for a plane of a two-plane texture.
    pub aspect: wgpu::TextureAspect,
    /// The format a view of the plane has (the texture's own for a texture of its own).
    pub format: wgpu::TextureFormat,
    pub width: u32,
    pub height: u32,
}

impl Plane {
    /// A plane that is a texture of its own.
    pub fn whole(texture: wgpu::Texture) -> Self {
        Self {
            aspect: wgpu::TextureAspect::All,
            format: texture.format(),
            width: texture.width(),
            height: texture.height(),
            texture,
        }
    }

    /// A view of the plane, for sampling or drawing into.
    pub fn view(&self) -> wgpu::TextureView {
        self.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            aspect: self.aspect,
            ..Default::default()
        })
    }

    /// The plane's size.
    pub fn size(&self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        }
    }
}

/// A decoded frame on the GPU and what keeps it valid.
pub struct FrameLease {
    pub info: FrameInfo,
    pub planes: Planes,
    /// How the frame reached the GPU, for the Performance Inspector.
    pub path: ImportPath,
    // Held for its Drop: the platform wrappers and the decoder's frame.
    _keep_alive: Vec<Box<dyn Any + Send>>,
}

/// The tiers of plan 4.1: a direct import, a GPU-to-GPU copy, an explicit upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPath {
    ZeroCopy,
    /// One copy on the GPU into a texture shared with the engine's device (Windows' D3D11VA decode, `d3d11`).
    GpuCopy,
    /// An explicit upload from memory: a frame the software decoder decoded, for a stream the hardware decoder refuses.
    Upload,
}

impl FrameLease {
    pub(crate) fn new(
        info: FrameInfo,
        planes: Planes,
        path: ImportPath,
        keep_alive: Vec<Box<dyn Any + Send>>,
    ) -> Self {
        LIVE_LEASES.fetch_add(1, Ordering::Relaxed);
        Self {
            info,
            planes,
            path,
            _keep_alive: keep_alive,
        }
    }

    /// Gives the lease back once the GPU has finished the work submitted so far: the lease moves into the queue's
    /// completion callback and is dropped there (wgpu runs it from a `poll` after the GPU signalled completion).
    pub fn retire(self, queue: &wgpu::Queue) {
        queue.on_submitted_work_done(move || drop(self));
    }

    /// Like [`Self::retire`], but once the GPU has finished, the textures are dropped and what the lease kept alive
    /// (the decoder's frame, or an encoder's surface the GPU was writing) is handed to `done`: that is how an encoder
    /// gets its buffer back only after the GPU's last write to it.
    pub fn retire_with(
        mut self,
        queue: &wgpu::Queue,
        done: impl FnOnce(Vec<Box<dyn Any + Send>>) + Send + 'static,
    ) {
        queue.on_submitted_work_done(move || {
            let kept = std::mem::take(&mut self._keep_alive);
            drop(self);
            done(kept);
        });
    }
}

impl Drop for FrameLease {
    fn drop(&mut self) {
        // Fields drop in declaration order after this: the textures first, then the platform wrappers and the
        // decoder's frame they point into.
        LIVE_LEASES.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Debug)]
pub struct ImportError(pub String);

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}
