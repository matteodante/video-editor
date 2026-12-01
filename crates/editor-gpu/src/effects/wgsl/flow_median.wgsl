// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.median. Edit there or re-run the tool.
struct U { w: u32, h: u32, a: u32, b: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> fin: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> fout: array<vec2<f32>>;
fn med9(v: ptr<function, array<f32, 9>>) -> f32 {
  for (var i = 0; i < 5; i++) {
    var m = i;
    for (var j = i + 1; j < 9; j++) { if ((*v)[j] < (*v)[m]) { m = j; } }
    let t = (*v)[i]; (*v)[i] = (*v)[m]; (*v)[m] = t;
  }
  return (*v)[4];
}
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  var vx: array<f32, 9>; var vy: array<f32, 9>;
  var n = 0;
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let x = clamp(i32(g.x) + i, 0, i32(u.w) - 1);
      let y = clamp(i32(g.y) + j, 0, i32(u.h) - 1);
      let f = fin[y * i32(u.w) + x];
      vx[n] = f.x; vy[n] = f.y; n++;
    }
  }
  fout[g.y * u.w + g.x] = vec2<f32>(med9(&vx), med9(&vy));
}