// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/motion-blur/vector-kernels.ts NEIGHBOR_WGSL. Edit there or re-run the tool.
struct U { fw: u32, fh: u32, T: u32, tw: u32, th: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var tiles: texture_2d<f32>;
@group(0) @binding(2) var neighbors: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= u.tw || g.y >= u.th) { return; }
  var best = vec2f(0.0);
  var bestLength = 0.0;
  for (var dy = -1; dy <= 1; dy++) {
    for (var dx = -1; dx <= 1; dx++) {
      let x = clamp(i32(g.x) + dx, 0, i32(u.tw) - 1);
      let y = clamp(i32(g.y) + dy, 0, i32(u.th) - 1);
      let v = textureLoad(tiles, vec2i(x, y), 0).xy;
      let l = dot(v, v);
      if (l > bestLength) { bestLength = l; best = v; }
    }
  }
  textureStore(neighbors, vec2i(g.xy), vec4f(best, 0.0, 0.0));
}
