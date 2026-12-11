// 3D wireframe / camera frustum / viewport gizmo line-list overlay pass.

struct WireframeUniforms {
    view_proj: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> wire: WireframeUniforms;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip_pos = wire.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let a = clamp(in.color.a, 0.0, 1.0);
    return vec4<f32>(in.color.rgb * a, a);
}
