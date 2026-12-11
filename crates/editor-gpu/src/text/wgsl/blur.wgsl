// Blurred text groups: each group's draws sit in a slot of an atlas page, at one texel per `scale` canvas pixels. Two
// passes blur every slot with its own Gaussian (bilinear tap pairs, reads clamped to the slot) and a third lays the
// slots on the canvas, upsampled bilinearly, in their draw order.

struct Group {
    // xy: the slot's top-left texel in the page, zw: its size in texels
    slot: vec4<f32>,
    // xy: the canvas pixel the slot's top-left corner lands on, z: canvas pixels per texel, w: the draw's alpha
    place: vec4<f32>,
    // x: the number of taps
    info: vec4<f32>,
    // (offset in texels, weight) pairs, two to a row; tap 0 is the centre, every other tap is read on both sides
    taps: array<vec4<f32>, 8>,
}

struct Sizes {
    // xy: the page in texels, zw: the canvas target in pixels
    value: vec4<f32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var bilinear: sampler;
@group(0) @binding(2) var<storage, read> groups: array<Group>;
@group(0) @binding(3) var<uniform> sizes: Sizes;

struct Varyings {
    @builtin(position) position: vec4<f32>,
    // where this pixel reads the page, in texture coordinates
    @location(0) uv: vec2<f32>,
    // xy: the slot's first texel centre, zw: its last, in texture coordinates: reads are clamped to them
    @location(1) @interpolate(flat) bounds: vec4<f32>,
    @location(2) @interpolate(flat) index: u32,
}

fn corner(v: u32) -> vec2<f32> {
    let x = select(0.0, 1.0, v == 1u || v == 4u || v == 5u);
    let y = select(0.0, 1.0, v == 2u || v == 3u || v == 5u);
    return vec2<f32>(x, y);
}

fn clip_space(at: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    let ndc = at / size * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}

// Every slot keeps two transparent texels inside its edges, so a read clamped to the slot's edge texel adds nothing,
// and none reaches a neighbouring slot.
fn bounds(slot: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(slot.xy + 0.5, slot.xy + slot.zw - 0.5) / sizes.value.xyxy;
}

@vertex
fn vs_page(@builtin(vertex_index) v: u32, @builtin(instance_index) p: u32) -> Varyings {
    let slot = groups[p].slot;
    let at = slot.xy + corner(v) * slot.zw;
    var out: Varyings;
    out.position = clip_space(at, sizes.value.xy);
    out.uv = at / sizes.value.xy;
    out.bounds = bounds(slot);
    out.index = p;
    return out;
}

@vertex
fn vs_canvas(@builtin(vertex_index) v: u32, @builtin(instance_index) p: u32) -> Varyings {
    let slot = groups[p].slot;
    let place = groups[p].place;
    let c = corner(v);
    var out: Varyings;
    out.position = clip_space(place.xy + c * slot.zw * place.z, sizes.value.zw);
    out.uv = (slot.xy + c * slot.zw) / sizes.value.xy;
    out.bounds = bounds(slot);
    out.index = p;
    return out;
}

fn fetch(uv: vec2<f32>, bounds: vec4<f32>) -> vec4<f32> {
    return textureSampleLevel(source, bilinear, clamp(uv, bounds.xy, bounds.zw), 0.0);
}

// The taps are read from the group's record in place: copying the record out and indexing the copy would put it in
// per-thread memory.
fn blur(in: Varyings, step: vec2<f32>) -> vec4<f32> {
    let p = in.index;
    let texel = step / sizes.value.xy;
    let count = u32(groups[p].info.x);
    var sum = fetch(in.uv, in.bounds) * groups[p].taps[0].y;
    for (var i = 1u; i < count; i++) {
        let row = groups[p].taps[i / 2u];
        let tap = select(row.xy, row.zw, (i & 1u) == 1u);
        let d = texel * tap.x;
        sum += (fetch(in.uv + d, in.bounds) + fetch(in.uv - d, in.bounds)) * tap.y;
    }
    return sum;
}

@fragment
fn fs_horizontal(in: Varyings) -> @location(0) vec4<f32> {
    return blur(in, vec2<f32>(1.0, 0.0));
}

@fragment
fn fs_vertical(in: Varyings) -> @location(0) vec4<f32> {
    return blur(in, vec2<f32>(0.0, 1.0));
}

@fragment
fn fs_composite(in: Varyings) -> @location(0) vec4<f32> {
    return fetch(in.uv, in.bounds) * groups[in.index].place.w;
}
