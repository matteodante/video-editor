//! Windows' export ring once the D3D12 device is removed (a driver fault, a GPU reset): every fence of the device reads
//! `u64::MAX`, which must fail the frames in flight, not complete them. A test binary of its own: D3D12 keeps one device
//! per adapter in a process, so the removal takes every device of the process with it.
#![cfg(windows)]

use editor_gpu::device::Gpu;
use editor_gpu::interop::d3d11::D3d11Bridge;
use editor_types::{NativeSurface, PixelFormat};
use std::ffi::c_void;
use wgpu_hal::api::Dx12;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D12::ID3D12Device5;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_P010, DXGI_SAMPLE_DESC};
use windows::core::Interface;

/// Removes wgpu's D3D12 device as a driver fault does (`ID3D12Device5::RemoveDevice`): every fence of the device then
/// reads `u64::MAX`.
fn remove_device(device: &wgpu::Device) {
    // SAFETY: only puts the device in the removed state.
    unsafe {
        device
            .as_hal::<Dx12>()
            .expect("a DX12 device")
            .raw_device()
            .cast::<ID3D12Device5>()
            .expect("ID3D12Device5")
            .RemoveDevice();
    }
}

/// A P010 frame of the bridge's D3D11 device standing in for the encoder's (data[0] its texture, data[1] its slice).
struct Target {
    data: [*mut c_void; 2],
    _texture: ID3D11Texture2D,
}

// SAFETY: a COM texture of the multithread-protected device.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}

// SAFETY: raw() points at data[0] and data[1] as a D3D11 frame's do, valid while the target is.
unsafe impl NativeSurface for Target {
    fn raw(&self) -> *mut c_void {
        self.data.as_ptr() as *mut c_void
    }
}

#[test]
fn a_removed_device_fails_the_frames_in_flight_instead_of_completing_them() {
    let gpu = Gpu::new(false).expect("the GPU");
    let bridge = D3d11Bridge::new(&gpu.adapter, &gpu.device, &gpu.queue).expect("the bridge");
    let size = (64, 64);
    let mut ring = bridge
        .export_ring(PixelFormat::P010, size, 2)
        .expect("an export ring");
    // SAFETY: decoder_device hands over one reference of the bridge's D3D11 device; the texture is a plain one of it.
    let target = unsafe {
        let d3d11 = ID3D11Device::from_raw(bridge.decoder_device());
        let mut texture = None;
        d3d11
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: size.0,
                    Height: size.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_P010,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: 0,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                },
                None,
                Some(&mut texture),
            )
            .expect("a P010 texture");
        let texture: ID3D11Texture2D = texture.expect("a texture");
        Target {
            data: [texture.as_raw(), std::ptr::null_mut()],
            _texture: texture,
        }
    };

    let k = ring.begin().expect("a slot");
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let view = ring.planes(k).luma.texture.create_view(&Default::default());
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("luma"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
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
    }
    let rendered = ring.submit(encoder.finish()).expect("the render submitted");
    let copied = ring.copy(k, rendered).expect("the copy queued");
    ring.wait_copied(copied).expect("the copy done");
    let ready = ring
        .to_encoder(k, &target)
        .expect("the read into the target queued");

    remove_device(&gpu.device);

    let waited = ready.wait();
    assert!(
        waited.is_err(),
        "the encoder was told its frame is ready on a removed device"
    );
    assert!(
        ring.begin().is_err(),
        "the ring took a frame on a removed device"
    );
    // its drop must return: every fence of a removed device has passed, and nothing runs on it any more
    drop(ring);
}
