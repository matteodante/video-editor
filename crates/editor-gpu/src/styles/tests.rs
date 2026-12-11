use super::*;
use crate::device::Gpu;

const CANVAS: u32 = 160;
const SIZE: (u32, u32) = (CANVAS, CANVAS);
const SQUARE: (f64, f64) = (48.0, 112.0);
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const GREY: [f32; 4] = [0.5, 0.5, 0.5, 1.0];
const HALF: f32 = 1.0 / 255.0;

const COPY_WGSL: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(picture, vec2<i32>(at.xy), 0);
}
";

fn f16_bits(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    if exp <= 0 {
        return sign;
    }
    if exp >= 31 {
        return sign | 0x7c00;
    }
    sign | ((exp as u16) << 10) | (((bits >> 13) & 0x3ff) as u16)
}

fn upload(
    gpu: &Gpu,
    pool: &TexturePool,
    format: wgpu::TextureFormat,
    (w, h): (u32, u32),
    pixels: &[[f32; 4]],
) -> Picture {
    let texture = pool.take(
        &gpu.device,
        "styles test layer",
        (w, h),
        format,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    // The tests describe layers premultiplied; the styler reads straight colour.
    let pixels: Vec<[f32; 4]> = pixels
        .iter()
        .map(|&[r, g, b, a]| {
            if a > 0.0 {
                [r / a, g / a, b / a, a]
            } else {
                [0.0; 4]
            }
        })
        .collect();
    let (bytes, texel): (Vec<u8>, u32) = match format {
        wgpu::TextureFormat::Rgba16Float => (
            pixels
                .iter()
                .flatten()
                .flat_map(|&v| f16_bits(v).to_le_bytes())
                .collect(),
            8,
        ),
        wgpu::TextureFormat::Rgba32Float => (
            pixels
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            16,
        ),
        other => panic!("no test upload for {other:?}"),
    };
    gpu.queue.write_texture(
        texture.texture().as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * texel),
            rows_per_image: Some(h),
        },
        texture.texture().size(),
    );
    Picture::from_pooled(texture)
}

fn copy_pass(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("styles test copy"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("styles test copy"),
        source: wgpu::ShaderSource::Wgsl(COPY_WGSL.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("styles test copy"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("styles test copy"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("copy"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, layout)
}

fn read_back(
    gpu: &Gpu,
    pool: &TexturePool,
    picture: &Picture,
    (w, h): (u32, u32),
) -> Vec<[f32; 4]> {
    let (pipeline, layout) = copy_pass(&gpu.device, wgpu::TextureFormat::Rgba32Float);
    let target = pool.take(
        &gpu.device,
        "styles test read back",
        (w, h),
        wgpu::TextureFormat::Rgba32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let row = (w * 16).div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("styles test read back"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("styles test copy"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(picture.level(0)),
        }],
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("styles test copy"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target.view(),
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
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        target.texture().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        target.texture().size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = y * row as usize + x * 16;
            let channel = |c: usize| {
                f32::from_le_bytes(mapped[at + c * 4..at + c * 4 + 4].try_into().unwrap())
            };
            // The styler writes straight colour; the tests read it premultiplied.
            let a = channel(3);
            pixels.push([channel(0) * a, channel(1) * a, channel(2) * a, a]);
        }
    }
    pixels
}

fn square(premultiplied: [f32; 4]) -> Vec<[f32; 4]> {
    let inside = |v: u32| (SQUARE.0..SQUARE.1).contains(&f64::from(v));
    (0..CANVAS * CANVAS)
        .map(|i| {
            if inside(i % CANVAS) && inside(i / CANVAS) {
                premultiplied
            } else {
                [0.0; 4]
            }
        })
        .collect()
}

struct Bench {
    gpu: Gpu,
    styler: LayerStyler,
    format: wgpu::TextureFormat,
    pool: TexturePool,
}

impl Bench {
    fn new(format: wgpu::TextureFormat) -> Self {
        let gpu = Gpu::new(true).expect("the GPU");
        let pool = TexturePool::default();
        let styler =
            LayerStyler::new(&gpu.device, format, pool.clone()).unwrap_or_else(|e| panic!("{e}"));
        Self {
            gpu,
            styler,
            format,
            pool,
        }
    }

    fn style(&self, layer: &[[f32; 4]], styles: &[CanvasStyle]) -> Result<Image, String> {
        self.style_at(layer, styles, 1.0)
    }

    fn style_at(
        &self,
        layer: &[[f32; 4]],
        styles: &[CanvasStyle],
        opacity: f32,
    ) -> Result<Image, String> {
        let picture = upload(&self.gpu, &self.pool, self.format, SIZE, layer);
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let out = self.styler.apply(
            &self.gpu.device,
            &mut encoder,
            &picture,
            SIZE,
            styles,
            opacity,
        )?;
        self.gpu.queue.submit([encoder.finish()]);
        Ok(Image(read_back(&self.gpu, &self.pool, &out, SIZE)))
    }
}

struct Image(Vec<[f32; 4]>);

impl Image {
    fn at(&self, x: u32, y: u32) -> [f32; 4] {
        self.0[(y * CANVAS + x) as usize]
    }

    fn alpha(&self, x: u32, y: u32) -> f32 {
        self.at(x, y)[3]
    }
}

fn close(got: [f32; 4], want: [f32; 4], tolerance: f32) -> bool {
    got.iter()
        .zip(want)
        .all(|(g, w)| (g - w).abs() <= tolerance)
}

fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    (1.0 - poly * (-x * x).exp()).copysign(x)
}

fn blurred_edge(v: f64, sigma: f64) -> f64 {
    let s = sigma * std::f64::consts::SQRT_2;
    0.5 * (erf((v - SQUARE.0) / s) - erf((v - SQUARE.1) / s))
}

/// The square's alpha blurred by a Gaussian of `sigma`, at the centre of pixel (x, y) moved back by `offset`.
fn blurred_square(x: u32, y: u32, sigma: f64, offset: [f64; 2]) -> f32 {
    let cx = f64::from(x) + 0.5 - offset[0];
    let cy = f64::from(y) + 0.5 - offset[1];
    (blurred_edge(cx, sigma) * blurred_edge(cy, sigma)) as f32
}

#[test]
fn an_unblurred_drop_shadow_is_the_alpha_moved_by_the_offset_behind_the_layer() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let color = [0.1, 0.2, 0.9, 1.0];
    let image = bench
        .style(
            &square(WHITE),
            &[CanvasStyle::DropShadow {
                color,
                opacity: 0.75,
                offset: [10.0, 6.0],
                spread: 0.0,
                size: 0.0,
            }],
        )
        .unwrap();
    let shadow = [0.075, 0.15, 0.675, 0.75];
    for (x, y) in [
        (114, 80),
        (121, 80),
        (80, 114),
        (80, 117),
        (115, 55),
        (115, 116),
    ] {
        assert!(
            close(image.at(x, y), shadow, 2e-3),
            "({x}, {y}) is {:?}, not the shadow {shadow:?}",
            image.at(x, y)
        );
    }
    for (x, y) in [
        (122, 80),
        (80, 118),
        (115, 53),
        (45, 80),
        (80, 45),
        (40, 40),
    ] {
        assert_eq!(image.at(x, y), [0.0; 4], "({x}, {y}) has no shadow");
    }
    for (x, y) in [(80, 80), (48, 48), (111, 111), (48, 111)] {
        assert_eq!(image.at(x, y), WHITE, "({x}, {y}) is the layer");
    }
}

#[test]
fn the_layers_opacity_scales_the_styled_result_so_the_shadow_never_shows_through_the_layer() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let style = [CanvasStyle::DropShadow {
        color: [0.0, 0.0, 0.0, 1.0],
        opacity: 1.0,
        offset: [10.0, 6.0],
        spread: 0.0,
        size: 0.0,
    }];
    let full = bench.style(&square(WHITE), &style).unwrap();
    let half = bench.style_at(&square(WHITE), &style, 0.5).unwrap();
    for (x, y) in [(80, 80), (115, 80), (115, 116), (40, 40)] {
        let want = full.at(x, y).map(|v| v * 0.5);
        assert!(
            close(half.at(x, y), want, 2e-3),
            "({x}, {y}) is {:?}, not {want:?}",
            half.at(x, y)
        );
    }
    // Inside the layer, where the shadow lies under it, only the layer shows: white at half opacity.
    assert!(close(half.at(100, 100), [0.5, 0.5, 0.5, 0.5], 2e-3));
}

#[test]
fn a_blurred_drop_shadow_rises_steadily_across_its_edge_and_moves_by_the_offset() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let offset = [-7.5, 5.25];
    let layer = square([0.5, 0.5, 0.5, 0.5]);
    let image = bench
        .style(
            &layer,
            &[CanvasStyle::DropShadow {
                color: [0.0, 0.0, 0.0, 1.0],
                opacity: 1.0,
                offset,
                spread: 0.0,
                size: 12.0,
            }],
        )
        .unwrap();
    let shadow = |x: u32, y: u32| {
        let a = layer[(y * CANVAS + x) as usize][3];
        (image.alpha(x, y) - a) / (1.0 - a)
    };

    let (mut total, mut sx, mut sy, mut worst) = (0.0f64, 0.0f64, 0.0f64, 0.0f32);
    for y in 0..CANVAS {
        for x in 0..CANVAS {
            let s = shadow(x, y);
            let want = 0.5 * blurred_square(x, y, 4.0, [offset[0].into(), offset[1].into()]);
            worst = worst.max((s - want).abs());
            total += f64::from(s);
            sx += f64::from(s) * (f64::from(x) + 0.5);
            sy += f64::from(s) * (f64::from(y) + 0.5);
        }
    }
    let centre = (sx / total, sy / total);
    let want = (80.0 + f64::from(offset[0]), 80.0 + f64::from(offset[1]));
    assert!(
        (centre.0 - want.0).abs() <= 0.5 && (centre.1 - want.1).abs() <= 0.5,
        "the shadow's centroid is {centre:?}, not {want:?}"
    );
    assert!(
        worst <= 0.02,
        "the shadow is {worst} away from a Gaussian of sigma 4 somewhere"
    );

    let row: Vec<f32> = (0..CANVAS).map(|x| shadow(x, 85)).collect();
    assert!(row[20] < 1e-3 && row[72] > 0.49, "{row:?}");
    assert!(
        row[20..=72].windows(2).all(|w| w[1] >= w[0] - 1e-3),
        "the shadow does not rise steadily: {row:?}"
    );
    assert!(
        row[72..=130].windows(2).all(|w| w[1] <= w[0] + 1e-3),
        "the shadow does not fall steadily: {row:?}"
    );
}

