struct U { W: u32, H: u32, fw: u32, fh: u32, t: f32, sig: f32, rx: f32, ry: f32, edges: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var c0: texture_2d<f32>;
@group(0) @binding(2) var c1: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> f01: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read> f10: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read> ft: array<vec4<f32>>;
@group(0) @binding(6) var linSampler: sampler;

@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}

fn fieldAt(which: u32, p: vec2<f32>) -> vec2<f32> {
  let px = clamp((p.x + 0.5) / u.rx - 0.5, 0.0, f32(u.fw - 1u));
  let py = clamp((p.y + 0.5) / u.ry - 0.5, 0.0, f32(u.fh - 1u));
  let x0 = u32(floor(px)); let y0 = u32(floor(py));
  let x1 = min(x0 + 1u, u.fw - 1u); let y1 = min(y0 + 1u, u.fh - 1u);
  let fx = px - f32(x0); let fy = py - f32(y0);
  let i00 = y0 * u.fw + x0; let i10 = y0 * u.fw + x1; let i01 = y1 * u.fw + x0; let i11 = y1 * u.fw + x1;
  var a: vec2<f32>; var b: vec2<f32>; var c: vec2<f32>; var d: vec2<f32>;
  if (which == 0u) {
    a = f01[i00]; b = f01[i10]; c = f01[i01]; d = f01[i11];
  } else if (which == 1u) {
    a = f10[i00]; b = f10[i10]; c = f10[i01]; d = f10[i11];
  } else {
    a = ft[i00].xy; b = ft[i10].xy; c = ft[i01].xy; d = ft[i11].xy;
  }
  return mix(mix(a, b, fx), mix(c, d, fx), fy) * vec2<f32>(u.rx, u.ry);
}

fn catmullRom(f: f32) -> vec4<f32> {
  let f2 = f * f;
  let f3 = f2 * f;
  return vec4<f32>(-0.5 * f3 + f2 - 0.5 * f, 1.5 * f3 - 2.5 * f2 + 1.0, -1.5 * f3 + 2.0 * f2 + 0.5 * f, 0.5 * f3 - 0.5 * f2);
}

// 9-tap HW-bilinear Catmull-Rom: combines the two positive center lobes (w1, w2) per axis into one
// hardware bilinear fetch, mathematically matching 16-tap Catmull-Rom with 44% fewer fetches.
fn colAt(picture: texture_2d<f32>, p: vec2<f32>) -> vec4<f32> {
  let dim = vec2<f32>(f32(u.W), f32(u.H));
  let inv = 1.0 / dim;
  let q = clamp(p, vec2<f32>(0.0), dim - vec2<f32>(1.0));
  let base = floor(q);
  let wx = catmullRom(q.x - base.x);
  let wy = catmullRom(q.y - base.y);
  let wx12 = wx.y + wx.z;
  let wy12 = wy.y + wy.z;
  let tx = wx.z / max(wx12, 1e-6);
  let ty = wy.z / max(wy12, 1e-6);
  let u0 = (base.x - 0.5) * inv.x;
  let u1 = (base.x + tx + 0.5) * inv.x;
  let u2 = (base.x + 2.5) * inv.x;
  let v0 = (base.y - 0.5) * inv.y;
  let v1 = (base.y + ty + 0.5) * inv.y;
  let v2 = (base.y + 2.5) * inv.y;

  let s00 = textureSampleLevel(picture, linSampler, vec2<f32>(u0, v0), 0.0);
  let s10 = textureSampleLevel(picture, linSampler, vec2<f32>(u1, v0), 0.0);
  let s20 = textureSampleLevel(picture, linSampler, vec2<f32>(u2, v0), 0.0);
  let s01 = textureSampleLevel(picture, linSampler, vec2<f32>(u0, v1), 0.0);
  let s11 = textureSampleLevel(picture, linSampler, vec2<f32>(u1, v1), 0.0);
  let s21 = textureSampleLevel(picture, linSampler, vec2<f32>(u2, v1), 0.0);
  let s02 = textureSampleLevel(picture, linSampler, vec2<f32>(u0, v2), 0.0);
  let s12 = textureSampleLevel(picture, linSampler, vec2<f32>(u1, v2), 0.0);
  let s22 = textureSampleLevel(picture, linSampler, vec2<f32>(u2, v2), 0.0);

  let r0 = wx.x * s00 + wx12 * s10 + wx.w * s20;
  let r1 = wx.x * s01 + wx12 * s11 + wx.w * s21;
  let r2 = wx.x * s02 + wx12 * s12 + wx.w * s22;
  let sum = wy.x * r0 + wy12 * r1 + wy.w * r2;

  let lo = min(min(min(s11, s10), min(s12, s01)), s21);
  let hi = max(max(max(s11, s10), max(s12, s01)), s21);
  return clamp(sum, lo, hi);
}

fn round_half(value: vec4f) -> vec4f {
  let a = abs(value);
  let step = exp2(floor(log2(max(a, vec4f(6.1035156e-5)))) - 10.0);
  return sign(value) * round(a / step) * step;
}

// 1 where the picture has the point, 0 outside it, with a short ramp so the hand-over leaves no line.
fn inside(p: vec2<f32>) -> f32 {
  let d = min(min(p.x, f32(u.W - 1u) - p.x), min(p.y, f32(u.H - 1u) - p.y));
  return clamp((d + 1.0) / 8.0, 0.0, 1.0);
}

@fragment
fn fragmentMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let x = floor(position.xy);
  let t = u.t;
  let f = fieldAt(2u, x);
  let y0 = x - t * f;
  let y1 = x + (1.0 - t) * f;
  let e0 = length(fieldAt(0u, y0) - f);
  let e1 = length(fieldAt(1u, y1) + f);
  let sig = max(u.sig * max(u.rx, u.ry) * 0.5, 0.08 * length(f) + 1.5);
  let s2 = sig * sig;
  let c0_ok = exp(-e0 * e0 / s2);
  let c1_ok = exp(-e1 * e1 / s2);
  // How much of each picture to take, 1 in all. Where neither has the point, their nearest edges stand in for it.
  var take = vec2<f32>((1.0 - t) * inside(y0), t * inside(y1));
  take = select(vec2<f32>(1.0 - t, t), take / max(take.x + take.y, 1e-6), take.x + take.y > 1e-6);
  let w0 = take.x * c0_ok;
  let w1 = take.y * c1_ok;
  let ws = w0 + w1;
  let a = colAt(c0, y0);
  let b = colAt(c1, y1);
  let warped = (w0 * a + w1 * b) / max(ws, 1e-6);
  var moved = take.x * a + take.y * b;
  if (u.edges == 1u) { moved = select(b, a, select(take.x >= take.y, w0 > w1, w0 != w1)); }
  let k = smoothstep(0.02, 0.15, ws);
  return round_half(mix(moved, warped, k)); // float32: return mix(moved, warped, k);
}
