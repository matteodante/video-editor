use super::*;
use crate::device::Gpu;

fn half_to_f32(h: u16) -> f32 {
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

fn picture(gpu: &Gpu, (w, h): (u32, u32), rgba: &[u8]) -> wgpu::Texture {
    let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        t.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        t.size(),
    );
    t
}

fn canvas(gpu: &Gpu, (w, h): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("canvas"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn codes(gpu: &Gpu, canvas: &wgpu::Texture, mut encoder: wgpu::CommandEncoder) -> Vec<u8> {
    let (w, h) = (canvas.width(), canvas.height());
    let texel = if canvas.format() == wgpu::TextureFormat::Rgba32Float {
        16
    } else {
        8
    };
    let row = (w * texel).next_multiple_of(256);
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        canvas.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        canvas.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let bytes = slice.get_mapped_range().expect("mapped").to_vec();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w * 4 {
            let v = if texel == 16 {
                let at = (y * row + x * 4) as usize;
                f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
            } else {
                let at = (y * row + x * 2) as usize;
                half_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
            };
            out.push((v * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn stored(gpu: &Gpu, canvas: &wgpu::Texture, mut encoder: wgpu::CommandEncoder) -> Vec<f32> {
    let (w, h) = (canvas.width(), canvas.height());
    let texel = match canvas.format() {
        wgpu::TextureFormat::Rgba32Float => 16,
        wgpu::TextureFormat::Rgba16Float => 8,
        wgpu::TextureFormat::Rgba8Unorm => 4,
        f => panic!("{f:?}"),
    };
    let row = (w * texel).next_multiple_of(256);
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        canvas.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        canvas.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let bytes = slice.get_mapped_range().expect("mapped").to_vec();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w * 4 {
            out.push(if texel == 16 {
                let at = (y * row + x * 4) as usize;
                f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
            } else if texel == 8 {
                let at = (y * row + x * 2) as usize;
                half_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
            } else {
                f32::from(bytes[(y * row + x) as usize]) / 255.0
            });
        }
    }
    out
}

#[test]
fn a_picture_kept_in_half_floats_preserves_sub_8bit_precision() {
    let gpu = Gpu::new(true).expect("the GPU");
    let size = (4, 1);
    let rgba = [255u8, 255, 255, 255].repeat(4);
    let pic = picture(&gpu, size, &rgba);
    let view = Picture::from_view(pic.create_view(&Default::default()));
    let compositor = Compositor::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
    );
    let mut placement = whole(size);
    let exact_alpha = 128.5 / 255.0;
    placement.opacity = exact_alpha;
    let layers = [(placement, &view)];
    let half = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture (half)"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.encode_picture(&gpu.device, &mut encoder, &half, &layers);
    let straight = stored(&gpu, &half, encoder);
    let out_alpha = straight[3];
    assert!(
        (out_alpha - exact_alpha).abs() < 0.001,
        "expected half-float opacity ~{exact_alpha}, got {out_alpha}"
    );
    assert!(
        (out_alpha * 255.0 - 128.0).abs() > 0.25 && (out_alpha * 255.0 - 129.0).abs() > 0.25,
        "opacity should not be quantized to 8-bit steps: {out_alpha}"
    );
    assert!((straight[0] - 1.0).abs() < 0.002);
}

fn whole(size: (u32, u32)) -> LayerPlacement {
    LayerPlacement {
        to_layer: IDENTITY,
        media: [0.0, 0.0, size.0 as f32, size.1 as f32],
        viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    }
}

#[test]
fn a_placed_layer_matches_the_same_layer_composited_alone() {
    let gpu = Gpu::new(true).expect("the GPU");
    let rgba: Vec<u8> = (0..64u8)
        .flat_map(|i| [i * 4, 255 - i * 3, i.wrapping_mul(37), 40 + i * 3])
        .collect();
    let pic = picture(&gpu, (8, 8), &rgba);
    let view = Picture::from_view(pic.create_view(&Default::default()));
    let compositor = Compositor::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
    );
    let mut placement = whole((8, 8));
    placement.to_layer = [0.45, 0.05, -0.7, -0.05, 0.45, -0.3];
    placement.opacity = 0.6;
    let size = (20, 14);
    let composited = canvas(&gpu, size, wgpu::TextureFormat::Rgba16Float);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.encode_picture_layers(
        &gpu.device,
        &mut encoder,
        &composited,
        &[(placement.clone(), &view, None)],
    );
    let composited = stored(&gpu, &composited, encoder);
    let placed = canvas(&gpu, size, wgpu::TextureFormat::Rgba16Float);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.encode_placed(
        &gpu.device,
        &mut encoder,
        &placed,
        (&placement, &view, None),
    );
    let placed = stored(&gpu, &placed, encoder);
    assert!(
        composited.iter().any(|&v| v > 0.0 && v < 0.6),
        "translucent pixels drawn"
    );
    for (i, (p, c)) in placed.iter().zip(&composited).enumerate() {
        assert!(
            (p - c).abs() <= 1.0 / 1024.0,
            "value {i}: placed {p}, composited {c}"
        );
    }
}

#[test]
fn every_code_comes_back_through_the_canvas() {
    let gpu = Gpu::new(true).expect("the GPU");
    let rgba: Vec<u8> = (0..=255u8)
        .flat_map(|c| [c, 255 - c, c / 2 + 64, 255])
        .collect();
    let pic = picture(&gpu, (256, 1), &rgba);
    let view = Picture::from_view(pic.create_view(&Default::default()));
    for format in [
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureFormat::Rgba32Float,
    ] {
        let target = canvas(&gpu, (256, 1), format);
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode(
            &gpu.device,
            &mut encoder,
            &target,
            [0, 0, 0],
            &[(whole((256, 1)), &view)],
        );
        assert_eq!(codes(&gpu, &target, encoder), rgba, "{format:?}");
    }
}

#[test]
fn the_layer_uniform_is_packed_where_the_shader_reads_it() {
    let source = format!(
        "{FULL_TRIANGLE_WGSL}{}{MASK_COMMON_WGSL}{LAYER_WGSL}{PICTURE_SOURCE_WGSL}",
        blend::BLEND_MODES_WGSL
    );
    let module = wgpu::naga::front::wgsl::parse_str(&source).expect("the layer shader parses");
    let members = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("Layer"))
        .and_then(|(_, t)| match &t.inner {
            wgpu::naga::TypeInner::Struct { members, span } => Some((members.clone(), *span)),
            _ => None,
        })
        .expect("the shader's Layer struct");
    let (members, span) = members;
    let read: Vec<(String, u32)> = members
        .iter()
        .map(|m| (m.name.clone().unwrap_or_default(), m.offset))
        .collect();
    let packed: Vec<(String, u32)> = LAYER_MEMBERS
        .iter()
        .enumerate()
        .map(|(i, name)| ((*name).to_owned(), 16 * i as u32))
        .collect();
    assert_eq!(read, packed);
    let words = layer_words(&whole((4, 2)), 0, (4, 2), false);
    assert_eq!(span as usize, 4 * words.len());
    let mask = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("Mask"))
        .and_then(|(_, t)| match &t.inner {
            wgpu::naga::TypeInner::Struct { members, span } => {
                Some((members.iter().map(|m| m.offset).collect::<Vec<_>>(), *span))
            }
            _ => None,
        })
        .expect("the shader's Mask struct");
    assert_eq!(mask, (vec![0, 16, 32], 4 * MASK_WORDS as u32));
    assert_eq!(&words[20..22], &[4.0, 2.0], "canvas");
}

#[test]
fn a_mip_level_is_the_mean_of_four_premultiplied() {
    let rgba = [255, 255, 255, 255, 0, 0, 0, 255, 255, 0, 0, 128, 0, 0, 0, 0];
    let chain = mip_chain(&rgba, 2, 2);
    assert_eq!(chain.len(), 2);
    let (one, w, h) = &chain[1];
    assert_eq!((*w, *h), (1, 1));
    assert_eq!(one, &vec![153, 102, 102, 160]);
    let row: Vec<u8> = [0u8, 40, 80, 120, 160, 200, 240, 255]
        .iter()
        .flat_map(|&v| [v, v, v, 255])
        .collect();
    let chain = mip_chain(&row, 8, 1);
    assert_eq!(chain[2].0, vec![60, 60, 60, 255, 220, 220, 220, 255]);
    let odd = [10, 10, 10, 255, 20, 20, 20, 255, 200, 200, 200, 255];
    let level = &mip_chain(&odd, 3, 1)[1];
    assert_eq!((level.1, level.2), (2, 1));
    assert_eq!(level.0, vec![13, 13, 13, 255, 155, 155, 155, 255]);
}

#[test]
fn the_viewport_clips_and_the_background_shows() {
    let gpu = Gpu::new(true).expect("the GPU");
    let rgba: Vec<u8> = (0..8 * 4).flat_map(|_| [200u8, 200, 200, 255]).collect();
    let pic = picture(&gpu, (8, 4), &rgba);
    let format = wgpu::TextureFormat::Rgba32Float;
    let target = canvas(&gpu, (8, 4), format);
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let view = Picture::from_view(pic.create_view(&Default::default()));
    let placement = LayerPlacement {
        to_layer: [-1.0, 0.0, 8.0, 0.0, 1.0, 0.0],
        viewport: [2.0, 1.0, 4.0, 2.0],
        ..whole((8, 4))
    };
    compositor.encode(
        &gpu.device,
        &mut encoder,
        &target,
        [32, 32, 32],
        &[(placement, &view)],
    );
    let out = codes(&gpu, &target, encoder);
    for y in 0..4 {
        for x in 0..8 {
            let inside = (2..6).contains(&x) && (1..3).contains(&y);
            let expected = if inside { 200 } else { 32 };
            assert_eq!(out[(y * 8 + x) * 4], expected, "pixel ({x}, {y})");
            assert_eq!(out[(y * 8 + x) * 4 + 3], 255, "alpha ({x}, {y})");
        }
    }
}

#[test]
fn a_multiply_layer_multiplies_what_is_under_it_and_not_the_background() {
    let gpu = Gpu::new(true).expect("the GPU");
    let format = wgpu::TextureFormat::Rgba32Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let flat = |c: u8| picture(&gpu, (4, 1), &[c, c, c, 255].repeat(4));
    let (under, top) = (flat(200), flat(100));
    let (under_view, top_view) = (
        Picture::from_view(under.create_view(&Default::default())),
        Picture::from_view(top.create_view(&Default::default())),
    );
    let multiply = LayerPlacement {
        blend_mode: blend_index("multiply").unwrap(),
        ..whole((4, 1))
    };
    let target = canvas(&gpu, (4, 1), format);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.encode(
        &gpu.device,
        &mut encoder,
        &target,
        [50, 50, 50],
        &[(whole((4, 1)), &under_view), (multiply.clone(), &top_view)],
    );
    assert_eq!(codes(&gpu, &target, encoder)[0], 78);
    let target = canvas(&gpu, (4, 1), format);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.encode(
        &gpu.device,
        &mut encoder,
        &target,
        [50, 50, 50],
        &[(multiply, &top_view)],
    );
    assert_eq!(codes(&gpu, &target, encoder)[0], 100);
}

#[test]
fn normal_layers_blended_in_place_match_the_round_trip() {
    let gpu = Gpu::new(true).expect("the GPU");
    let size = (61, 37);
    let blended = Compositor::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
    );
    assert!(
        blended.over.is_some(),
        "the accumulator blends on this device"
    );
    let round_trip = Compositor::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
    )
    .without_blending();
    // Translucent, unevenly coloured pictures, a coverage picture with every level, and a turned, scaled layer.
    let mut seed = 0x9e37_79b9_u32;
    let mut noise = |n: usize| -> Vec<u8> {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 24) as u8
            })
            .collect()
    };
    let pixels = (size.0 * size.1) as usize;
    let textures: Vec<wgpu::Texture> = (0..5)
        .map(|_| picture(&gpu, size, &noise(pixels * 4)))
        .collect();
    let pictures: Vec<Picture> = textures
        .iter()
        .map(|t| Picture::from_view(t.create_view(&Default::default())))
        .collect();
    let coverage = picture(&gpu, size, &noise(pixels * 4));
    let coverage = Picture::from_view(coverage.create_view(&Default::default()));
    let (sin, cos) = 0.4f32.sin_cos();
    let (scale, o) = (0.8f32, [9.5f32, -4.25f32]);
    let turned = LayerPlacement {
        to_layer: [
            cos / scale,
            sin / scale,
            -(cos * o[0] + sin * o[1]) / scale,
            -sin / scale,
            cos / scale,
            -(-sin * o[0] + cos * o[1]) / scale,
        ],
        opacity: 0.7,
        ..whole(size)
    };
    let mode = |name: &str, opacity: f32| LayerPlacement {
        blend_mode: blend_index(name).unwrap(),
        opacity,
        ..whole(size)
    };
    // Normal runs at the start, between and at the end, broken by modes that read the backdrop.
    let layers: Vec<(LayerPlacement, &Picture, Option<&Picture>)> = vec![
        (whole(size), &pictures[0], None),
        (turned.clone(), &pictures[1], Some(&coverage)),
        (mode("multiply", 0.8), &pictures[2], None),
        (turned, &pictures[3], None),
        (mode("normal", 0.5), &pictures[4], Some(&coverage)),
        (mode("screen", 1.0), &pictures[1], Some(&coverage)),
        (mode("normal", 0.9), &pictures[2], None),
    ];
    let render = |compositor: &Compositor, background: Option<[u8; 3]>| {
        let target = canvas(&gpu, size, wgpu::TextureFormat::Rgba16Float);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        match background {
            Some(b) => compositor.encode_layers(&gpu.device, &mut encoder, &target, b, &layers),
            None => compositor.encode_picture_layers(&gpu.device, &mut encoder, &target, &layers),
        }
        stored(&gpu, &target, encoder)
    };
    for background in [Some([30, 60, 90]), None] {
        let (a, b) = (
            render(&blended, background),
            render(&round_trip, background),
        );
        let differing = a
            .iter()
            .zip(&b)
            .filter(|(x, y)| x.to_bits() != y.to_bits())
            .count();
        let worst = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert_eq!(
            differing,
            0,
            "{background:?}: {differing} of {} channels differ, by up to {worst}",
            a.len()
        );
    }
}