#[test]
fn a_full_resolution_drop_shadow_is_its_gaussian() {
    // Size 5, the default, is a sigma under 2: the mask stays at full resolution.
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let offset = [-3.5, 2.25];
    let layer = square([0.5, 0.5, 0.5, 0.5]);
    let image = bench
        .style(
            &layer,
            &[CanvasStyle::DropShadow {
                color: [0.0, 0.0, 0.0, 1.0],
                opacity: 1.0,
                offset,
                spread: 0.0,
                size: 5.0,
            }],
        )
        .unwrap();
    let (mut total, mut sx, mut sy, mut worst) = (0.0f64, 0.0f64, 0.0f64, 0.0f32);
    for y in 0..CANVAS {
        for x in 0..CANVAS {
            let a = layer[(y * CANVAS + x) as usize][3];
            let s = (image.alpha(x, y) - a) / (1.0 - a);
            let want = 0.5 * blurred_square(x, y, 5.0 / 3.0, [offset[0].into(), offset[1].into()]);
            worst = worst.max((s - want).abs());
            total += f64::from(s);
            sx += f64::from(s) * (f64::from(x) + 0.5);
            sy += f64::from(s) * (f64::from(y) + 0.5);
        }
    }
    let centre = (sx / total, sy / total);
    let want = (80.0 + f64::from(offset[0]), 80.0 + f64::from(offset[1]));
    assert!(
        (centre.0 - want.0).abs() <= 0.5 && (centre.1 - want.1).abs() <= 0.5,
        "the shadow's centroid is {centre:?}, not {want:?}"
    );
    assert!(
        worst <= 0.02,
        "the shadow is {worst} away from a Gaussian of sigma 5/3 somewhere"
    );
}

#[test]
fn an_outer_glow_reaches_its_size_outside_every_edge_and_stops_by_twice_its_size() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let size = 10.0;
    let image = bench
        .style(
            &square(WHITE),
            &[CanvasStyle::OuterGlow {
                color: [1.0, 0.8, 0.2, 1.0],
                opacity: 1.0,
                spread: 0.0,
                size,
            }],
        )
        .unwrap();
    let outside = |edge: usize, d: u32| match edge {
        0 => (47 - d, 80),
        1 => (112 + d, 80),
        2 => (80, 47 - d),
        _ => (80, 112 + d),
    };
    for edge in 0..4 {
        for d in [0, 2, 5, 8] {
            let (x, y) = outside(edge, d);
            let got = image.alpha(x, y);
            let want = blurred_square(x, y, f64::from(size) / 3.0, [0.0, 0.0]);
            assert!(
                got > 5e-4 && (got - want).abs() <= 0.02,
                "{d} px outside edge {edge} the glow is {got}, not {want}"
            );
        }
        let (x, y) = outside(edge, 20);
        assert_eq!(image.at(x, y), [0.0; 4], "the glow stops by 2 x size");
    }
    for (x, y) in [(80, 80), (48, 80), (111, 80)] {
        assert_eq!(image.at(x, y), WHITE, "the glow is behind the layer");
    }
}

