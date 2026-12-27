use super::*;

#[test]
fn super_whites_survive_both_compositing_paths_in_float32_only() {
    let gpu = Gpu::new(true).expect("the GPU");
    let size = (4, 1);
    let flat = |format: wgpu::TextureFormat, value: f32| {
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
        let t = upload_pixels(&gpu, size, format, &bytes);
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
    upload_pixels(gpu, (w, h), wgpu::TextureFormat::Rgba16Float, &raw)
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
fn patch_preserves_source_bits_outside_matte_in_both_float_formats() {
    let gpu = Gpu::new(false).unwrap();
    let compositor = Compositor::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba8Unorm,
        WorkingFormat::Float16,
    );
    let fill = [0.75, 0.5, 0.25, 1.0];
    let stacked = picture_f16(
        &gpu,
        (4, 2),
        &[
            fill,
            fill,
            fill,
            fill,
            [0.; 4],
            [2. / 255.; 4],
            [0.5; 4],
            [1.; 4],
        ],
    );
    let patch = Picture::from_view(stacked.create_view(&Default::default()));
    for format in [
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureFormat::Rgba32Float,
    ] {
        let codes: Vec<_> = (0..72).map(|i| (437 + i) as f32 / 1023.).collect();
        let bytes: Vec<u8> = if format == wgpu::TextureFormat::Rgba16Float {
            codes
                .iter()
                .flat_map(|&v| f32_to_f16_bits(v).to_le_bytes())
                .collect()
        } else {
            codes.iter().flat_map(|v| v.to_le_bytes()).collect()
        };
        let original = upload_pixels(&gpu, (6, 3), format, &bytes);
        let before = stored(
            &gpu,
            &original,
            gpu.device.create_command_encoder(&Default::default()),
        );
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let picture = Picture::from_view(original.create_view(&Default::default()));
        let result = compositor
            .composite_patch(&gpu.device, &mut encoder, &picture, &patch, [1, 1], (6, 3))
            .unwrap();
        assert_eq!(result.format(), format);
        assert!(result.is_pooled());
        let after = stored(&gpu, result.texture().unwrap(), encoder);
        for (i, (&a, &b)) in before.iter().zip(&after).enumerate() {
            let c = i % 4;
            match (i / 4, c) {
                (9, 0..=2) => assert!((b - (a + fill[c]) * 0.5).abs() < 0.0005),
                (10, 0..=2) => assert_eq!(b, fill[c]),
                _ => assert_eq!(a.to_bits(), b.to_bits(), "{format:?} at {i}"),
            }
        }
    }
}
