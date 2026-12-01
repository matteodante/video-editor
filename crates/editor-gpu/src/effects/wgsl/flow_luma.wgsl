// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.luma. Edit there or re-run the tool.
struct U { W: u32, H: u32, w: u32, h: u32, s: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var frame: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> outl: array<f32>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  var acc = 0.0;
  for (var j = 0u; j < u.s; j++) {
    for (var i = 0u; i < u.s; i++) {
      let x = min(g.x * u.s + i, u.W - 1u);
      let y = min(g.y * u.s + j, u.H - 1u);
      let c = textureLoad(frame, vec2<u32>(x, y), 0).rgb;
      acc += 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
    }
  }
  outl[g.y * u.w + g.x] = 255.0 * acc / f32(u.s * u.s);
}