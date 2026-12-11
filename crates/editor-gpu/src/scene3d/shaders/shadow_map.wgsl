// Depth-only shadow map pass for Spot and Directional 3D lights.
// Renders into a quadrant of the pooled 2x2 Depth32Float shadow atlas.

struct ShadowUniforms {
    mvp: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> shadow: ShadowUniforms;

@vertex
fn vs(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return shadow.mvp * vec4<f32>(position, 1.0);
}
