struct U { fw: u32, fh: u32, mode: u32, pad: u32, rx: f32, ry: f32, sigma: f32, phase: f32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> beforeForward: array<vec2f>;
@group(0) @binding(2) var<storage, read> beforeBackward: array<vec2f>;
@group(0) @binding(3) var<storage, read> afterForward: array<vec2f>;
@group(0) @binding(4) var<storage, read> afterBackward: array<vec2f>;
@group(0) @binding(5) var velocity: texture_storage_2d<rgba16float, write>;

fn bilinear_before_forward(q: vec2f) -> vec2f {
  let p = clamp(q, vec2f(0.0), vec2f(f32(u.fw - 1u), f32(u.fh - 1u)));
  let x0 = u32(floor(p.x)); let y0 = u32(floor(p.y));
  let x1 = min(x0 + 1u, u.fw - 1u); let y1 = min(y0 + 1u, u.fh - 1u);
  let f = p - vec2f(f32(x0), f32(y0));
  let a = beforeForward[y0 * u.fw + x0]; let b = beforeForward[y0 * u.fw + x1];
  let c = beforeForward[y1 * u.fw + x0]; let d = beforeForward[y1 * u.fw + x1];
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn bilinear_after_backward(q: vec2f) -> vec2f {
  let p = clamp(q, vec2f(0.0), vec2f(f32(u.fw - 1u), f32(u.fh - 1u)));
  let x0 = u32(floor(p.x)); let y0 = u32(floor(p.y));
  let x1 = min(x0 + 1u, u.fw - 1u); let y1 = min(y0 + 1u, u.fh - 1u);
  let f = p - vec2f(f32(x0), f32(y0));
  let a = afterBackward[y0 * u.fw + x0]; let b = afterBackward[y0 * u.fw + x1];
  let c = afterBackward[y1 * u.fw + x0]; let d = afterBackward[y1 * u.fw + x1];
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn consistency_sig(v: vec2f) -> f32 {
  return max(u.sigma * max(u.rx, u.ry) * 0.5, 0.15 * length(v) + 2.0);
}

fn deadzone(v: vec2f) -> vec2f {
  let l = length(v);
  return v * smoothstep(0.45, 1.2, l);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3u) {
  if (g.x >= u.fw || g.y >= u.fh) { return; }
  let i = g.y * u.fw + g.x;
  let r = vec2f(u.rx, u.ry);
  let p = vec2f(g.xy);
  var out: vec4f;
  if (u.mode == 1u) {
    let F = afterForward[i] * r;
    let eF = length(F + bilinear_after_backward(p + afterForward[i]) * r);
    let sF = consistency_sig(F);
    let conf = smoothstep(0.05, 0.35, exp(-eF * eF / (sF * sF)));
    let Fc = deadzone(F * conf);
    out = vec4f(Fc, -Fc);
  } else if (u.mode == 2u) {
    let B = beforeBackward[i] * r;
    let eB = length(B + bilinear_before_forward(p + beforeBackward[i]) * r);
    let sB = consistency_sig(B);
    let conf = smoothstep(0.05, 0.35, exp(-eB * eB / (sB * sB)));
    let Bc = deadzone(B * conf);
    out = vec4f(-Bc, Bc);
  } else if (u.mode == 3u) {
    let t = clamp(u.phase, 0.0, 1.0);
    var v = mix(beforeForward[i], -afterBackward[i], t);
    var last_conf = 1.0;
    for (var iter = 0u; iter < 2u; iter++) {
      let q0 = p - t * v;
      let q1 = p + (1.0 - t) * v;
      let v0 = bilinear_before_forward(q0);
      let v1 = -bilinear_after_backward(q1);
      let e0 = length((v0 + bilinear_after_backward(q0 + v0)) * r);
      let e1 = length((-v1 + bilinear_before_forward(q1 - v1)) * r);
      let s0 = consistency_sig(v0 * r);
      let s1 = consistency_sig(v1 * r);
      let c0 = exp(-e0 * e0 / (s0 * s0));
      let c1 = exp(-e1 * e1 / (s1 * s1));
      let w0 = (1.0 - t) * c0;
      let w1 = t * c1;
      let ws = w0 + w1;
      if (ws > 1e-4) {
        v = (w0 * v0 + w1 * v1) / ws;
      } else {
        v = mix(v0, v1, t);
      }
      let diff_ok = dot(v0, v1) / max(length(v0) * length(v1), 1e-4);
      let dirAgree = smoothstep(-0.2, 0.5, diff_ok);
      last_conf = smoothstep(0.05, 0.35, max(max(c0, c1), dirAgree));
    }
    let V = deadzone(v * r * last_conf);
    out = vec4f(V, -V);
  } else {
    let F = afterForward[i] * r;
    let B = beforeBackward[i] * r;
    let eF = length(F + bilinear_after_backward(p + afterForward[i]) * r);
    let eB = length(B + bilinear_before_forward(p + beforeBackward[i]) * r);
    let sF = consistency_sig(F);
    let sB = consistency_sig(B);
    let wF = exp(-eF * eF / (sF * sF));
    let wB = exp(-eB * eB / (sB * sB));
    let mid = 0.5 * (F - B);
    let dirAgree = smoothstep(-0.2, 0.5, dot(F, -B) / max(length(F) * length(B), 1e-4));
    let conf = smoothstep(0.05, 0.35, max(max(wF, wB), dirAgree));
    let dF = wF + (1.0 - wF) * wB;
    let dB = wB + (1.0 - wB) * wF;
    var Fk = mid;
    var Bk = -mid;
    if (dF > 0.02) { Fk = (wF * F - (1.0 - wF) * wB * B) / dF; }
    if (dB > 0.02) { Bk = (wB * B - (1.0 - wB) * wF * F) / dB; }
    out = vec4f(deadzone(Fk * conf), deadzone(Bk * conf));
  }
  textureStore(velocity, vec2i(g.xy), out);
}
