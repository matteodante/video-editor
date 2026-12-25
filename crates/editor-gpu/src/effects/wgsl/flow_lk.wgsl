struct U { w: u32, h: u32, R: i32, maxStep: f32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> gr: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> It: array<f32>;
@group(0) @binding(3) var<storage, read> fin: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> fout: array<vec2<f32>>;
fn around(p: vec2<i32>) -> vec2<f32> {
  var sum = vec2<f32>(0.0);
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let q = clamp(p + 2 * vec2<i32>(i, j), vec2<i32>(0), vec2<i32>(i32(u.w), i32(u.h)) - 1);
      sum += fin[q.y * i32(u.w) + q.x];
    }
  }
  return sum / 9.0;
}
// The motion of a point that leaves the picture: nothing shows where it went, so the motion further in is carried on
// to it in a straight line.
fn continued(p: vec2<i32>, flow: vec2<f32>) -> vec2<f32> {
  let to = vec2<f32>(p) + flow;
  let beyond = to - clamp(to, vec2<f32>(0.0), vec2<f32>(f32(u.w), f32(u.h)) - 1.0);
  let back = sign(beyond) * (min(ceil(abs(beyond)), vec2<f32>(f32(u.w), f32(u.h)) / 8.0) + f32(u.R + 1));
  let near = around(p - vec2<i32>(back));
  let far = around(p - vec2<i32>(2.0 * back));
  let more = near - far;
  return near + more * min(1.0, (0.25 * length(near) + 0.5) / max(length(more), 1e-6));
}
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let idx = g.y * u.w + g.x;
  if (It[idx] > 1e8) { fout[idx] = continued(vec2<i32>(g.xy), fin[idx]); return; }
  var sxx = 0.0; var sxy = 0.0; var syy = 0.0; var bx = 0.0; var by = 0.0;
  let W = i32(u.w); let H = i32(u.h);
  for (var j = -u.R; j <= u.R; j++) {
    let y = clamp(i32(g.y) + j, 0, H - 1);
    for (var i = -u.R; i <= u.R; i++) {
      let x = clamp(i32(g.x) + i, 0, W - 1);
      let k = y * W + x;
      let t = It[k];
      if (t > 1e8) { continue; }
      let d = gr[k];
      sxx += d.x * d.x; sxy += d.x * d.y; syy += d.y * d.y;
      bx += d.x * t; by += d.y * t;
    }
  }
  let n = f32((2 * u.R + 1) * (2 * u.R + 1));
  let reg = 8.0 * n;
  let a = sxx + reg; let d = syy + reg;
  let det = a * d - sxy * sxy;
  var step = select(vec2<f32>(0.0), vec2<f32>(-(d * bx - sxy * by) / det, -(-sxy * bx + a * by) / det), det > 1e-6);
  let len = length(step);
  if (len > u.maxStep) { step = step * (u.maxStep / len); }
  fout[idx] = fin[idx] + step;
}