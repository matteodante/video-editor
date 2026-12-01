// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts FLOW_KERNELS.fill. Edit there or re-run the tool.
struct U { w: u32, h: u32, a: u32, b: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> fin: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> fout: array<vec4<f32>>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let c = fin[g.y * u.w + g.x];
  if (c.z > 0.0) { fout[g.y * u.w + g.x] = c; return; }
  var sum = vec2<f32>(0.0);
  var n = 0.0;
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let x = i32(g.x) + i; let y = i32(g.y) + j;
      if (x < 0 || y < 0 || x >= i32(u.w) || y >= i32(u.h)) { continue; }
      let o = fin[u32(y) * u.w + u32(x)];
      if (o.z > 0.0) { sum += o.xy; n += 1.0; }
    }
  }
  if (n > 0.0) { fout[g.y * u.w + g.x] = vec4<f32>(sum / n, 1.0, 0.0); } else { fout[g.y * u.w + g.x] = c; }
}