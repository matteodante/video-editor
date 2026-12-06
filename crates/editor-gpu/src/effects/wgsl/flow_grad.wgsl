struct U { w: u32, h: u32, a: u32, b: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> img: array<f32>;
@group(0) @binding(2) var<storage, read_write> gr: array<vec2<f32>>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let xm = max(g.x, 1u) - 1u; let xp = min(g.x + 1u, u.w - 1u);
  let ym = max(g.y, 1u) - 1u; let yp = min(g.y + 1u, u.h - 1u);
  let r0 = ym * u.w; let r1 = g.y * u.w; let r2 = yp * u.w;
  let gx = (3.0 * (img[r0 + xp] - img[r0 + xm]) + 10.0 * (img[r1 + xp] - img[r1 + xm]) + 3.0 * (img[r2 + xp] - img[r2 + xm])) / 32.0;
  let gy = (3.0 * (img[r2 + xm] - img[r0 + xm]) + 10.0 * (img[r2 + g.x] - img[r0 + g.x]) + 3.0 * (img[r2 + xp] - img[r0 + xp])) / 32.0;
  gr[r1 + g.x] = vec2<f32>(gx, gy);
}