#[test]
fn super_whites_survive_both_compositing_paths_in_float32_only() {
    let gpu = Gpu::new(true).expect("the GPU");
    let size = (4, 1);
    let flat = |format: wgpu::TextureFormat, value: f32| {
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flat picture"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let texel: Vec<u8> = if format == wgpu::TextureFormat::Rgba32Float {
            [value, value, value, 1.0]
                .iter()
                .flat_map(|c| c.to_le_bytes())
                .collect()
        } else {
            [value, value, value, 1.0]
                .iter()
                .flat_map(|c| f32_to_f16_bits(*c).to_le_bytes())
                .collect()
        };
        let bytes = texel.repeat((size.0 * size.1) as usize);
        gpu.queue.write_texture(
            t.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * texel.len() as u32),
                rows_per_image: Some(size.1),
            },
            t.size(),
        );
        Picture::from_view(t.create_view(&Default::default()))
    };
    let half = LayerPlacement {
        opacity: 0.5,
        ..whole(size)
    };
    let dodge = LayerPlacement {
        blend_mode: blend_index("linear-dodge").unwrap(),
        ..whole(size)
    };
    // Grey, a 4.0 layer at half opacity over it (2.25), a 0.25 layer in Linear Dodge (2.5 unclamped, 1.0 clamped),
    // the 4.0 layer at half opacity again: normal runs before and after a mode that reads the accumulator.
    for (format, working, dodged) in [
        (
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            2.5,
        ),
        (
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            1.0,
        ),
    ] {
        let top = 0.5 * 4.0 + 0.5 * dodged;
        let (grey, white, quarter) = (flat(format, 0.5), flat(format, 4.0), flat(format, 0.25));
        let blended = Compositor::new(&gpu.device, format, working);
        assert!(
            blended.over.is_some(),
            "the accumulator blends on this device"
        );
        let round_trip = Compositor::new(&gpu.device, format, working).without_blending();
        for (path, compositor) in [("in place", &blended), ("round trip", &round_trip)] {
            let draw = |layers: &[(LayerPlacement, &Picture, Option<&Picture>)]| {
                let target = canvas(&gpu, size, format);
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                compositor.encode_picture_layers(&gpu.device, &mut encoder, &target, layers);
                stored(&gpu, &target, encoder)[..4].to_vec()
            };
            let over = draw(&[(whole(size), &grey, None), (half.clone(), &white, None)]);
            assert_eq!(
                over,
                [2.25, 2.25, 2.25, 1.0],
                "{working:?} {path}: 4.0 at half over grey"
            );
            let all = draw(&[
                (whole(size), &grey, None),
                (half.clone(), &white, None),
                (dodge.clone(), &quarter, None),
                (half.clone(), &white, None),
            ]);
            assert!(
                all[..3].iter().all(|c| (c - top).abs() <= 1e-5) && all[3] == 1.0,
                "{working:?} {path}: {all:?}, want {top} (Linear Dodge giving {dodged})"
            );
        }
    }
}

