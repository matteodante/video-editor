struct Flood {
    // x: the jump in pixels, yz: canvas size
    shape: vec4<f32>,
}

const NO_EDGE: f32 = -1.0e9;

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: Flood;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn alpha(p: vec2<i32>, canvas: vec2<i32>) -> f32 {
    if (any(p < vec2<i32>(0)) || any(p >= canvas)) {
        return 0.0;
    }
    return clamp(textureLoad(source, p, 0).a, 0.0, 1.0);
}

// The nearest point where the alpha, read linearly between this pixel's centre and one of its 8 neighbours',
// crosses 0.5.
@fragment
fn seed(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let canvas = vec2<i32>(params.shape.yz);
    let p = vec2<i32>(at.xy);
    let a = alpha(p, canvas);
    let inside = a >= 0.5;
    var edge = vec2<f32>(NO_EDGE);
    var nearest = 2.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let toward = vec2<i32>(x, y);
            let q = alpha(p + toward, canvas);
            if ((q >= 0.5) != inside) {
                let crossing = vec2<f32>(toward) * ((0.5 - a) / (q - a));
                if (length(crossing) < nearest) {
                    nearest = length(crossing);
                    edge = at.xy + crossing;
                }
            }
        }
    }
    return vec4<f32>(edge, 0.0, 0.0);
}

@fragment
fn flood(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let canvas = vec2<i32>(params.shape.yz);
    let jump = i32(params.shape.x);
    let p = vec2<i32>(at.xy);
    var edge = vec2<f32>(NO_EDGE);
    var nearest = 3.0e38;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2<i32>(x, y) * jump;
            if (all(q >= vec2<i32>(0)) && all(q < canvas)) {
                let candidate = textureLoad(source, q, 0).xy;
                let d = dot(candidate - at.xy, candidate - at.xy);
                if (candidate.x > NO_EDGE * 0.5 && d < nearest) {
                    nearest = d;
                    edge = candidate;
                }
            }
        }
    }
    return vec4<f32>(edge, 0.0, 0.0);
}
