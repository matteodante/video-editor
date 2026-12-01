// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.lk. Edit there or re-run the tool.
struct U { w: u32, h: u32, R: i32, maxStep: f32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> gr: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> It: array<f32>;
@group(0) @binding(3) var<storage, read> fin: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> fout: array<vec2<f32>>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  var sxx = 0.0; var sxy = 0.0; var syy = 0.0; var bx = 0.0; var by = 0.0;
  let W = i32(u.w); let H = i32(u.h);
  for (var j = -u.R; j <= u.R; j++) {
    let y = clamp(i32(g.y) + j, 0, H - 1);
    for (var i = -u.R; i <= u.R; i++) {
      let x = clamp(i32(g.x) + i, 0, W - 1);
      let k = y * W + x;
      let d = gr[k]; let t = It[k];
      sxx += d.x * d.x; sxy += d.x * d.y; syy += d.y * d.y;
      bx += d.x * t; by += d.y * t;
    }
  }
  let n = f32((2 * u.R + 1) * (2 * u.R + 1));
  let reg = 1.0 * n;
  let a = sxx + reg; let d = syy + reg;
  let det = a * d - sxy * sxy;
  var step = vec2<f32>(-(d * bx - sxy * by) / det, -(-sxy * bx + a * by) / det);
  let len = length(step);
  if (len > u.maxStep) { step = step * (u.maxStep / len); }
  let idx = g.y * u.w + g.x;
  fout[idx] = fin[idx] + step;
}