// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.zero. Edit there or re-run the tool.
struct U { n: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read_write> ff: array<vec2<f32>>;
@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.n) { return; }
  ff[g.x] = vec2<f32>(0.0, 0.0);
}