fn f32_to_f16_bits(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if frac == 0 { 0 } else { 1 };
    }
    let exp16 = exp - 127 + 15;
    if exp16 >= 31 {
        return sign | 0x7c00;
    }
    if exp16 <= 0 {
        if exp16 < -10 {
            return sign;
        }
        let mant = (frac | 0x80_0000) >> (14 - exp16);
        return sign | (mant as u16);
    }
    sign | ((exp16 as u16) << 10) | ((frac >> 13) as u16)
}

fn picture_f16(gpu: &Gpu, (w, h): (u32, u32), pixels: &[[f32; 4]]) -> wgpu::Texture {
    let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture_f16"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let row_bytes = (w as usize) * 8;
    let padded = row_bytes.div_ceil(256) * 256;
    let mut raw = vec![0u8; padded * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let p = pixels[y * w as usize + x];
            for (c, &v) in p.iter().enumerate() {
                let off = y * padded + x * 8 + c * 2;
                raw[off..off + 2].copy_from_slice(&f32_to_f16_bits(v).to_le_bytes());
            }
        }
    }
    gpu.queue.write_texture(
        t.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(padded as u32),
            rows_per_image: Some(h),
        },
        t.size(),
    );
    t
}

fn composite_pair_f32(gpu: &Gpu, base_px: [f32; 4], top_px: [f32; 4], mode: &str) -> [f32; 4] {
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let base_tex = picture_f16(gpu, (2, 2), &[base_px; 4]);
    let top_tex = picture_f16(gpu, (2, 2), &[top_px; 4]);
    let base_pic = Picture::from_view(base_tex.create_view(&Default::default()));
    let top_pic = Picture::from_view(top_tex.create_view(&Default::default()));
    let top_place = LayerPlacement {
        blend_mode: blend_index(mode).expect("blend mode"),
        ..whole((2, 2))
    };
    let target = canvas(gpu, (2, 2), format);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.encode_picture(
        &gpu.device,
        &mut encoder,
        &target,
        &[(whole((2, 2)), &base_pic), (top_place, &top_pic)],
    );
    let out = stored(gpu, &target, encoder);
    [out[0], out[1], out[2], out[3]]
}

