// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.up. Edit there or re-run the tool.
struct U { w: u32, h: u32, wc: u32, hc: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> fc: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> ff: array<vec2<f32>>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let rx = f32(u.w) / f32(u.wc); let ry = f32(u.h) / f32(u.hc);
  let px = clamp((f32(g.x) + 0.5) / rx - 0.5, 0.0, f32(u.wc - 1u));
  let py = clamp((f32(g.y) + 0.5) / ry - 0.5, 0.0, f32(u.hc - 1u));
  let x0 = u32(floor(px)); let y0 = u32(floor(py));
  let x1 = min(x0 + 1u, u.wc - 1u); let y1 = min(y0 + 1u, u.hc - 1u);
  let fx = px - f32(x0); let fy = py - f32(y0);
  let top = mix(fc[y0 * u.wc + x0], fc[y0 * u.wc + x1], fx);
  let bot = mix(fc[y1 * u.wc + x0], fc[y1 * u.wc + x1], fx);
  ff[g.y * u.w + g.x] = mix(top, bot, fy) * vec2<f32>(rx, ry);
}