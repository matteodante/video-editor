// Depth-only shadow map pass for Spot and Directional 3D lights.
struct ShadowUniforms {
    mvp: mat4x4<f32>,
    crop_bounds: vec4<f32>,
}

@group(0) @binding(0) var<uniform> shadow: ShadowUniforms;

struct ShadowVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) local_xy: vec2<f32>,
}

@vertex
fn vs(@location(0) position: vec3<f32>) -> ShadowVertex {
    return ShadowVertex(shadow.mvp * vec4<f32>(position, 1.0), position.xy);
}

@fragment
fn fs(in: ShadowVertex) {
    if (any(in.local_xy < shadow.crop_bounds.xy) || any(in.local_xy > shadow.crop_bounds.zw)) {
        discard;
    }
}
