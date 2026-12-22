// Premultiplied-alpha area-weighted 2D mip downsample pass for 3D layer textures.
// Handles exact 1:1 base-level copy as well as odd/non-power-of-two downsampling without
// clamping scene-linear HDR RGB channels or bleeding dark transparent fringes.

struct MipParams {
    // xy: destination mip dimensions in pixels
    dst_size: vec4<f32>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> mip: MipParams;

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let src_size = vec2<i32>(textureDimensions(src_tex));
    let dst_size = vec2<i32>(mip.dst_size.xy);
    if (all(src_size == dst_size)) {
        return textureLoad(src_tex, vec2<i32>(position.xy), 0);
    }
    let dst = floor(position.xy);
    let scale = vec2<f32>(src_size) / vec2<f32>(dst_size);
    let p0 = dst * scale;
    let p1 = (dst + vec2<f32>(1.0)) * scale;
    let sx0 = i32(floor(p0.x));
    let sx1 = i32(ceil(p1.x));
    let sy0 = i32(floor(p0.y));
    let sy1 = i32(ceil(p1.y));
    var sum_rgb = vec3<f32>(0.0);
    var sum_a = 0.0;
    var sum_w = 0.0;
    for (var sy = sy0; sy < sy1; sy = sy + 1) {
        let wy = clamp(min(f32(sy + 1), p1.y) - max(f32(sy), p0.y), 0.0, 1.0);
        for (var sx = sx0; sx < sx1; sx = sx + 1) {
            let wx = clamp(min(f32(sx + 1), p1.x) - max(f32(sx), p0.x), 0.0, 1.0);
            let w = wx * wy;
            let t = textureLoad(src_tex, clamp(vec2<i32>(sx, sy), vec2<i32>(0), src_size - 1), 0);
            let a = clamp(t.a, 0.0, 1.0);
            sum_rgb = sum_rgb + t.rgb * (a * w);
            sum_a = sum_a + a * w;
            sum_w = sum_w + w;
        }
    }
    let alpha = select(0.0, sum_a / sum_w, sum_w > 0.0);
    let rgb = select(vec3<f32>(0.0), sum_rgb / sum_a, sum_a > 1e-6);
    return vec4<f32>(rgb, alpha);
}
