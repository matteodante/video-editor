struct U { w: u32, h: u32, R: i32, maxStep: f32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> gr: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> It: array<f32>;
@group(0) @binding(3) var<storage, read> fin: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> fout: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read> refLuma: array<f32>;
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
// A moving edge also changes the local mean. Check whether nearby windows
// agree on the sign of the shift before compensating it. Cap each vote at
// four luma codes and taper large outliers (typically disoccluded pixels).
fn exposureSupport(p: vec2<i32>, size: vec2<i32>) -> f32 {
  var votes = 0.0; var count = 0.0;
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let q = p + 6 * u.R * vec2<i32>(i, j);
      if (any(q < vec2<i32>(0)) || any(q >= size)) { continue; }
      let t = It[q.y * size.x + q.x];
      if (t > 1e8) { continue; }
      votes += clamp(t * 0.25, -1.0, 1.0) * (1.0 - smoothstep(48.0, 80.0, abs(t)));
      count += 1.0;
    }
  }
  // With less than two thirds of the stencil visible, trust the local fit
  // alone. Repeating clamped border pixels would bias the vote.
  return select(1.0, smoothstep(0.15, 0.35, abs(votes) / count), count >= 6.0);
}
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= u.w || g.y >= u.h) { return; }
  let idx = g.y * u.w + g.x;
  if (It[idx] > 1e8) { fout[idx] = continued(vec2<i32>(g.xy), fin[idx]); return; }
  var sxx = 0.0; var sxy = 0.0; var syy = 0.0; var bx = 0.0; var by = 0.0;
  var sum = vec3<f32>(0.0); var n = 0.0;
  var refSum = vec4<f32>(0.0); var energy = 0.0; var temporal = 0.0;
  let centre = refLuma[idx];
  let W = i32(u.w); let H = i32(u.h);
  for (var j = -u.R; j <= u.R; j++) {
    let y = clamp(i32(g.y) + j, 0, H - 1);
    for (var i = -u.R; i <= u.R; i++) {
      let x = clamp(i32(g.x) + i, 0, W - 1);
      let k = y * W + x;
      let t = It[k];
      if (t > 1e8) { continue; }
      let d = gr[k];
      sum += vec3<f32>(d, t); n += 1.0;
      // Offset first to avoid subtracting two large moments on flat, bright patches.
      let luma = refLuma[k] - centre;
      refSum += vec4<f32>(d, 1.0, t) * luma;
      energy += luma * luma; temporal += t * t;
      sxx += d.x * d.x; sxy += d.x * d.y; syy += d.y * d.y;
      bx += d.x * t; by += d.y * t;
    }
  }
  // It = warped B - A. Centering It subtracts the two patch means in one pass.
  // Center its Jacobian too, using only samples visible in both pictures.
  let mean = sum / n; // The centre is valid after the early return above.
  // In textured patches, fade in centering over the first four luma codes.
  // At noise level (sigma below 2..5 codes) or a strong edge (40..60),
  // require a coherent offset so motion at an occlusion is not subtracted.
  let coherence = mean.z * sum.z / max(temporal, n);
  let variance = max(energy - refSum.z * refSum.z / n, 0.0);
  let texture = smoothstep(4.0, 25.0, variance / n)
              * (1.0 - smoothstep(40.0 * 40.0, 60.0 * 60.0, variance / n));
  let support = exposureSupport(vec2<i32>(g.xy), vec2<i32>(W, H));
  let weight = support * max(texture * smoothstep(0.0, 4.0, abs(mean.z)), smoothstep(0.5, 0.9, coherence));
  bx -= weight * sum.x * mean.z; by -= weight * sum.y * mean.z;
  sxx = max(sxx - weight * sum.x * mean.x, 0.0);
  syy = max(syy - weight * sum.y * mean.y, 0.0);
  sxy -= weight * sum.x * mean.y;
  // Without spatial detail the inherited estimate is the only evidence.
  if (sxx + syy < 1e-6 * n) { fout[idx] = fin[idx]; return; }
  // Limit contrast compensation to changes consistent with the mean shift.
  let limit = clamp(mean.z / max(centre + refSum.z / n, 16.0), -0.5, 0.5);
  let gain = clamp((refSum.w - refSum.z * mean.z) / (variance + n), min(limit, 0.0), max(limit, 0.0));
  let correction = (refSum.xy - mean.xy * refSum.z) * gain * weight;
  bx -= correction.x; by -= correction.y;
  let reg = mix(8.0, 2.0, texture * support) * n;
  let a = sxx + reg; let d = syy + reg;
  let det = a * d - sxy * sxy;
  var step = select(vec2<f32>(0.0), vec2<f32>(-(d * bx - sxy * by) / det, -(-sxy * bx + a * by) / det), det > 1e-6);
  let len = length(step);
  if (len > u.maxStep) { step = step * (u.maxStep / len); }
  fout[idx] = fin[idx] + step;
}
