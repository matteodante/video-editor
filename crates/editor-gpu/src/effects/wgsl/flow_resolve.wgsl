// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.resolve. Edit there or re-run the tool.
struct U { n: u32, bits: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> z: array<u32>;
@group(0) @binding(2) var<storage, read> f01: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read> f10: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> ft: array<vec4<f32>>;
@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.n) { return; }
  let v = z[g.x];
  if (v == 0xffffffffu) { ft[g.x] = vec4<f32>(0.0); return; }
  let index = v & ((1u << u.bits) - 1u);
  var f = f01[index];
  if (((v >> u.bits) & 1u) == 1u) { f = -f10[index]; }
  ft[g.x] = vec4<f32>(f, 1.0, 0.0);
}