#[test]
fn an_inner_shadows_choke_grows_the_shadow_matte_like_an_inner_glows() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let offset = [6.0, 6.0];
    let image = bench
        .style(
            &square(GREY),
            &[CanvasStyle::InnerShadow {
                color: [0.0, 0.0, 0.0, 1.0],
                opacity: 1.0,
                offset,
                choke: 0.5,
                size: 6.0,
            }],
        )
        .unwrap();
    // mask = clamp((1 - lit) / (1 - choke)), with lit the blurred alpha moved by the offset.
    for x in 48..64 {
        let got = image.at(x, 80)[0];
        let lit = blurred_square(x, 80, 2.0, [offset[0].into(), offset[1].into()]);
        let want = 0.5 * (1.0 - (2.0 * (1.0 - lit)).min(1.0));
        assert!((got - want).abs() <= 0.02, "({x}, 80) is {got}, not {want}");
    }
}

#[test]
fn an_inner_shadow_darkens_the_edges_away_from_its_offset_and_paints_nothing_outside() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let offset = [6.0, 6.0];
    let image = bench
        .style(
            &square(GREY),
            &[CanvasStyle::InnerShadow {
                color: [0.0, 0.0, 0.0, 1.0],
                opacity: 1.0,
                offset,
                choke: 0.0,
                size: 6.0,
            }],
        )
        .unwrap();
    for (x, y) in [
        (40, 80),
        (47, 80),
        (120, 80),
        (112, 80),
        (80, 47),
        (80, 115),
        (130, 130),
    ] {
        assert_eq!(image.at(x, y), [0.0; 4], "({x}, {y}) is outside the layer");
    }
    for x in 48..64 {
        let got = image.at(x, 80)[0];
        let want = 0.5 * blurred_square(x, 80, 2.0, [offset[0].into(), offset[1].into()]);
        assert!((got - want).abs() <= 0.02, "({x}, 80) is {got}, not {want}");
    }
    assert!(image.at(49, 80)[0] < 0.1 && image.at(80, 49)[0] < 0.1);
    assert!(close(image.at(110, 80), GREY, HALF) && close(image.at(80, 110), GREY, HALF));
    assert!(close(image.at(80, 80), GREY, HALF));
}

#[test]
fn an_inner_glow_brightens_the_edges_and_leaves_the_centre_and_the_outside_alone() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let image = bench
        .style(
            &square(GREY),
            &[CanvasStyle::InnerGlow {
                color: [1.0, 1.0, 1.0, 1.0],
                opacity: 1.0,
                choke: 0.0,
                size: 9.0,
            }],
        )
        .unwrap();
    for (x, y) in [(40, 80), (47, 80), (112, 80), (80, 47), (80, 112)] {
        assert_eq!(image.at(x, y), [0.0; 4], "({x}, {y}) is outside the layer");
    }
    for (x, y) in [(48, 80), (50, 80), (111, 80), (80, 48), (80, 109), (55, 80)] {
        let got = image.at(x, y)[0];
        let want = 0.5 + 0.5 * (1.0 - blurred_square(x, y, 3.0, [0.0, 0.0]));
        assert!(
            got > 0.5 && (got - want).abs() <= 0.02,
            "({x}, {y}) is {got}, not {want}"
        );
    }
    assert!(close(image.at(80, 80), GREY, HALF));
}

#[test]
fn a_bevel_lights_the_top_left_edges_shades_the_bottom_right_ones_and_keeps_the_flat_centre() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let image = bench
        .style(
            &square(GREY),
            &[CanvasStyle::Bevel {
                highlight: [1.0, 1.0, 1.0, 1.0],
                shadow: [0.0, 0.0, 0.0, 1.0],
                opacity: 1.0,
                depth: 1.0,
                size: 8.0,
                soften: 0.0,
                angle_rad: 120f32.to_radians(),
                altitude_rad: 30f32.to_radians(),
            }],
        )
        .unwrap();
    let centre = image.at(80, 80);
    assert!(close(centre, GREY, HALF), "the centre is {centre:?}");
    for (x, y) in [(51, 80), (80, 51), (50, 50)] {
        assert!(
            image.at(x, y)[0] > 0.55,
            "({x}, {y}) is {:?}",
            image.at(x, y)
        );
    }
    for (x, y) in [(108, 80), (80, 108), (109, 109)] {
        assert!(
            image.at(x, y)[0] < 0.45,
            "({x}, {y}) is {:?}",
            image.at(x, y)
        );
    }
    for (x, y) in [(40, 80), (47, 80), (112, 80), (80, 47), (80, 112)] {
        assert_eq!(image.at(x, y), [0.0; 4], "({x}, {y}) is outside the layer");
    }
}

#[test]
fn two_styles_of_one_kind_no_styles_and_non_finite_numbers_are_errors() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let glow = CanvasStyle::OuterGlow {
        color: WHITE,
        opacity: 1.0,
        spread: 0.0,
        size: 4.0,
    };
    assert!(bench.style(&square(WHITE), &[glow, glow]).is_err());
    assert!(bench.style(&square(WHITE), &[]).is_err());
    let broken = CanvasStyle::OuterGlow {
        color: WHITE,
        opacity: 1.0,
        spread: 0.0,
        size: f32::NAN,
    };
    assert!(bench.style(&square(WHITE), &[broken]).is_err());
    let outside = stroke(2.0, StrokeAt::Outside);
    let inside = stroke(2.0, StrokeAt::Inside);
    assert!(
        bench
            .style(&square(WHITE), &[outside, glow, inside])
            .is_err()
    );
    assert!(bench.style(&square(WHITE), &[glow, outside]).is_ok());
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

fn stroke(size: f32, position: StrokeAt) -> CanvasStyle {
    CanvasStyle::Stroke {
        color: RED,
        opacity: 1.0,
        size,
        position,
    }
}

/// The stroke's colour at full coverage, give or take the last bit of a half float (the GPU may round towards zero).
fn assert_stroked(image: &Image, x: u32, y: u32) {
    let got = image.at(x, y);
    assert!(
        close(got, RED, 2e-3),
        "({x}, {y}) is {got:?}, not the stroke"
    );
}

