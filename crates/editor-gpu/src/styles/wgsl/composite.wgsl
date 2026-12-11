struct Style {
    // straight colour; a is the amount (opacity times the colour's alpha), 0 when the style is off
    color: vec4<f32>,
    // xy: offset in canvas pixels, z: spread gain, w: canvas pixels per mask texel (0 reads the layer's alpha)
    shape: vec4<f32>,
}

struct Bevel {
    highlight: vec4<f32>,
    shadow: vec4<f32>,
    // xyz: unit vector towards the light, w: its z (the lighting of a flat surface)
    light: vec4<f32>,
    // x: slope scale, w: canvas pixels per mask texel (0 reads the layer's alpha)
    shape: vec4<f32>,
}

struct Stroke {
    color: vec4<f32>,
    // x: width behind the layer, y: width on it, both in canvas pixels
    shape: vec4<f32>,
}

struct Composite {
    // x: the masks' margin in canvas pixels, yz: canvas size, w: the layer's opacity, scaling the styled result
    canvas: vec4<f32>,
    drop_shadow: Style,
    outer_glow: Style,
    inner_shadow: Style,
    inner_glow: Style,
    bevel: Bevel,
    stroke: Stroke,
}

const NO_EDGE: f32 = -1.0e9;

@group(0) @binding(0) var style_layer: texture_2d<f32>;
@group(0) @binding(1) var style_sampler: sampler;
@group(0) @binding(2) var<uniform> u: Composite;
@group(0) @binding(3) var drop_shadow_mask: texture_2d<f32>;
@group(0) @binding(4) var outer_glow_mask: texture_2d<f32>;
@group(0) @binding(5) var inner_shadow_mask: texture_2d<f32>;
@group(0) @binding(6) var inner_glow_mask: texture_2d<f32>;
@group(0) @binding(7) var bevel_mask: texture_2d<f32>;
@group(0) @binding(8) var stroke_edges: texture_2d<f32>;

fn layer_alpha(p: vec2<i32>) -> f32 {
    if (any(p < vec2<i32>(0)) || any(p >= vec2<i32>(u.canvas.yz))) {
        return 0.0;
    }
    return clamp(textureLoad(style_layer, p, 0).a, 0.0, 1.0);
}

fn alpha_at(x: vec2<f32>) -> f32 {
    let g = x - 0.5;
    let base = floor(g);
    let t = g - base;
    let p = vec2<i32>(base);
    let top = mix(layer_alpha(p), layer_alpha(p + vec2<i32>(1, 0)), t.x);
    let bottom = mix(layer_alpha(p + vec2<i32>(0, 1)), layer_alpha(p + vec2<i32>(1, 1)), t.x);
    return mix(top, bottom, t.y);
}

// A mask's margin is wider than its blur's reach, so its outermost texels are 0 and the clamp-to-edge sampler reads
// 0 anywhere beyond it.
fn mask_at(mask: texture_2d<f32>, factor: f32, x: vec2<f32>) -> f32 {
    if (factor == 0.0) {
        return alpha_at(x);
    }
    let uv = (x + u.canvas.x) / (factor * vec2<f32>(textureDimensions(mask)));
    return textureSampleLevel(mask, style_sampler, uv, 0.0).r;
}

fn spread(m: f32, gain: f32) -> f32 {
    return clamp(m * gain, 0.0, 1.0);
}

fn paint(color: vec4<f32>, coverage: f32) -> vec4<f32> {
    return vec4<f32>(color.rgb, 1.0) * (coverage * color.a);
}

fn over(top: vec4<f32>, bottom: vec4<f32>) -> vec4<f32> {
    return top + bottom * (1.0 - top.a);
}

fn screen(base: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    return base + light - base * light; // float32: return base + light - clamp(base, vec3<f32>(0.0), vec3<f32>(1.0)) * clamp(light, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn inner_active() -> bool {
    return u.inner_shadow.color.a > 0.0 || u.inner_glow.color.a > 0.0 || u.bevel.highlight.a > 0.0
        || u.bevel.shadow.a > 0.0 || (u.stroke.color.a > 0.0 && u.stroke.shape.y > 0.0);
}

// Signed distance from x to its nearest point of the layer's 50 % alpha contour, negative inside; beyond the flood's
// reach, far inside or out.
fn stroke_distance(edge: vec2<f32>, x: vec2<f32>, inside: bool) -> f32 {
    let d = select(distance(edge, x), 1.0e9, edge.x < NO_EDGE * 0.5);
    return select(d, -d, inside);
}