#[test]
fn comp1_dissolve_blend_mode_dithers_binary_pixels_by_alpha() {
    let gpu = Gpu::new(true).expect("the GPU");
    let size = (16, 16);
    let count = (size.0 * size.1) as usize;
    let format = wgpu::TextureFormat::Rgba32Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let black = picture(&gpu, size, &[0u8, 0, 0, 255].repeat(count));
    let white = picture(&gpu, size, &[255u8, 255, 255, 255].repeat(count));
    let black_view = Picture::from_view(black.create_view(&Default::default()));
    let white_view = Picture::from_view(white.create_view(&Default::default()));
    let dissolve = LayerPlacement {
        opacity: 0.5,
        blend_mode: blend_index("dissolve").unwrap(),
        ..whole(size)
    };
    let target = canvas(&gpu, size, format);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.encode(
        &gpu.device,
        &mut encoder,
        &target,
        [0, 0, 0],
        &[(whole(size), &black_view), (dissolve, &white_view)],
    );
    let out = codes(&gpu, &target, encoder);
    let mut whites = 0usize;
    let mut blacks = 0usize;
    for i in 0..count {
        let r = out[i * 4];
        assert!(
            r == 0 || r == 255,
            "dissolve pixel {i} must be binary 0 or 255, got {r}"
        );
        if r == 255 {
            whites += 1;
        } else {
            blacks += 1;
        }
    }
    assert!(
        whites > count / 4 && blacks > count / 4,
        "expected ~50% dither split, got {whites} white / {blacks} black"
    );
}