/// Along row 80, from x = 30 to 47 (left of the square), the pixels the stroke covers fully and the ones it leaves
/// empty.
fn row_outside_the_left_edge(image: &Image) -> (Vec<u32>, Vec<u32>) {
    let full = (30..48).filter(|&x| image.alpha(x, 80) >= 0.999).collect();
    let empty = (30..48).filter(|&x| image.alpha(x, 80) == 0.0).collect();
    (full, empty)
}

#[test]
fn an_outside_stroke_rings_the_layer_by_its_size_with_round_outer_corners() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let image = bench
        .style(&square(WHITE), &[stroke(4.0, StrokeAt::Outside)])
        .unwrap();
    let (full, empty) = row_outside_the_left_edge(&image);
    assert_eq!(
        full,
        vec![44, 45, 46, 47],
        "fully stroked pixels left of the square"
    );
    assert_eq!(
        empty,
        (30..44).collect::<Vec<_>>(),
        "unstroked pixels left of the square"
    );
    for (x, y) in [
        (45, 80),
        (114, 80),
        (80, 45),
        (80, 115),
        (46, 46),
        (113, 113),
    ] {
        assert_stroked(&image, x, y);
    }
    for (x, y) in [
        (116, 80),
        (80, 43),
        (44, 44),
        (115, 115),
        (80, 80),
        (48, 80),
    ] {
        let want = if (48..112).contains(&x) && (48..112).contains(&y) {
            WHITE
        } else {
            [0.0; 4]
        };
        assert_eq!(image.at(x, y), want, "({x}, {y})");
    }
}

/// A disc of radius 30 at (80, 80), its edge antialiased.
fn disc() -> Vec<[f32; 4]> {
    (0..CANVAS * CANVAS)
        .map(|i| {
            let (x, y) = (f64::from(i % CANVAS), f64::from(i / CANVAS));
            let mut inside = 0;
            for sy in 0..8 {
                for sx in 0..8 {
                    let dx = x + (f64::from(sx) + 0.5) / 8.0 - 80.0;
                    let dy = y + (f64::from(sy) + 0.5) / 8.0 - 80.0;
                    inside += i32::from(dx.hypot(dy) < 30.0);
                }
            }
            let a = inside as f32 / 64.0;
            [a, a, a, a]
        })
        .collect()
}

#[test]
fn an_outside_stroke_follows_a_curved_edge_at_its_distance_in_every_direction() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let image = bench
        .style(&disc(), &[stroke(6.0, StrokeAt::Outside)])
        .unwrap();
    for y in 0..CANVAS {
        for x in 0..CANVAS {
            let r = (f64::from(x) + 0.5 - 80.0).hypot(f64::from(y) + 0.5 - 80.0);
            let got = image.at(x, y);
            if (31.0..35.0).contains(&r) {
                assert!(
                    close(got, RED, 2e-3),
                    "({x}, {y}) at radius {r:.2} is {got:?}"
                );
            } else if r > 37.0 {
                assert_eq!(got, [0.0; 4], "({x}, {y}) at radius {r:.2}");
            }
        }
    }
}

#[test]
fn an_inside_stroke_recolours_the_layer_within_its_size_of_the_edge_and_nothing_outside() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let image = bench
        .style(&square(WHITE), &[stroke(4.0, StrokeAt::Inside)])
        .unwrap();
    for x in 48..52 {
        assert_stroked(&image, x, 80);
        assert_stroked(&image, 159 - x, 80);
    }
    for (x, y) in [(52, 80), (107, 80), (80, 52), (80, 80), (52, 52)] {
        assert_eq!(image.at(x, y), WHITE, "({x}, {y}) is the layer");
    }
    // The inner corners stay square: (51, 51) is 3.5 px from both edges.
    for (x, y) in [(51, 51), (108, 108)] {
        assert_stroked(&image, x, y);
    }
    for (x, y) in [(47, 80), (112, 80), (40, 40)] {
        assert_eq!(image.at(x, y), [0.0; 4], "({x}, {y}) is outside the layer");
    }
}

#[test]
fn a_center_stroke_puts_half_its_size_on_each_side_of_the_edge() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let image = bench
        .style(&square(WHITE), &[stroke(8.0, StrokeAt::Center)])
        .unwrap();
    let (full, empty) = row_outside_the_left_edge(&image);
    assert_eq!(full, vec![44, 45, 46, 47]);
    assert_eq!(empty, (30..44).collect::<Vec<_>>());
    for x in 48..52 {
        assert_stroked(&image, x, 80);
    }
    assert_eq!(image.at(52, 80), WHITE);
}

#[test]
fn a_stroke_is_drawn_over_the_drop_shadow() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let image = bench
        .style(
            &square(WHITE),
            &[
                stroke(4.0, StrokeAt::Outside),
                CanvasStyle::DropShadow {
                    color: [0.0, 0.0, 0.0, 1.0],
                    opacity: 0.5,
                    offset: [10.0, 0.0],
                    spread: 0.0,
                    size: 0.0,
                },
            ],
        )
        .unwrap();
    assert_stroked(&image, 113, 80);
    assert_eq!(
        image.at(118, 80),
        [0.0, 0.0, 0.0, 0.5],
        "the shadow beyond the stroke"
    );
}

fn every_style() -> Vec<CanvasStyle> {
    vec![
        CanvasStyle::DropShadow {
            color: [0.0, 0.0, 0.2, 1.0],
            opacity: 0.8,
            offset: [5.0, 7.0],
            spread: 0.2,
            size: 10.0,
        },
        CanvasStyle::OuterGlow {
            color: [1.0, 0.9, 0.3, 0.9],
            opacity: 0.7,
            spread: 0.1,
            size: 20.0,
        },
        CanvasStyle::InnerShadow {
            color: [0.2, 0.0, 0.0, 1.0],
            opacity: 0.6,
            offset: [-3.0, 4.0],
            choke: 0.1,
            size: 5.0,
        },
        CanvasStyle::InnerGlow {
            color: [0.4, 0.8, 1.0, 1.0],
            opacity: 0.5,
            choke: 0.0,
            size: 7.0,
        },
        CanvasStyle::Bevel {
            highlight: [1.0, 1.0, 1.0, 1.0],
            shadow: [0.0, 0.0, 0.0, 1.0],
            opacity: 0.75,
            depth: 1.5,
            size: 6.0,
            soften: 2.0,
            angle_rad: 1.0,
            altitude_rad: 0.6,
        },
        CanvasStyle::Stroke {
            color: [0.9, 0.1, 0.4, 1.0],
            opacity: 0.9,
            size: 3.0,
            position: StrokeAt::Center,
        },
    ]
}

