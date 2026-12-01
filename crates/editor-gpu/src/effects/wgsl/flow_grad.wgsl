// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.grad. Edit there or re-run the tool.
struct U { w: u32, h: u32, a: u32, b: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> img: array<f32>;
@group(0) @binding(2) var<storage, read_write> gr: array<vec2<f32>>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let xm = max(g.x, 1u) - 1u; let xp = min(g.x + 1u, u.w - 1u);
  let ym = max(g.y, 1u) - 1u; let yp = min(g.y + 1u, u.h - 1u);
  let gx = 0.5 * (img[g.y * u.w + xp] - img[g.y * u.w + xm]);
  let gy = 0.5 * (img[yp * u.w + g.x] - img[ym * u.w + g.x]);
  gr[g.y * u.w + g.x] = vec2<f32>(gx, gy);
}