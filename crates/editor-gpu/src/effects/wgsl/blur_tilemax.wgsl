// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/motion-blur/vector-kernels.ts TILEMAX_WGSL. Edit there or re-run the tool.
struct U { fw: u32, fh: u32, T: u32, tw: u32, th: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var velocity: texture_2d<f32>;
@group(0) @binding(2) var tiles: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= u.tw || g.y >= u.th) { return; }
  var best = vec2f(0.0);
  var bestLength = 0.0;
  for (var y = g.y * u.T; y < min(g.y * u.T + u.T, u.fh); y++) {
    for (var x = g.x * u.T; x < min(g.x * u.T + u.T, u.fw); x++) {
      let m = textureLoad(velocity, vec2u(x, y), 0);
      let v = 0.5 * (m.xy - m.zw);
      let l = dot(v, v);
      if (l > bestLength) { bestLength = l; best = v; }
    }
  }
  textureStore(tiles, vec2i(g.xy), vec4f(best, 0.0, 0.0));
}