#[test]
fn half_and_full_float_pictures_style_alike() {
    let layer = square(GREY);
    let half = Bench::new(wgpu::TextureFormat::Rgba16Float)
        .style(&layer, &every_style())
        .unwrap();
    let full = Bench::new(wgpu::TextureFormat::Rgba32Float)
        .style(&layer, &every_style())
        .unwrap();
    let worst = half
        .0
        .iter()
        .zip(&full.0)
        .flat_map(|(h, f)| h.iter().zip(f).map(|(a, b)| (a - b).abs()))
        .fold(0.0f32, f32::max);
    assert!(worst <= 1e-3, "the two formats differ by {worst}");
    assert!(half.alpha(10, 10) == 0.0 && half.alpha(118, 80) > 0.1);
}

#[test]
fn a_float32_styled_layer_keeps_its_super_whites_under_glows_and_blend_modes() {
    use crate::working::WorkingFormat;
    let super_white = 4.0 + 1.0 / 1024.0;
    let layer = square([super_white, super_white, super_white, 1.0]);
    let grey = vec![[0.5, 0.5, 0.5, 1.0]; (CANVAS * CANVAS) as usize];
    let glows = [
        CanvasStyle::OuterGlow {
            color: [1.0, 0.8, 0.2, 1.0],
            opacity: 1.0,
            spread: 0.0,
            size: 10.0,
        },
        CanvasStyle::InnerGlow {
            color: [1.0, 0.8, 0.2, 1.0],
            opacity: 1.0,
            choke: 0.0,
            size: 10.0,
        },
    ];
    let at = |x: u32, y: u32| (y * CANVAS + x) as usize;
    // Half floats round the layer to 4.0 and Linear Dodge clips it at 1.0; float32 keeps both.
    for (format, working, want, dodged) in [
        (
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            super_white,
            super_white + 0.5,
        ),
        (
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            4.0,
            1.0,
        ),
    ] {
        let bench = Bench::new(format);
        let device = &bench.gpu.device;
        // Normal layers drawn over the accumulator in place, and every layer through the accumulator's round trip (a
        // device without blendable `Rgba32Float`).
        let compositors = [
            crate::compositing::Compositor::with_pool(device, format, working, bench.pool.clone()),
            crate::compositing::Compositor::with_pool(device, format, working, bench.pool.clone())
                .without_blending(),
        ];
        let picture = upload(&bench.gpu, &bench.pool, format, SIZE, &layer);
        let base = upload(&bench.gpu, &bench.pool, format, SIZE, &grey);
        let mut encoder = device.create_command_encoder(&Default::default());
        let applied = bench
            .styler
            .apply(device, &mut encoder, &picture, SIZE, &glows, 1.0)
            .unwrap();
        let deferred = bench
            .styler
            .defer(device, &mut encoder, &picture, SIZE, &glows, 1.0)
            .unwrap();
        bench.gpu.queue.submit([encoder.finish()]);
        for (path, compositor) in ["in place", "round trip"].into_iter().zip(&compositors) {
            let draw = |layers: &[(
                crate::compositing::LayerPlacement,
                crate::compositing::CompositeSource<'_>,
                Option<&Picture>,
            )]| {
                let target = bench.pool.take(
                    device,
                    "styles test super-white composite",
                    SIZE,
                    format,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                let mut encoder = device.create_command_encoder(&Default::default());
                compositor.encode_picture_layers(device, &mut encoder, target.texture(), layers);
                bench.gpu.queue.submit([encoder.finish()]);
                read_back(&bench.gpu, &bench.pool, &Picture::from_pooled(target), SIZE)
            };
            // The styled layer drawn by the compositor's styled layer pass, and the styles' own composite pass.
            let composited = draw(&[(whole(1.0, "normal"), (&deferred).into(), None)]);
            let alone = read_back(&bench.gpu, &bench.pool, &applied, SIZE);
            for (name, image) in [("composited", &composited), ("styled", &alone)] {
                assert_eq!(
                    image[at(80, 80)],
                    [want, want, want, 1.0],
                    "{working:?} {path} {name}: the layer's centre under the inner glow"
                );
                assert!(
                    image[at(44, 80)][3] > 0.05,
                    "{working:?} {path} {name}: no outer glow outside the layer"
                );
                // Inner Glow screens its colour over the edge: c + g - c * g pulls a super-white towards 1.0 as far
                // as the glow's channel is bright (the Screen blend mode's formula, which no format clamps).
                let edge = image[at(49, 80)];
                assert!(
                    edge[0] < edge[1] && edge[1] < edge[2] && edge[2] < want && edge[0] > 1.0,
                    "{working:?} {path} {name}: no inner glow at the layer's edge: {edge:?}"
                );
            }
            // Over grey in Linear Dodge, a blend mode float16 clamps: the styled layer pass compiles the working
            // format's blend modes, as the plain layer pass does for the applied picture.
            let dodge_deferred = draw(&[
                (whole(1.0, "normal"), (&base).into(), None),
                (whole(1.0, "linear-dodge"), (&deferred).into(), None),
            ]);
            let dodge_applied = draw(&[
                (whole(1.0, "normal"), (&base).into(), None),
                (whole(1.0, "linear-dodge"), (&applied).into(), None),
            ]);
            let worst = dodge_deferred
                .iter()
                .zip(&dodge_applied)
                .flat_map(|(d, a)| d.iter().zip(a).map(|(x, y)| (x - y).abs()))
                .fold(0.0f32, f32::max);
            // The applied float16 picture is rounded to half floats before it is composited; the deferred one is not.
            let tolerance = if working == WorkingFormat::Float32 {
                1e-5
            } else {
                2e-3
            };
            assert!(
                worst <= tolerance,
                "{working:?} {path}: the deferred picture dodges {worst} away from the applied one"
            );
            assert_eq!(
                dodge_deferred[at(80, 80)],
                [dodged, dodged, dodged, 1.0],
                "{working:?} {path}: the dodged centre"
            );
        }
    }
}

const PATTERN_WGSL: &str = r"
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// A rounded card with letter-sized holes, antialiased.
fn coverage(x: vec2<f32>) -> f32 {
    let size = vec2<f32>(3840.0, 2160.0);
    let q = abs(x - size * 0.5) - (size * 0.5 - vec2<f32>(280.0));
    let card = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - 120.0;
    let cell = x % vec2<f32>(96.0, 128.0);
    let letter = max(abs(cell.x - 48.0) - 30.0, abs(cell.y - 64.0) - 14.0);
    return clamp(0.5 - max(card, -letter), 0.0, 1.0);
}

fn hash(p: vec2<u32>, k: u32) -> f32 {
    var h = p.x * 1664525u + p.y * 1013904223u + k * 747796405u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return f32(h) / 4294967295.0;
}

// The card in one flat colour.
@fragment
fn pattern(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let a = coverage(at.xy);
    return vec4<f32>(vec3<f32>(0.9, 0.6, 0.3) * a, a);
}

// The card with noise in every pixel's colour and alpha (0.6 to 1 inside), which a GPU cannot store compressed, as
// it may store the flat card.
@fragment
fn noisy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<u32>(at.xy);
    let a = coverage(at.xy) * (0.6 + 0.4 * hash(p, 0u));
    return vec4<f32>(vec3<f32>(hash(p, 1u), hash(p, 2u), hash(p, 3u)) * a, a);
}
";

