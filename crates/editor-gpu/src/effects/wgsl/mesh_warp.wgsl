// GPU tessellated bicubic Mesh Warp and 12-point Coons Bezier Warp shader pass.

struct MeshWarpUniforms {
    // 12-point Bezier Warp control points packed as 6 vec4f: (x0, y0, x1, y1)
    p0_p1: vec4<f32>,   // top_left, top_tangent_left
    p2_p3: vec4<f32>,   // top_tangent_right, top_right
    p4_p5: vec4<f32>,   // right_tangent_top, right_tangent_bottom
    p6_p7: vec4<f32>,   // bottom_right, bottom_tangent_right
    p8_p9: vec4<f32>,   // bottom_tangent_left, bottom_left
    p10_p11: vec4<f32>, // left_tangent_bottom, left_tangent_top
    // x: opacity; y: use_bezier_eval (0=mesh vertex dst_pos, 1=eval 12-point Coons in VS);
    // z: is_identity (1.0 forces exact integer texel pass-through); w: unused
    params: vec4<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: MeshWarpUniforms;

struct VsIn {
    @location(0) dst_pos: vec2<f32>,
    @location(1) src_uv: vec2<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn eval_cubic(p0: vec2<f32>, p1: vec2<f32>, p2: vec2<f32>, p3: vec2<f32>, t: f32) -> vec2<f32> {
    let mt = 1.0 - t;
    let mt2 = mt * mt;
    let t2 = t * t;
    return (mt2 * mt) * p0 + (3.0 * mt2 * t) * p1 + (3.0 * mt * t2) * p2 + (t2 * t) * p3;
}

fn eval_bezier_coons(uv: vec2<f32>) -> vec2<f32> {
    let s = clamp(uv.x, 0.0, 1.0);
    let t = clamp(uv.y, 0.0, 1.0);
    let tl = u.p0_p1.xy;
    let top_tl = u.p0_p1.zw;
    let top_tr = u.p2_p3.xy;
    let tr = u.p2_p3.zw;
    let right_t = u.p4_p5.xy;
    let right_b = u.p4_p5.zw;
    let br = u.p6_p7.xy;
    let bot_tr = u.p6_p7.zw;
    let bot_tl = u.p8_p9.xy;
    let bl = u.p8_p9.zw;
    let left_b = u.p10_p11.xy;
    let left_t = u.p10_p11.zw;

    let top = eval_cubic(tl, top_tl, top_tr, tr, s);
    let bot = eval_cubic(bl, bot_tl, bot_tr, br, s);
    let left = eval_cubic(tl, left_t, left_b, bl, t);
    let right = eval_cubic(tr, right_t, right_b, br, t);

    let ms = 1.0 - s;
    let mt = 1.0 - t;
    let bilinear = ms * mt * tl + s * mt * tr + ms * t * bl + s * t * br;
    return mt * top + t * bot + ms * left + s * right - bilinear;
}

@vertex
fn vs_warp(v: VsIn) -> VsOut {
    var dst = v.dst_pos;
    if (u.params.z > 0.5) {
        dst = v.src_uv;
    } else if (u.params.y > 0.5) {
        dst = eval_bezier_coons(v.src_uv);
    }
    var out: VsOut;
    out.clip_pos = vec4<f32>(dst.x * 2.0 - 1.0, 1.0 - dst.y * 2.0, 0.0, 1.0);
    out.uv = v.src_uv;
    return out;
}

fn load_straight(coord: vec2<i32>, max_i: vec2<i32>) -> vec4<f32> {
    let c = textureLoad(picture, clamp(coord, vec2<i32>(0), max_i), 0);
    let a = clamp(c.a, 0.0, 1.0);
    let rgb = clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)); // float32: let rgb = c.rgb;
    return vec4<f32>(rgb, a);
}

fn load_premul(coord: vec2<i32>, max_i: vec2<i32>) -> vec4<f32> {
    let c = load_straight(coord, max_i);
    return vec4<f32>(c.rgb * c.a, c.a);
}

@fragment
fn fs_warp(in: VsOut) -> @location(0) vec4<f32> {
    let dim = vec2<i32>(textureDimensions(picture));
    let max_i = max(dim - vec2<i32>(1), vec2<i32>(0));
    let opacity = clamp(u.params.x, 0.0, 1.0);

    if (u.params.z > 0.5) {
        let exact = load_straight(vec2<i32>(floor(in.uv * vec2<f32>(dim))), max_i);
        return vec4<f32>(exact.rgb, exact.a * opacity);
    }

    let s = in.uv * vec2<f32>(dim) - vec2<f32>(0.5);
    let r = round(s);
    if (abs(s.x - r.x) < 1e-4 && abs(s.y - r.y) < 1e-4) {
        let exact = load_straight(vec2<i32>(r), max_i);
        return vec4<f32>(exact.rgb, exact.a * opacity);
    }

    let i0 = vec2<i32>(floor(s));
    let f = s - floor(s);
    let c00 = load_premul(i0, max_i);
    let c10 = load_premul(i0 + vec2<i32>(1, 0), max_i);
    let c01 = load_premul(i0 + vec2<i32>(0, 1), max_i);
    let c11 = load_premul(i0 + vec2<i32>(1, 1), max_i);
    let premul = mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
    let a = premul.a * opacity;
    if (a <= 1e-6) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(premul.rgb / max(premul.a, 1e-6), a);
}