#[test]
fn comp2_blend_modes_match_w3c_ae_and_avoid_nan() {
    let gpu = Gpu::new(true).expect("the GPU");

    // ColorDodge: base == 0 MUST return 0 even when layer == 1
    let cd = composite_pair_f32(
        &gpu,
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        "color-dodge",
    );
    assert!(
        cd[0].abs() < 0.005,
        "ColorDodge(0, 1) must be 0 per W3C/AE, got {:?}",
        cd
    );

    // ColorBurn: base == 1 MUST return 1 even when layer == 0
    let cb = composite_pair_f32(
        &gpu,
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        "color-burn",
    );
    assert!(
        (cb[0] - 1.0).abs() < 0.005,
        "ColorBurn(1, 0) must be 1 per W3C/AE, got {:?}",
        cb
    );

    // VividLight inherits ColorDodge(0, 1) == 0 and ColorBurn(1, 0) == 1
    let vl_dodge = composite_pair_f32(
        &gpu,
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        "vivid-light",
    );
    assert!(
        vl_dodge[0].abs() < 0.005,
        "VividLight(0, 1) must be 0, got {:?}",
        vl_dodge
    );
    let vl_burn = composite_pair_f32(
        &gpu,
        [1.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        "vivid-light",
    );
    assert!(
        (vl_burn[0] - 1.0).abs() < 0.005,
        "VividLight(1, 0) must be 1, got {:?}",
        vl_burn
    );

    // SoftLight W3C polynomial branch for base <= 0.25:
    // D(0.1) = ((16*0.1 - 12)*0.1 + 4)*0.1 = 0.296
    // B(0.1, 0.8) = 0.1 + (2*0.8 - 1)*(0.296 - 0.1) = 0.2176
    let sl = composite_pair_f32(
        &gpu,
        [0.1, 0.1, 0.1, 1.0],
        [0.8, 0.8, 0.8, 1.0],
        "soft-light",
    );
    assert!(
        (sl[0] - 0.2176).abs() < 0.003,
        "SoftLight(0.1, 0.8) must use W3C polynomial (~0.2176), got {}",
        sl[0]
    );

    // SoftLight on negative Rgba16Float base must never produce NaN
    let sl_neg = composite_pair_f32(
        &gpu,
        [-0.5, -0.2, 0.1, 1.0],
        [0.8, 0.8, 0.8, 1.0],
        "soft-light",
    );
    for (c, v) in sl_neg.iter().enumerate() {
        assert!(
            v.is_finite(),
            "SoftLight negative base channel {c} produced non-finite {v}"
        );
    }

    // W3C Color: SetLum(layer, Lum(base))
    // base = (0.2, 0.6, 0.4) -> Lum = 0.458; layer = (0.9, 0.2, 0.1) -> Lum = 0.399
    // d = +0.059 -> (0.959, 0.259, 0.159)
    let col = composite_pair_f32(&gpu, [0.2, 0.6, 0.4, 1.0], [0.9, 0.2, 0.1, 1.0], "color");
    assert!(
        (col[0] - 0.959).abs() < 0.01
            && (col[1] - 0.259).abs() < 0.01
            && (col[2] - 0.159).abs() < 0.01,
        "Color blend must match W3C SetLum(layer, Lum(base)), got {:?}",
        col
    );

    // W3C Hue: SetLum(SetSat(layer, Sat(base)), Lum(base))
    // base = (0.8, 0.4, 0.2) -> Sat = 0.6, Lum = 0.498
    // layer = (0.2, 0.3, 0.9) -> SetSat = (0.0, 0.0857, 0.6), Lum = 0.1166 -> +0.3814
    // -> (0.3814, 0.4671, 0.9814)
    let hue = composite_pair_f32(&gpu, [0.8, 0.4, 0.2, 1.0], [0.2, 0.3, 0.9, 1.0], "hue");
    assert!(
        (hue[0] - 0.3814).abs() < 0.015
            && (hue[1] - 0.4671).abs() < 0.015
            && (hue[2] - 0.9814).abs() < 0.015,
        "Hue blend must match W3C SetLum/SetSat, got {:?}",
        hue
    );

    // W3C Saturation: SetLum(SetSat(base, Sat(layer)), Lum(base))
    // base = (0.8, 0.4, 0.2) -> Lum = 0.498; layer = (0.2, 0.9, 0.7) -> Sat = 0.7
    // SetSat(base, 0.7) = (0.7, 0.2333, 0.0), Lum = 0.3477 -> +0.1503
    // -> (0.8503, 0.3836, 0.1503)
    let sat = composite_pair_f32(
        &gpu,
        [0.8, 0.4, 0.2, 1.0],
        [0.2, 0.9, 0.7, 1.0],
        "saturation",
    );
    assert!(
        (sat[0] - 0.8503).abs() < 0.015
            && (sat[1] - 0.3836).abs() < 0.015
            && (sat[2] - 0.1503).abs() < 0.015,
        "Saturation blend must match W3C SetLum/SetSat, got {:?}",
        sat
    );

    // Non-separable on out-of-range Rgba16Float must stay finite
    let lum_hdr = composite_pair_f32(
        &gpu,
        [1.5, -0.3, 0.4, 1.0],
        [0.5, 0.5, 0.5, 1.0],
        "luminosity",
    );
    for (c, v) in lum_hdr.iter().enumerate() {
        assert!(
            v.is_finite(),
            "Luminosity HDR channel {c} produced non-finite {v}"
        );
    }
}

#[test]
fn the_four_track_matte_modes_match_the_cpu_oracle_within_one_lsb() {
    use editor_types::layer::TrackMatteMode;
    let gpu = Gpu::new(true).expect("the GPU");
    let size = (16u32, 16u32);
    let n = (size.0 * size.1) as usize;
    // The layer: every colour and alpha step; the matte: a luma ramp across, an alpha ramp down, tinted.
    let layer: Vec<u8> = (0..n)
        .flat_map(|i| {
            let i = i as u32;
            [
                (i * 37 % 256) as u8,
                (i * 11 % 256) as u8,
                (255 - i % 256) as u8,
                (i * 53 % 256) as u8,
            ]
        })
        .collect();
    let matte: Vec<u8> = (0..n)
        .flat_map(|i| {
            let (x, y) = (i as u32 % size.0, i as u32 / size.0);
            let v = (x * 17) as u8;
            [v, v.saturating_add(9), v / 2, (y * 17) as u8]
        })
        .collect();
    let layer_pic =
        Picture::from_view(picture(&gpu, size, &layer).create_view(&Default::default()));
    let matte_pic =
        Picture::from_view(picture(&gpu, size, &matte).create_view(&Default::default()));
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    for mode in TrackMatteMode::ALL {
        let target = canvas(&gpu, size, format);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode_track_matte(
            &gpu.device,
            &mut encoder,
            &target,
            (&layer_pic, &matte_pic),
            mode,
        );
        let got = stored(&gpu, &target, encoder);
        let mut worst = 0.0f64;
        for i in 0..n {
            let c = |k: usize| f64::from(layer[i * 4 + k]) / 255.0;
            let m = |k: usize| f32::from(matte[i * 4 + k]) / 255.0;
            let a = c(3) * f64::from(mode.factor([m(0), m(1), m(2)], m(3)));
            let want = if a <= 0.0 {
                [0.0; 4]
            } else {
                [c(0), c(1), c(2), a]
            };
            for k in 0..4 {
                worst = worst.max((f64::from(got[i * 4 + k]) - want[k]).abs());
            }
        }
        println!("{mode:?}: worst {worst:.2e}");
        assert!(worst <= 1.0 / 255.0, "{mode:?}: {worst} from the oracle");
    }
}

#[test]
fn build_mip_chain_generates_mips_and_still_cache_reuses_converted_picture() {
    let gpu = Gpu::new(true).expect("the GPU");
    let size = (32u32, 32u32);
    // Alternating black and white 1px checkerboard: top mip must average to 0.5 grey.
    let mut rgba = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let source = Picture::upload(&gpu.device, &gpu.queue, &rgba, size);
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);

    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let mipped = compositor.build_mip_chain(&gpu.device, &mut encoder, &source, size);
    gpu.queue.submit([encoder.finish()]);
    assert_eq!(mipped.mip_level_count(), 6);
    assert!(mipped.mip_level_count() > 1);

    // Cache miss before store, hit with identical Picture id after store, miss on different kit_hash.
    assert!(
        compositor
            .cached_converted_still("still-1", 42, &source, size)
            .is_none()
    );
    compositor.store_converted_still("still-1", 42, &source, size, mipped.clone());
    assert_eq!(compositor.converted_still_cache_len(), 1);
    let reused = compositor
        .cached_converted_still("still-1", 42, &source, size)
        .expect("converted still cache hit");
    assert_eq!(reused.id(), mipped.id());
    assert_eq!(reused.mip_level_count(), 6);
    assert!(
        compositor
            .cached_converted_still("still-1", 99, &source, size)
            .is_none()
    );

    // Compositing scaled down to 4x4 using mip level 3 samples the downsampled grey (not aliased 0 or 1).
    let target = canvas(&gpu, (4, 4), format);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, 4.0, 4.0],
        viewport: [0.0, 0.0, 4.0, 4.0],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 3,
        feather: [0.0; 4],
        masks: Default::default(),
    };
    compositor.encode_picture_layers(
        &gpu.device,
        &mut encoder,
        &target,
        &[(placement, &reused, None)],
    );
    let got = stored(&gpu, &target, encoder);
    for px in got.as_chunks::<4>().0 {
        for &ch in &px[..3] {
            assert!(
                (ch - 0.5).abs() < 0.05,
                "downsampled mip should average checkerboard to ~0.5, got {px:?}"
            );
        }
    }
}

