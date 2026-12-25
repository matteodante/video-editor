struct U { w: u32, h: u32, t: f32, bits: u32, scale: f32, cap: u32, a: u32, b: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> la: array<f32>;
@group(0) @binding(2) var<storage, read> lb: array<f32>;
@group(0) @binding(3) var<storage, read> f01: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read> f10: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read_write> z: array<atomic<u32>>;
fn lumaAt(which: u32, p: vec2<f32>) -> f32 {
  let q = vec2<f32>(clamp(p.x, 0.0, f32(u.w - 1u)), clamp(p.y, 0.0, f32(u.h - 1u)));
  let x0 = u32(floor(q.x)); let y0 = u32(floor(q.y));
  let x1 = min(x0 + 1u, u.w - 1u); let y1 = min(y0 + 1u, u.h - 1u);
  let fx = q.x - f32(x0); let fy = q.y - f32(y0);
  if (which == 0u) {
    return mix(mix(la[y0 * u.w + x0], la[y0 * u.w + x1], fx), mix(la[y1 * u.w + x0], la[y1 * u.w + x1], fx), fy);
  }
  return mix(mix(lb[y0 * u.w + x0], lb[y0 * u.w + x1], fx), mix(lb[y1 * u.w + x0], lb[y1 * u.w + x1], fx), fy);
}
fn flowAt(which: u32, p: vec2<f32>) -> vec2<f32> {
  let q = vec2<f32>(clamp(p.x, 0.0, f32(u.w - 1u)), clamp(p.y, 0.0, f32(u.h - 1u)));
  let x0 = u32(floor(q.x)); let y0 = u32(floor(q.y));
  let x1 = min(x0 + 1u, u.w - 1u); let y1 = min(y0 + 1u, u.h - 1u);
  let fx = q.x - f32(x0); let fy = q.y - f32(y0);
  if (which == 0u) {
    return mix(mix(f01[y0 * u.w + x0], f01[y0 * u.w + x1], fx), mix(f01[y1 * u.w + x0], f01[y1 * u.w + x1], fx), fy);
  }
  return mix(mix(f10[y0 * u.w + x0], f10[y0 * u.w + x1], fx), mix(f10[y1 * u.w + x0], f10[y1 * u.w + x1], fx), fy);
}
fn key(difference: f32, direction: u32, index: u32) -> u32 {
  let d = max(difference, 0.0);
  return (min(u32(d * u.scale), u.cap) << (u.bits + 1u)) | (direction << u.bits) | index;
}
fn lumaIn(which: u32, p: vec2<f32>) -> f32 {
  let q = vec2<u32>(clamp(p, vec2<f32>(0.0), vec2<f32>(f32(u.w), f32(u.h)) - 1.0));
  if (which == 0u) { return la[q.y * u.w + q.x]; }
  return lb[q.y * u.w + q.x];
}
// How badly the two pictures agree along the motion `flow` of the point `q` of picture `own`. When the two directions
// disagree one of them is wrong and only the pictures tell which, so that part counts up to a limit. A point that left
// the picture cannot be compared: it ranks behind any good match and ahead of a clearly wrong one.
fn mismatch(own: u32, q: vec2<f32>, flow: vec2<f32>) -> f32 {
  let to = q + flow;
  if (any(to < vec2<f32>(-0.5)) || any(to > vec2<f32>(f32(u.w), f32(u.h)) - 0.5)) { return 18.0; }
  var apart = 0.0;
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let side = 2.0 * vec2<f32>(f32(i), f32(j));
      apart += abs(lumaIn(own, q + side) - lumaAt(1u - own, to + side));
    }
  }
  return apart / 9.0 + min(8.0 * length(flow + flowAt(1u - own, to)), 16.0);
}
fn land(p: vec2<f32>, value: u32) {
  let b = vec2<i32>(floor(p));
  for (var j = 0; j <= 1; j++) {
    for (var i = 0; i <= 1; i++) {
      let x = b.x + i; let y = b.y + j;
      if (x >= 0 && y >= 0 && x < i32(u.w) && y < i32(u.h)) { atomicMin(&z[u32(y) * u.w + u32(x)], value); }
    }
  }
}
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let i = g.y * u.w + g.x;
  let q = vec2<f32>(f32(g.x), f32(g.y));
  let f = f01[i];
  land(q + u.t * f, key(mismatch(0u, q, f), 0u, i));
  let b = f10[i];
  land(q + (1.0 - u.t) * b, key(mismatch(1u, q, b), 1u, i));
}