fn full_screen(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: Option<&wgpu::BindGroup>,
    timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("styles perf"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: timestamps,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    if let Some(group) = group {
        pass.set_bind_group(0, group, &[]);
    }
    pass.draw(0..3, 0..1);
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn report(name: &str, samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    let median = percentile(samples, 0.5);
    println!(
        "{name}: median {median:.3} ms, p90 {:.3} ms, min {:.3} ms, max {:.3} ms ({} runs)",
        percentile(samples, 0.9),
        samples[0],
        samples[samples.len() - 1],
        samples.len()
    );
    median
}

/// Drop Shadow (size 12, offset (8, 8), spread 0.1) plus Outer Glow (size 18) on a 4K full-frame layer: run with
/// `--ignored --nocapture` alone, so the device is made without validation.
#[test]
#[ignore]
fn styles_perf_4k() {
    let gpu = Gpu::new(false).expect("the GPU");
    println!("adapter: {}", gpu.adapter_name);
    let timed = gpu
        .adapter
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY);
    let (device, queue) = if timed {
        pollster::block_on(gpu.adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("styles perf"),
            required_features: wgpu::Features::TIMESTAMP_QUERY,
            ..Default::default()
        }))
        .expect("a device with timestamp queries")
    } else {
        println!("no TIMESTAMP_QUERY: wall time only");
        (gpu.device.clone(), gpu.queue.clone())
    };
    let size = (3840, 2160);
    let pool = TexturePool::default();
    let styler = LayerStyler::new(&device, wgpu::TextureFormat::Rgba16Float, pool.clone())
        .unwrap_or_else(|e| panic!("{e}"));

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("styles perf pattern"),
        source: wgpu::ShaderSource::Wgsl(PATTERN_WGSL.into()),
    });
    let draw_layer = |entry: &str| {
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("styles perf pattern"),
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
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba16Float.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let texture = pool.take(
            &device,
            "styles perf layer",
            size,
            wgpu::TextureFormat::Rgba16Float,
            USAGE,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        full_screen(&mut encoder, texture.view(), &pipeline, None, None);
        queue.submit([encoder.finish()]);
        Picture::from_pooled(texture)
    };
    let layer = draw_layer("pattern");
    let noisy_layer = draw_layer("noisy");

    let styles = [
        CanvasStyle::DropShadow {
            color: [0.0, 0.0, 0.0, 1.0],
            opacity: 0.75,
            offset: [8.0, 8.0],
            spread: 0.1,
            size: 12.0,
        },
        CanvasStyle::OuterGlow {
            color: [1.0, 0.9, 0.5, 1.0],
            opacity: 0.8,
            spread: 0.0,
            size: 18.0,
        },
    ];

    let query_set = timed.then(|| {
        device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("styles perf"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        })
    });
    let resolved = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("styles perf resolve"),
        size: 16,
        usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readable = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("styles perf read"),
        size: 16,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let period = f64::from(queue.get_timestamp_period());
    let wait = || {
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes");
    };
    let sample = |work: &mut dyn FnMut(&mut wgpu::CommandEncoder, Option<&wgpu::QuerySet>)| {
        let started = std::time::Instant::now();
        let mut encoder = device.create_command_encoder(&Default::default());
        work(&mut encoder, query_set.as_ref());
        if let Some(set) = &query_set {
            encoder.resolve_query_set(set, 0..2, &resolved, 0);
            encoder.copy_buffer_to_buffer(&resolved, 0, &readable, 0, 16);
        }
        queue.submit([encoder.finish()]);
        wait();
        let wall = started.elapsed().as_secs_f64() * 1e3;
        let ticks = query_set.as_ref().map(|_| {
            readable
                .slice(..)
                .map_async(wgpu::MapMode::Read, |r| r.unwrap());
            wait();
            let ticks: Vec<u64> = readable
                .slice(..)
                .get_mapped_range()
                .unwrap()
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| u64::from_le_bytes(*b))
                .collect();
            readable.unmap();
            [ticks[0], ticks[1]]
        });
        (wall, ticks)
    };
    // GPU time without timestamps: BATCH runs encoded into one command buffer before the clock starts, so the time
    // from submit to completion, over BATCH, is the GPU's time per run with no CPU encoding in it.
    const BATCH: u32 = 30;
    let batched = |work: &mut dyn FnMut(&mut wgpu::CommandEncoder, Option<&wgpu::QuerySet>)| {
        let mut encoder = device.create_command_encoder(&Default::default());
        for _ in 0..BATCH {
            work(&mut encoder, None);
        }
        let commands = encoder.finish();
        let started = std::time::Instant::now();
        queue.submit([commands]);
        wait();
        started.elapsed().as_secs_f64() * 1e3 / f64::from(BATCH)
    };
    let gpu_only =
        |name: &str, work: &mut dyn FnMut(&mut wgpu::CommandEncoder, Option<&wgpu::QuerySet>)| {
            batched(work);
            let mut per_run: Vec<f64> = (0..10).map(|_| batched(work)).collect();
            report(
                &format!("{name} GPU ({BATCH} runs in one command buffer, per run)"),
                &mut per_run,
            );
        };
    let measure =
        |name: &str, work: &mut dyn FnMut(&mut wgpu::CommandEncoder, Option<&wgpu::QuerySet>)| {
            for _ in 0..10 {
                sample(work);
            }
            let (mut walls, mut ticks) = (Vec::new(), Vec::new());
            for _ in 0..60 {
                let (wall, pair) = sample(work);
                walls.push(wall);
                ticks.extend(pair);
            }
            report(&format!("{name} wall (encode + submit + wait)"), &mut walls);
            let unordered = ticks.iter().filter(|[start, end]| end <= start).count();
            if unordered > 0 {
                println!(
                    "{name}: pass timestamps unordered on this adapter (end at or before start in {unordered} of {} \
                     runs, e.g. {:?}), not used",
                    ticks.len(),
                    ticks[0]
                );
            } else if !ticks.is_empty() {
                let mut gpus: Vec<f64> = ticks
                    .iter()
                    .map(|[start, end]| (end - start) as f64 * period / 1e6)
                    .collect();
                report(&format!("{name} GPU (pass timestamps)"), &mut gpus);
            }
            gpu_only(name, work);
        };

    measure("empty submit", &mut |_, _| {});

    let (copy, copy_layout) = copy_pass(&device, wgpu::TextureFormat::Rgba16Float);
    let copy_target = pool.take(
        &device,
        "styles perf copy",
        size,
        wgpu::TextureFormat::Rgba16Float,
        USAGE,
    );
    let copy_view = copy_target.view();
    let planned = plan(&styles, size, 1.0).unwrap_or_else(|e| panic!("{e}"));
    let masks_plan = planned.masks.as_ref().expect("the two styles are blurred");
    let extraction_alone = MaskPlan {
        blurs: Vec::new(),
        ..*masks_plan
    };
    let untimed = || Timing {
        query_set: None,
        started: false,
    };
    let made = std::cell::Cell::new(0);
    let mut runs = 0;
    for (card, picture) in [("flat card", &layer), ("noisy card", &noisy_layer)] {
        let copy_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("styles perf copy"),
            layout: &copy_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(picture.level(0)),
            }],
        });
        measure(&format!("4K copy pass, {card}"), &mut |encoder, set| {
            let writes = set.map(|query_set| wgpu::RenderPassTimestampWrites {
                query_set,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            });
            full_screen(encoder, copy_view, &copy, Some(&copy_group), writes);
        });
        measure(
            &format!("Drop Shadow + Outer Glow apply, {card}"),
            &mut |encoder, set| {
                styler
                    .encode(&device, encoder, picture, size, (&styles, 1.0), set)
                    .unwrap_or_else(|e| panic!("{e}"));
                runs += 1;
                if runs == 10 {
                    made.set(pool.made());
                }
            },
        );

        // Where the apply's GPU time goes, stage by stage.
        gpu_only("  alpha extraction alone", &mut |encoder, _| {
            styler
                .draw_masks(
                    &device,
                    encoder,
                    picture,
                    size,
                    &extraction_alone,
                    &mut untimed(),
                )
                .unwrap_or_else(|e| panic!("{e}"));
        });
        gpu_only("  extraction and blurs", &mut |encoder, _| {
            styler
                .draw_masks(&device, encoder, picture, size, masks_plan, &mut untimed())
                .unwrap_or_else(|e| panic!("{e}"));
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let masks = styler
            .draw_masks(
                &device,
                &mut encoder,
                picture,
                size,
                masks_plan,
                &mut untimed(),
            )
            .unwrap_or_else(|e| panic!("{e}"));
        queue.submit([encoder.finish()]);
        gpu_only("  composite alone", &mut |encoder, _| {
            styler
                .draw_composite(
                    &device,
                    encoder,
                    picture,
                    size,
                    &planned,
                    Some(&masks),
                    None,
                    &mut untimed(),
                )
                .unwrap_or_else(|e| panic!("{e}"));
        });
    }
    assert_eq!(
        pool.made(),
        made.get(),
        "the measured runs took new textures"
    );
    println!(
        "mask: {}x{} texels at 1/{} of the canvas, margin {} px, blur taps {:?}",
        masks_plan.size.0,
        masks_plan.size.1,
        masks_plan.factor,
        masks_plan.margin,
        masks_plan.blurs.iter().map(Vec::len).collect::<Vec<_>>()
    );

    let mut encoder = device.create_command_encoder(&Default::default());
    let out = styler
        .apply(&device, &mut encoder, &layer, size, &styles, 1.0)
        .unwrap_or_else(|e| panic!("{e}"));
    queue.submit([encoder.finish()]);
    let probe = Gpu {
        adapter: gpu.adapter.clone(),
        device: device.clone(),
        queue: queue.clone(),
        adapter_name: gpu.adapter_name.clone(),
    };
    let pixels = read_back(&probe, &pool, &out, size);
    let at = |x: usize, y: usize| pixels[y * 3840 + x];
    println!(
        "probe: corner {:?}, shadow side {:?}, inside {:?}",
        at(10, 10),
        at(1920, 2006),
        at(1000, 600)
    );
    assert_eq!(at(10, 10), [0.0; 4], "nothing reaches the far corner");
    assert!(at(1920, 2006)[3] > 0.05, "the shadow and glow are drawn");
}

