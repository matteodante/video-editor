use editor_gpu::color::{ChromaFilter, Conversion, YuvToLinear, reference_pixel};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::working::WorkingFormat;
use editor_types::{
    ColorInfo, FrameInfo, Matrix, PixelFormat, Primaries, Range, Rational, Transfer,
};

#[test]
fn stacked_alpha_clamps_420_bilinear_chroma_at_rgb_seam() {
    let gpu = Gpu::new(true).expect("the GPU");
    let importer = Importer::new(&gpu).expect("importer");
    let yuv = YuvToLinear::new(&gpu.device, WorkingFormat::Float32);

    let color = ColorInfo {
        primaries: Primaries::Bt709,
        transfer: Transfer::Bt709,
        matrix: Matrix::Bt709,
        range: Range::Limited,
    };
    let mut conv = Conversion::display_referred(PixelFormat::Nv12, color).expect("conversion");
    assert_eq!(conv.chroma, ChromaFilter::Bilinear);
    conv.stacked_alpha = true;

    // In-gamut saturated red-orange in the RGB half (Cr far from neutral 128) and neutral gray in the alpha half.
    let (rgb_y, rgb_cb, rgb_cr) = (110u8, 85u8, 200u8);
    let alpha_y = 235u8;
    let expected_rgb = reference_pixel(&conv, rgb_y.into(), rgb_cb.into(), rgb_cr.into());
    let expected_alpha = (f64::from(alpha_y) - 16.0) / 219.0;

    for patch_h in [2u32, 4u32] {
        let w = 4u32;
        let h = 2 * patch_h;
        let info = FrameInfo {
            pts: 0,
            time_base: Rational::new(1, 30).expect("rate"),
            width: w,
            height: h,
            format: PixelFormat::Nv12,
            color,
        };

        let mut luma = vec![rgb_y; (w * patch_h) as usize];
        luma.extend(std::iter::repeat_n(alpha_y, (w * patch_h) as usize));

        let chroma_w = w / 2;
        let chroma_half_h = patch_h / 2;
        let mut chroma = Vec::with_capacity((w * patch_h) as usize);
        for _ in 0..(chroma_w * chroma_half_h) {
            chroma.push(rgb_cb);
            chroma.push(rgb_cr);
        }
        for _ in 0..(chroma_w * chroma_half_h) {
            chroma.push(128);
            chroma.push(128);
        }

        let lease = importer
            .upload(&gpu.device, &gpu.queue, &[luma, chroma], info)
            .expect("upload");
        let out = YuvToLinear::output_texture(
            &gpu.device,
            &info,
            WorkingFormat::Float32,
            wgpu::TextureUsages::COPY_SRC,
        );
        let bytes_per_row = (w * 16).div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stacked alpha seam readback"),
            size: u64::from(bytes_per_row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        yuv.encode(&gpu.device, &mut enc, &lease.planes, &conv, &out);
        enc.copy_texture_to_buffer(
            out.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            out.size(),
        );
        gpu.queue.submit([enc.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());

        let mapped = readback.slice(..).get_mapped_range().expect("mapped");
        let pixel = |x: u32, y: u32| -> [f32; 4] {
            let off = (y * bytes_per_row + x * 16) as usize;
            [0, 1, 2, 3].map(|k| {
                f32::from_le_bytes(mapped[off + k * 4..off + k * 4 + 4].try_into().unwrap())
            })
        };

        // Row patch_h - 1 sits directly above the alpha half and must not blend neutral chroma from it.
        for x in 0..w {
            let seam = pixel(x, patch_h - 1);
            let top = pixel(x, 0);
            for c in 0..3 {
                assert!(
                    (f64::from(seam[c]) - expected_rgb[c]).abs() < 1e-4,
                    "patch_h={patch_h} seam ({x}, {}) ch {c}: got {}, expected {} (top={})",
                    patch_h - 1,
                    seam[c],
                    expected_rgb[c],
                    top[c],
                );
                assert!(
                    (seam[c] - top[c]).abs() < 1e-5,
                    "patch_h={patch_h} seam ({x}, {}) ch {c} diverged from row 0: {} vs {}",
                    patch_h - 1,
                    seam[c],
                    top[c],
                );
            }
            let alpha_px = pixel(x, patch_h);
            for (c, &val) in alpha_px.iter().enumerate().take(3) {
                assert!(
                    (f64::from(val) - expected_alpha).abs() < 1e-4,
                    "patch_h={patch_h} alpha ({x}, {patch_h}) ch {c}: got {val}, expected {expected_alpha}",
                );
            }
        }
        drop(mapped);
        readback.unmap();
        lease.retire(&gpu.queue);
    }
}
