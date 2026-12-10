struct Extract {
    // x: canvas pixels per mask texel (each entry point is for one), y: the mask's margin in canvas pixels,
    // zw: canvas size
    shape: vec4<f32>,
}

@group(0) @binding(0) var layer: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: Extract;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// The canvas pixels the mask texel at `at` covers start at the returned origin; the canvas is the smaller of its
// stated size and the layer's.
fn block(at: vec4<f32>, factor: i32) -> vec2<i32> {
    return vec2<i32>(at.xy) * factor - vec2<i32>(i32(params.shape.y));
}

fn canvas() -> vec2<i32> {
    return min(vec2<i32>(params.shape.zw), vec2<i32>(textureDimensions(layer)));
}

fn inside(origin: vec2<i32>, factor: i32) -> bool {
    return all(origin >= vec2<i32>(0)) && all(origin + vec2<i32>(factor) <= canvas());
}

// The mean alpha of a block that may cross the canvas's edge, where the canvas is surrounded by alpha 0.
fn edge_block(origin: vec2<i32>, factor: i32) -> f32 {
    let size = canvas();
    var sum = 0.0;
    for (var y = 0; y < factor; y++) {
        for (var x = 0; x < factor; x++) {
            let p = origin + vec2<i32>(x, y);
            if (all(p >= vec2<i32>(0)) && all(p < size)) {
                sum += clamp(textureLoad(layer, p, 0).a, 0.0, 1.0);
            }
        }
    }
    return sum / f32(factor * factor);
}

fn alpha4(p: vec2<i32>) -> vec4<f32> {
    return clamp(
        vec4<f32>(
            textureLoad(layer, p, 0).a,
            textureLoad(layer, p + vec2<i32>(1, 0), 0).a,
            textureLoad(layer, p + vec2<i32>(2, 0), 0).a,
            textureLoad(layer, p + vec2<i32>(3, 0), 0).a,
        ),
        vec4<f32>(0.0),
        vec4<f32>(1.0),
    );
}

// One entry point per factor, its reads unrolled so they are all in flight at once.

@fragment
fn extract_1(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(edge_block(block(at, 1), 1), 0.0, 0.0, 0.0);
}

@fragment
fn extract_2(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let origin = block(at, 2);
    if (!inside(origin, 2)) {
        return vec4<f32>(edge_block(origin, 2), 0.0, 0.0, 0.0);
    }
    let a = clamp(
        vec4<f32>(
            textureLoad(layer, origin, 0).a,
            textureLoad(layer, origin + vec2<i32>(1, 0), 0).a,
            textureLoad(layer, origin + vec2<i32>(0, 1), 0).a,
            textureLoad(layer, origin + vec2<i32>(1, 1), 0).a,
        ),
        vec4<f32>(0.0),
        vec4<f32>(1.0),
    );
    return vec4<f32>(dot(a, vec4<f32>(0.25)), 0.0, 0.0, 0.0);
}

@fragment
fn extract_4(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let origin = block(at, 4);
    if (!inside(origin, 4)) {
        return vec4<f32>(edge_block(origin, 4), 0.0, 0.0, 0.0);
    }
    let rows = alpha4(origin) + alpha4(origin + vec2<i32>(0, 1)) + alpha4(origin + vec2<i32>(0, 2))
        + alpha4(origin + vec2<i32>(0, 3));
    return vec4<f32>(dot(rows, vec4<f32>(1.0 / 16.0)), 0.0, 0.0, 0.0);
}
