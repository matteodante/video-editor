// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.down. Edit there or re-run the tool.
struct U { w: u32, h: u32, w2: u32, h2: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w2 || g.y >= u.h2) { return; }
  let x0 = min(g.x * 2u, u.w - 1u); let x1 = min(g.x * 2u + 1u, u.w - 1u);
  let y0 = min(g.y * 2u, u.h - 1u); let y1 = min(g.y * 2u + 1u, u.h - 1u);
  dst[g.y * u.w2 + g.x] = 0.25 * (src[y0 * u.w + x0] + src[y0 * u.w + x1] + src[y1 * u.w + x0] + src[y1 * u.w + x1]);
}