struct U { w: u32, h: u32, a: u32, b: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> A: array<f32>;
@group(0) @binding(2) var<storage, read> B: array<f32>;
@group(0) @binding(3) var<storage, read> fl: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> It: array<f32>;
fn sampleB(p: vec2<f32>) -> f32 {
  let q = vec2<f32>(clamp(p.x, 0.0, f32(u.w - 1u)), clamp(p.y, 0.0, f32(u.h - 1u)));
  let x0 = u32(floor(q.x)); let y0 = u32(floor(q.y));
  let x1 = min(x0 + 1u, u.w - 1u); let y1 = min(y0 + 1u, u.h - 1u);
  let fx = q.x - f32(x0); let fy = q.y - f32(y0);
  let top = mix(B[y0 * u.w + x0], B[y0 * u.w + x1], fx);
  let bot = mix(B[y1 * u.w + x0], B[y1 * u.w + x1], fx);
  return mix(top, bot, fy);
}
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let i = g.y * u.w + g.x;
  let p = vec2<f32>(f32(g.x), f32(g.y)) + fl[i];
  // A point that left the picture has nothing to compare with: flow_lk skips it.
  if (any(p < vec2<f32>(-0.5)) || any(p > vec2<f32>(f32(u.w), f32(u.h)) - 0.5)) { It[i] = 1e9; return; }
  It[i] = sampleB(p) - A[i];
}