#[test]
fn styling_again_takes_no_new_textures() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let layer = square(GREY);
    for _ in 0..3 {
        bench.style(&layer, &every_style()).unwrap();
    }
    let made = bench.pool.made();
    for _ in 0..3 {
        bench.style(&layer, &every_style()).unwrap();
    }
    assert_eq!(bench.pool.made(), made);
}

/// The canvas-size identity placement, at `opacity`, in the blend mode `blend`.
fn whole(opacity: f32, blend: &str) -> crate::compositing::LayerPlacement {
    let side = CANVAS as f32;
    crate::compositing::LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, side, side],
        viewport: [0.0, 0.0, side, side],
        opacity,
        blend_mode: crate::compositing::blend_index(blend).expect("a blend mode"),
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    }
}

#[test]
fn styled_layers_blended_in_place_match_the_round_trip() {
    // Deferred styled pictures in normal runs, broken by a multiply layer, composite to the same bits whether the
    // accumulator blends them in place or each pass reads one accumulator and writes the other.
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let device = &bench.gpu.device;
    let float16 = crate::working::WorkingFormat::Float16;
    let blended = crate::compositing::Compositor::with_pool(
        device,
        bench.format,
        float16,
        bench.pool.clone(),
    );
    let round_trip = crate::compositing::Compositor::with_pool(
        device,
        bench.format,
        float16,
        bench.pool.clone(),
    )
    .without_blending();
    let layer = upload(&bench.gpu, &bench.pool, bench.format, SIZE, &disc());
    let gradient: Vec<[f32; 4]> = (0..CANVAS * CANVAS)
        .map(|i| {
            let (x, y) = ((i % CANVAS) as f32 / 160.0, (i / CANVAS) as f32 / 160.0);
            [0.2 + 0.6 * x, 0.7 - 0.5 * y, 0.4, 0.6 + 0.4 * x]
        })
        .collect();
    let base = upload(&bench.gpu, &bench.pool, bench.format, SIZE, &gradient);
    let ramp: Vec<[f32; 4]> = (0..CANVAS * CANVAS)
        .map(|i| {
            let m = 1.0 - (i % CANVAS) as f32 / 200.0;
            [m, m, m, 1.0]
        })
        .collect();
    let mask = upload(&bench.gpu, &bench.pool, bench.format, SIZE, &ramp);
    let mut encoder = device.create_command_encoder(&Default::default());
    let styled = bench
        .styler
        .defer(device, &mut encoder, &layer, SIZE, &every_style(), 0.8)
        .unwrap();
    bench.gpu.queue.submit([encoder.finish()]);
    let layers = [
        (
            whole(1.0, "normal"),
            crate::compositing::CompositeSource::from(&base),
            None,
        ),
        (
            whole(0.9, "normal"),
            crate::compositing::CompositeSource::from(&styled),
            Some(&mask),
        ),
        (
            whole(0.7, "multiply"),
            crate::compositing::CompositeSource::from(&layer),
            None,
        ),
        (
            whole(0.6, "normal"),
            crate::compositing::CompositeSource::from(&styled),
            None,
        ),
        (
            whole(1.0, "normal"),
            crate::compositing::CompositeSource::from(&layer),
            Some(&mask),
        ),
    ];
    let draw = |compositor: &crate::compositing::Compositor| {
        let target = bench.pool.take(
            device,
            "styles test composite",
            SIZE,
            bench.format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        compositor.encode_picture_layers(device, &mut encoder, target.texture(), &layers);
        bench.gpu.queue.submit([encoder.finish()]);
        read_back(&bench.gpu, &bench.pool, &Picture::from_pooled(target), SIZE)
    };
    let (a, b) = (draw(&blended), draw(&round_trip));
    let differing = (a.iter().zip(&b))
        .flat_map(|(x, y)| x.iter().zip(y))
        .filter(|(x, y)| x.to_bits() != y.to_bits())
        .count();
    assert_eq!(differing, 0, "{differing} channels differ");
}

#[test]
fn a_deferred_styled_picture_composites_as_its_applied_styles_do() {
    let bench = Bench::new(wgpu::TextureFormat::Rgba16Float);
    let device = &bench.gpu.device;
    let compositor = crate::compositing::Compositor::with_pool(
        device,
        bench.format,
        crate::working::WorkingFormat::Float16,
        bench.pool.clone(),
    );
    let layer = upload(&bench.gpu, &bench.pool, bench.format, SIZE, &disc());
    // A coloured gradient under the layer, and a raster mask fading it out from left to right.
    let gradient: Vec<[f32; 4]> = (0..CANVAS * CANVAS)
        .map(|i| {
            let (x, y) = ((i % CANVAS) as f32 / 160.0, (i / CANVAS) as f32 / 160.0);
            [0.2 + 0.6 * x, 0.7 - 0.5 * y, 0.4, 1.0]
        })
        .collect();
    let base = upload(&bench.gpu, &bench.pool, bench.format, SIZE, &gradient);
    let ramp: Vec<[f32; 4]> = (0..CANVAS * CANVAS)
        .map(|i| {
            let m = 1.0 - (i % CANVAS) as f32 / 200.0;
            [m, m, m, 1.0]
        })
        .collect();
    let mask = upload(&bench.gpu, &bench.pool, bench.format, SIZE, &ramp);
    let styles = every_style();
    let draw = |top: crate::compositing::CompositeSource<'_>| {
        let target = bench.pool.take(
            device,
            "styles test composite",
            SIZE,
            bench.format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        compositor.encode_picture_layers(
            device,
            &mut encoder,
            target.texture(),
            &[
                (
                    whole(1.0, "normal"),
                    crate::compositing::CompositeSource::from(&base),
                    None,
                ),
                (whole(0.7, "multiply"), top, Some(&mask)),
            ],
        );
        bench.gpu.queue.submit([encoder.finish()]);
        read_back(&bench.gpu, &bench.pool, &Picture::from_pooled(target), SIZE)
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    let applied: Picture = bench
        .styler
        .apply(device, &mut encoder, &layer, SIZE, &styles, 0.8)
        .unwrap();
    let deferred: crate::compositing::StyledPicture = bench
        .styler
        .defer(device, &mut encoder, &layer, SIZE, &styles, 0.8)
        .unwrap();
    bench.gpu.queue.submit([encoder.finish()]);
    let (want, got, unstyled) = (
        draw((&applied).into()),
        draw((&deferred).into()),
        draw((&layer).into()),
    );
    let worst = want
        .iter()
        .zip(&got)
        .flat_map(|(w, g)| w.iter().zip(g).map(|(a, b)| (a - b).abs()))
        .fold(0.0f32, f32::max);
    // The applied picture is rounded to half floats before it is composited; the deferred one is not.
    assert!(
        worst <= 2e-3,
        "the deferred picture composites {worst} away"
    );
    let styled_pixels = want
        .iter()
        .zip(&unstyled)
        .filter(|(w, u)| w.iter().zip(*u).any(|(a, b)| (a - b).abs() > 0.05))
        .count();
    assert!(
        styled_pixels > 1000,
        "the styles change only {styled_pixels} pixels"
    );

    // Drawn on its own, a deferred picture is its applied styles.
    let target = bench.pool.take(
        device,
        "styles test placed",
        SIZE,
        bench.format,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    compositor.encode_placed(
        device,
        &mut encoder,
        target.texture(),
        (&whole(1.0, "normal"), &deferred, None),
    );
    bench.gpu.queue.submit([encoder.finish()]);
    let placed = read_back(&bench.gpu, &bench.pool, &Picture::from_pooled(target), SIZE);
    let alone = read_back(&bench.gpu, &bench.pool, &applied, SIZE);
    assert_eq!(
        placed, alone,
        "a placed deferred picture differs from its applied styles"
    );
}

#[test]
fn the_compositors_styled_layer_module_validates_with_the_composite_as_group_1() {
    for working in [
        crate::working::WorkingFormat::Float16,
        crate::working::WorkingFormat::Float32,
    ] {
        let source = crate::compositing::styled_layer_wgsl(working);
        let module = wgpu::naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{working:?}: {e:?}"));
        let groups: Vec<u32> = module
            .global_variables
            .iter()
            .filter_map(|(_, var)| var.binding.as_ref().map(|b| b.group))
            .collect();
        assert!(groups.contains(&0) && groups.contains(&1) && groups.iter().all(|g| *g <= 1));
    }
    assert!(!COMPOSITE_WGSL.contains("@group(1)"));
    assert_eq!(SPECS[COMPOSITE].entry, "composite");
}