#[test]
fn picture_upload_builds_hardware_mip_chain_with_premultiplied_alpha() {
    let gpu = Gpu::new(true).expect("the GPU");

    // Even dimensions: opaque checkerboard has full hardware mip chain and has_alpha == false.
    let mut checker = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
            checker.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let pic_even = Picture::upload(&gpu.device, &gpu.queue, &checker, (64, 64));
    assert!(pic_even.has_hardware_mips());
    assert_eq!(pic_even.mip_level_count(), 7);
    assert_eq!(pic_even.has_alpha(), Some(false));
    assert!(!pic_even.is_pooled());

    // Odd NPOT dimensions (5x3) with fully transparent blue pixels beside opaque red pixels:
    // premultiplied downsampling must never bleed RGB from alpha=0 pixels into mip level 1 (2x1).
    let mut odd = Vec::with_capacity(5 * 3 * 4);
    for y in 0..3u32 {
        for x in 0..5u32 {
            if x < 2 && y < 2 {
                odd.extend_from_slice(&[240, 0, 0, 255]);
            } else {
                odd.extend_from_slice(&[0, 0, 255, 0]);
            }
        }
    }
    let pic_odd = Picture::upload(&gpu.device, &gpu.queue, &odd, (5, 3));
    assert!(pic_odd.has_hardware_mips());
    assert_eq!(pic_odd.mip_level_count(), 3);
    assert_eq!(pic_odd.has_alpha(), Some(true));

    // Composite mip level 1 (2x1) onto a 2x1 canvas to verify uploaded mip contents on the GPU.
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let target = canvas(&gpu, (2, 1), format);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let placement = LayerPlacement {
        to_layer: IDENTITY,
        media: [0.0, 0.0, 2.0, 1.0],
        viewport: [0.0, 0.0, 2.0, 1.0],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 1,
        feather: [0.0; 4],
        masks: Default::default(),
    };
    compositor.encode_picture_layers(
        &gpu.device,
        &mut enc,
        &target,
        &[(placement, &pic_odd, None)],
    );
    let got = stored(&gpu, &target, enc);
    let (p0, p1) = (&got[0..4], &got[4..8]);
    assert!(
        p0[0] > 0.35 && p0[2] < 0.02 && p0[3] > 0.4 && p0[3] < 0.75,
        "mip1[0] must preserve pure red premultiplied contribution with zero blue bleed: {p0:?}"
    );
    assert!(
        p1.iter().all(|&c| c.abs() < 0.01),
        "mip1[1] covers only transparent texels and must be zero: {p1:?}"
    );
}
