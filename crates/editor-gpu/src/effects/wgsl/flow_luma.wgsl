struct U { W: u32, H: u32, w: u32, h: u32, s: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var frame: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> outl: array<f32>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  var acc = 0.0;
  if (u.s == 1u) {
    let cx = i32(min(g.x, u.W - 1u));
    let cy = i32(min(g.y, u.H - 1u));
    for (var j = -1; j <= 1; j++) {
      let wy = select(1.0, 2.0, j == 0);
      let y = clamp(cy + j, 0, i32(u.H) - 1);
      for (var i = -1; i <= 1; i++) {
        let wx = select(1.0, 2.0, i == 0);
        let x = clamp(cx + i, 0, i32(u.W) - 1);
        let c = textureLoad(frame, vec2<i32>(x, y), 0).rgb;
        acc += wx * wy * (0.299 * c.r + 0.587 * c.g + 0.114 * c.b);
      }
    }
    outl[g.y * u.w + g.x] = 255.0 * acc / 16.0;
    return;
  }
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