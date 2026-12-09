use editor_types::FrameInfo;
use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_os = "macos")]
pub mod corevideo;
#[cfg(windows)]
pub mod d3d11;

#[cfg(windows)]
pub use d3d11::OwnedD3d11Device;

static LIVE_LEASES: AtomicUsize = AtomicUsize::new(0);

pub struct Importer {
    #[cfg(target_os = "macos")]
    inner: corevideo::CoreVideoImporter,
    #[cfg(windows)]
    inner: d3d11::D3d11Bridge,
    upload_pool: crate::pool::TexturePool,
}

impl Importer {
    pub fn new(gpu: &crate::device::Gpu) -> Result<Self, ImportError> {
        #[cfg(target_os = "macos")]
        let inner = corevideo::CoreVideoImporter::new(&gpu.device)?;
        #[cfg(windows)]
        let inner = d3d11::D3d11Bridge::new(&gpu.adapter, &gpu.device, &gpu.queue)?;
        Ok(Self {
            inner,
            upload_pool: crate::pool::TexturePool::with_budget_bytes(128 * 1024 * 1024),
        })
    }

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
                let pooled = self.upload_pool.take(
                    device,
                    "uploaded plane",
                    (width, height),
                    format,
                    wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                );
                queue.write_texture(
                    pooled.texture().as_image_copy(),
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * channels * bytes),
                        rows_per_image: Some(height),
                    },
                    pooled.texture().size(),
                );
                let plane = Plane::whole(pooled.texture().clone());
                Ok((plane, pooled))
            };
        use wgpu::TextureFormat as F;
        let (luma_format, chroma_format) = if wide {
            if device
                .features()
                .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
            {
                (F::R16Unorm, F::Rg16Unorm)
            } else {
                (F::R16Uint, F::Rg16Uint)
            }
        } else {
            (F::R8Unorm, F::Rg8Unorm)
        };
        let (luma, luma_pooled) = plane(&planes[0], w, h, 1, luma_format)?;
        let (chroma, chroma_pooled) = plane(&planes[1], cw, ch, 2, chroma_format)?;
        let planes = Planes { luma, chroma };
        Ok(FrameLease::new(
            info,
            planes,
            ImportPath::Upload,
            vec![Box::new(luma_pooled), Box::new(chroma_pooled)],
        ))
    }

    pub fn flush(&self) {
        #[cfg(target_os = "macos")]
        self.inner.flush();
    }

    pub fn trim_decoder_memory(&self) {
        #[cfg(windows)]
        self.inner.trim_decoder_memory();
    }

    #[cfg(windows)]
    pub fn d3d11(&self) -> &d3d11::D3d11Bridge {
        &self.inner
    }

    #[cfg(windows)]
    pub fn decoder_device(&self) -> Option<OwnedD3d11Device> {
        Some(self.inner.decoder_device())
    }
}

pub fn live_leases() -> usize {
    LIVE_LEASES.load(Ordering::Relaxed)
}

pub fn poll_and_trim_after_close(device: Option<wgpu::Device>) {
    if let Some(device) = device {
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        drop(device);
    }
    #[cfg(windows)]
    {
        d3d11::trim_if_idle();
        decommit_free_heap_pages();
    }
}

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
    if let Err(error) = result {
        eprintln!("[rust-diag] heap_decommit_failed {error}");
    }
}

pub struct Planes {
    pub luma: Plane,
    pub chroma: Plane,
}

pub struct Plane {
    pub texture: wgpu::Texture,
    pub aspect: wgpu::TextureAspect,
    pub format: wgpu::TextureFormat,
    pub width: u32,
    pub height: u32,
}

impl Plane {
    pub fn whole(texture: wgpu::Texture) -> Self {
        Self {
            aspect: wgpu::TextureAspect::All,
            format: texture.format(),
            width: texture.width(),
            height: texture.height(),
            texture,
        }
    }

    pub fn view(&self) -> wgpu::TextureView {
        self.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            aspect: self.aspect,
            ..Default::default()
        })
    }

    pub fn size(&self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        }
    }
}

pub struct FrameLease {
    pub info: FrameInfo,
    pub planes: Planes,
    pub path: ImportPath,
    _keep_alive: Vec<Box<dyn Any + Send>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPath {
    ZeroCopy,
    GpuCopy,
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

    pub fn retire(self, queue: &wgpu::Queue) {
        queue.on_submitted_work_done(move || drop(self));
    }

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
