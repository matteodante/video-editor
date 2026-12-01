// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/optical-flow/kernels.ts INTERPOLATE_WGSL. Edit there or re-run the tool.
struct U { W: u32, H: u32, fw: u32, fh: u32, t: f32, sig: f32, rx: f32, ry: f32, edges: u32, a: u32, b: u32, c: u32 }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var c0: texture_2d<f32>;
@group(0) @binding(2) var c1: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> f01: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read> f10: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read> ft: array<vec4<f32>>;

@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}

// A field of the flow's size at a frame position p, bilinearly, in frame pixels: 0 = f01, 1 = f10, 2 = the motion at t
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

// The Catmull-Rom weights of the four pixels around a fractional position f (they sum to 1; at f = 0 they pick one pixel)
fn catmullRom(f: f32) -> vec4<f32> {
  let f2 = f * f;
  let f3 = f2 * f;
  return vec4<f32>(-0.5 * f3 + f2 - 0.5 * f, 1.5 * f3 - 2.5 * f2 + 1.0, -1.5 * f3 + 2.0 * f2 + 0.5 * f, 0.5 * f3 - 0.5 * f2);
}

fn texel(picture: texture_2d<f32>, x: i32, y: i32) -> vec4<f32> {
  return textureLoad(picture, vec2<i32>(clamp(x, 0, i32(u.W) - 1), clamp(y, 0, i32(u.H) - 1)), 0);
}

// The picture at p, bicubic over the 4 x 4 pixels around it (positions outside the frame read its edge), clamped to the
// range of the 2 x 2 nearest pixels: as sharp as the real frames, and no ringing beside an edge
fn colAt(picture: texture_2d<f32>, p: vec2<f32>) -> vec4<f32> {
  let q = vec2<f32>(clamp(p.x, 0.0, f32(u.W - 1u)), clamp(p.y, 0.0, f32(u.H - 1u)));
  let base = floor(q);
  let wx = catmullRom(q.x - base.x);
  let wy = catmullRom(q.y - base.y);
  let x = i32(base.x) - 1;
  let y = i32(base.y) - 1;
  var sum = vec4<f32>(0.0);
  for (var j = 0; j < 4; j++) {
    var row = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) { row += wx[i] * texel(picture, x + i, y + j); }
    sum += wy[j] * row;
  }
  let a = texel(picture, x + 1, y + 1);
  let b = texel(picture, x + 2, y + 1);
  let c = texel(picture, x + 1, y + 2);
  let d = texel(picture, x + 2, y + 2);
  return clamp(sum, min(min(a, b), min(c, d)), max(max(a, b), max(c, d)));
}

// The GPU truncates the value it stores in a half float: the picture is rounded to the nearest half before it is
// written (as the motion-blur gather does).
fn round_half(value: vec4f) -> vec4f {
  let a = abs(value);
  let step = exp2(floor(log2(max(a, vec4f(6.1035156e-5)))) - 10.0);
  return sign(value) * round(a / step) * step;
}

@fragment
fn fragmentMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  // The fragment's position is the pixel's centre; the kernel works on the pixel's integer coordinates.
  let x = floor(position.xy);
  let t = u.t;
  let f = fieldAt(2u, x);
  let y0 = x - t * f;
  let y1 = x + (1.0 - t) * f;
  // a frame sees this content where its own flow there moves with it
  let e0 = length(fieldAt(0u, y0) - f);
  let e1 = length(fieldAt(1u, y1) + f);
  let s2 = u.sig * u.sig;
  let w0 = (1.0 - t) * exp(-e0 * e0 / s2);
  let w1 = t * exp(-e1 * e1 / s2);
  let ws = w0 + w1;
  let a = colAt(c0, y0);
  let b = colAt(c1, y1);
  let warped = (w0 * a + w1 * b) / max(ws, 1e-6);
  // Where neither frame is trusted, the two moved samples mixed by the phase (the unmoved frames would be a double image
  // of every moving edge), or with "hard edges: nearest frame" (edges = 1) the one of the frame more likely to see it
  var moved = (1.0 - t) * a + t * b;
  if (u.edges == 1u) { moved = select(b, a, w0 >= w1); }
  let k = smoothstep(0.02, 0.15, ws);
  return round_half(mix(moved, warped, k));
}