fn bevel(base: vec3<f32>, x: vec2<f32>) -> vec3<f32> {
    let factor = u.bevel.shape.w;
    let d = max(factor, 1.0);
    let hx = mask_at(bevel_mask, factor, x + vec2<f32>(d, 0.0)) - mask_at(bevel_mask, factor, x - vec2<f32>(d, 0.0));
    let hy = mask_at(bevel_mask, factor, x + vec2<f32>(0.0, d)) - mask_at(bevel_mask, factor, x - vec2<f32>(0.0, d));
    let k = u.bevel.shape.x / (2.0 * d);
    let n = normalize(vec3<f32>(-hx * k, -hy * k, 1.0));
    let lit = dot(n, u.bevel.light.xyz);
    let flat_lit = u.bevel.light.w;
    let highlight = clamp((lit - flat_lit) / max(1.0 - flat_lit, 1.0e-4), 0.0, 1.0);
    let shadow = clamp((flat_lit - lit) / max(flat_lit, 1.0e-4), 0.0, 1.0);
    var c = mix(base, screen(base, u.bevel.highlight.rgb), highlight * u.bevel.highlight.a);
    c = mix(c, c * u.bevel.shadow.rgb, shadow * u.bevel.shadow.a);
    return c;
}

// The styled layer at the canvas pixel centred at `x`, straight colour: what the styles' composite pass writes there
// and what the compositor's layer pass draws for a styled picture.
fn styled_at(x: vec2<f32>) -> vec4<f32> {
    let p = vec2<i32>(x);
    // Every read is issued before any is used, so they are in flight together; a style that is off reads nothing.
    // The layer comes in straight and the styled picture goes out straight; in between it is premultiplied.
    let source = textureLoad(style_layer, p, 0);
    var drop_shadow = 0.0;
    if (u.drop_shadow.color.a > 0.0) {
        drop_shadow = mask_at(drop_shadow_mask, u.drop_shadow.shape.w, x - u.drop_shadow.shape.xy);
    }
    var outer_glow = 0.0;
    if (u.outer_glow.color.a > 0.0) {
        outer_glow = mask_at(outer_glow_mask, u.outer_glow.shape.w, x);
    }
    var edge = vec2<f32>(NO_EDGE);
    if (u.stroke.color.a > 0.0) {
        edge = textureLoad(stroke_edges, p, 0).xy;
    }

    let a = clamp(source.a, 0.0, 1.0);
    // A style that is off has an amount of 0, so it paints nothing.
    var behind = over(
        paint(u.outer_glow.color, spread(outer_glow, u.outer_glow.shape.z)),
        paint(u.drop_shadow.color, spread(drop_shadow, u.drop_shadow.shape.z)),
    );
    var sd = 0.0;
    if (u.stroke.color.a > 0.0) {
        sd = stroke_distance(edge, x, a >= 0.5);
        if (u.stroke.shape.x > 0.0) {
            let cover = clamp(u.stroke.shape.x + 0.5 - sd, 0.0, 1.0) * clamp(sd + 1.5, 0.0, 1.0);
            behind = over(paint(u.stroke.color, cover), behind);
        }
    }

    var front = vec4<f32>(source.rgb * a, a);
    if (a > 1.0e-6 && inner_active()) {
        var glow = 1.0;
        if (u.inner_glow.color.a > 0.0) {
            glow = mask_at(inner_glow_mask, u.inner_glow.shape.w, x);
        }
        var lit = 1.0;
        if (u.inner_shadow.color.a > 0.0) {
            lit = mask_at(inner_shadow_mask, u.inner_shadow.shape.w, x - u.inner_shadow.shape.xy);
        }
        var c = source.rgb;
        if (u.inner_glow.color.a > 0.0) {
            let m = spread(1.0 - glow, u.inner_glow.shape.z);
            c = mix(c, screen(c, u.inner_glow.color.rgb), m * u.inner_glow.color.a);
        }
        if (u.inner_shadow.color.a > 0.0) {
            let m = spread(1.0 - lit, u.inner_shadow.shape.z);
            c = mix(c, c * u.inner_shadow.color.rgb, m * u.inner_shadow.color.a);
        }
        if (u.bevel.highlight.a > 0.0 || u.bevel.shadow.a > 0.0) {
            c = bevel(c, x);
        }
        if (u.stroke.color.a > 0.0 && u.stroke.shape.y > 0.0) {
            let cover = clamp(u.stroke.shape.y + 0.5 + sd, 0.0, 1.0) * clamp(1.5 - sd, 0.0, 1.0);
            c = mix(c, u.stroke.color.rgb, cover * u.stroke.color.a);
        }
        front = vec4<f32>(c * a, a);
    }
    let styled = (front + behind * (1.0 - a)) * u.canvas.w;
    return select(vec4<f32>(0.0), vec4<f32>(styled.rgb / styled.a, styled.a), styled.a > 1.0e-6);
}
