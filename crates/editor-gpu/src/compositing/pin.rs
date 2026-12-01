//! Corner pin (`editor_types::compose::PinMesh`) via O(1) single-quad inverse homography warp
//! into a half-float texture of the canvas's size (`Rgba16Float`), with analytic octagonal edge
//! coverage, which the compositor then lays under the layer's matrix, blend mode, opacity, and masks.

use crate::pool::TexturePool;
use editor_types::compose::PinMesh;

use super::{Compositor, Picture, pipeline, texture_entry, uniform, uniform_entry};

const PIN_WGSL: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> pin: Pin;
struct Pin {
    // xy: unpinned box size; zw: unpinned box origin in target coordinates
    frame: vec4f,
    // xy: source rect origin in input texels; zw: source rect size in input texels
    src_rect: vec4f,
    // the homography's inverse, row by row (xyz)
    inv0: vec4f,
    inv1: vec4f,
    inv2: vec4f,
    // the pinned quad's corners in target coordinates (TL, TR, BR, BL)
    quad01: vec4f,
    quad23: vec4f,
}

fn texel(i: vec2i, smin: vec2i, smax: vec2i) -> vec4f {
    return textureLoad(picture, clamp(i, smin, smax), 0);
}

// bilinear over texel centres clamped within src_rect, premultiplied out
fn bilinear(s: vec2f) -> vec4f {
    let dim = vec2i(textureDimensions(picture));
    let smin = max(vec2i(0), vec2i(floor(pin.src_rect.xy)));
    let smax = min(dim - 1, max(smin, vec2i(ceil(pin.src_rect.xy + pin.src_rect.zw)) - 1));
    let i = vec2i(floor(s));
    let f = s - floor(s);
    let t = array<vec4f, 4>(
        texel(i, smin, smax),
        texel(i + vec2i(1, 0), smin, smax),
        texel(i + vec2i(0, 1), smin, smax),
        texel(i + vec2i(1, 1), smin, smax),
    );
    let w = array<f32, 4>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    var out = vec4f(0.0);
    for (var k = 0; k < 4; k++) {
        out += vec4f(t[k].rgb * t[k].a, t[k].a) * w[k];
    }
    return out;
}

// twice the signed area of (a, b, p)
fn edge(a: vec2f, b: vec2f, p: vec2f) -> f32 {
    return (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
}

// the distance of `p` outside the line a -> b of a polygon wound `s` (negative inside)
fn outside(a: vec2f, b: vec2f, p: vec2f, s: f32) -> f32 {
    let len = length(b - a);
    if (len <= 1e-6) {
        return 1e6;
    }
    return -s * edge(a, b, p) / len;
}

// the picture's own edge coverage at `p`, its quad q0 q1 q2 q3: half a pixel less the distance outside it, outside two
// sides at once the octagonal distance
fn picture_coverage(p: vec2f, q0: vec2f, q1: vec2f, q2: vec2f, q3: vec2f) -> f32 {
    let tri = edge(q0, q1, q2);
    let s = select(sign(edge(q0, q2, q3)), sign(tri), abs(tri) > 1e-6);
    if (s == 0.0) {
        return 0.0;
    }
    let ox = max(outside(q0, q1, p, s), outside(q2, q3, p, s));
    let oy = max(outside(q1, q2, p, s), outside(q3, q0, p, s));
    var dist = max(ox, oy);
    if (ox > 0.0 && oy > 0.0) {
        dist = max(ox, oy) + 0.41421356 * min(ox, oy);
    }
    return clamp(0.5 - dist, 0.0, 1.0);
}

@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let xy = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let p = position.xy;
    let cov = picture_coverage(p, pin.quad01.xy, pin.quad01.zw, pin.quad23.xy, pin.quad23.zw);
    if (cov <= 0.0) {
        return vec4f(0.0);
    }
    let q = vec3f(p - pin.frame.zw, 1.0);
    let h = vec3f(dot(pin.inv0.xyz, q), dot(pin.inv1.xyz, q), dot(pin.inv2.xyz, q));
    if (h.z <= 0.0) {
        return vec4f(0.0);
    }
    let src_uv = (h.xy / h.z) / max(pin.frame.xy, vec2f(1.0));
    let src = pin.src_rect.xy + src_uv * pin.src_rect.zw;
    let v = bilinear(src - 0.5) * cov;
    return select(vec4f(0.0), vec4f(v.rgb / v.a, v.a), v.a > 0.0);
}
"#;

/// Single-quad projective corner-pin warper backed by `TexturePool`.
pub struct PinWarper {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    pool: TexturePool,
}

impl PinWarper {
    pub fn new(device: &wgpu::Device) -> Self {
        Self::with_pool(
            device,
            wgpu::TextureFormat::Rgba16Float,
            TexturePool::default(),
        )
    }

    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("corner pin"),
            entries: &[texture_entry(0), uniform_entry(1)],
        });
        let pipeline = pipeline(device, "corner pin", PIN_WGSL.to_string(), &layout, format);
        Self {
            pipeline,
            layout,
            format,
            pool,
        }
    }

    /// Records `picture` drawn by `mesh` into a new pooled picture of `size`, straight colour.
    pub fn warp(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        picture: &Picture,
        mesh: &PinMesh,
        size: (u32, u32),
    ) -> Picture {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let target = self
            .pool
            .take(device, "corner pin", size, self.format, usage);
        let i = mesh.inverse;
        let words = [
            mesh.size[0],
            mesh.size[1],
            mesh.origin[0],
            mesh.origin[1],
            mesh.src_rect[0],
            mesh.src_rect[1],
            mesh.src_rect[2],
            mesh.src_rect[3],
            i[0],
            i[1],
            i[2],
            0.0,
            i[3],
            i[4],
            i[5],
            0.0,
            i[6],
            i[7],
            i[8],
            0.0,
            mesh.quad[0][0],
            mesh.quad[0][1],
            mesh.quad[1][0],
            mesh.quad[1][1],
            mesh.quad[2][0],
            mesh.quad[2][1],
            mesh.quad[3][0],
            mesh.quad[3][1],
        ];
        let params = uniform(device, &words);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("corner pin"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(picture.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        Compositor::pass(encoder, target.view(), Some((&self.pipeline, &group)));
        Picture::from_pooled(target)
    }
}
