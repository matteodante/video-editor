@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}


fn to_linear(code: vec3f) -> vec3f {
  let a = abs(code);
  let low = a / 12.92;
  let high = pow((a + vec3f(0.055)) / 1.055, vec3f(2.4));
  return sign(code) * select(high, low, a <= vec3f(0.04045));
}

fn from_linear(linear: vec3f) -> vec3f {
  let a = abs(linear);
  let low = a * 12.92;
  let high = 1.055 * pow(a, vec3f(1.0 / 2.4)) - vec3f(0.055);
  return sign(linear) * select(high, low, a <= vec3f(0.0031308));
}

fn round_half(value: vec3f) -> vec3f {
  let a = abs(value);
  let step = exp2(floor(log2(max(a, vec3f(6.1035156e-5)))) - 10.0);
  return sign(value) * round(a / step) * step;
}

struct U {
  W: u32, H: u32, fw: u32, fh: u32,
  tw: u32, th: u32, T: u32, pad: u32,
  rx: f32, ry: f32, half: f32, maxR: f32,
  step: f32, maxTaps: f32, weight: f32, pad2: f32,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var light: texture_2d<f32>;
@group(0) @binding(3) var velocity: texture_2d<f32>;
@group(0) @binding(4) var neighbors: texture_2d<f32>;
@group(0) @binding(5) var linearSampler: sampler;
@group(0) @binding(6) var sum: texture_2d<f32>;

fn uv(p: vec2f) -> vec2f { return p / vec2f(f32(u.W), f32(u.H)); }
fn motionNearest(p: vec2f) -> vec4f {
  let fc = clamp(vec2i(floor(p / vec2f(u.rx, u.ry))), vec2i(0), vec2i(i32(u.fw) - 1, i32(u.fh) - 1));
  return textureLoad(velocity, fc, 0);
}
// Gate bilinear velocity lookup by the pixel's own flow texel so low-res bilinear filtering
// never bleeds velocity from a moving object across a sharp edge onto an adjacent static pixel.
fn motion(p: vec2f) -> vec4f {
  let mNear = motionNearest(p);
  let nearMag = max(length(mNear.xy), length(mNear.zw));
  let gate = smoothstep(0.35, 0.9, nearMag);
  if (gate <= 0.0) { return vec4f(0.0); }
  return textureSampleLevel(velocity, linearSampler, uv(p), 0.0) * gate;
}
fn lightAt(p: vec2f) -> vec3f { return textureSampleLevel(light, linearSampler, uv(p), 0.0).rgb; }
fn limited(h: vec2f) -> vec2f {
  let l = length(h);
  if (l > u.maxR) { return h * (u.maxR / l); }
  return h;
}
fn ign(p: vec2f) -> f32 { return fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715)))); }

struct Blurred { light: vec3f, still: bool }

fn blurred(position: vec4f) -> Blurred {
  if (u.half <= 0.0) {
    let px = textureLoad(picture, vec2i(position.xy), 0);
    return Blurred(to_linear(px.rgb), true);
  }
  let X = floor(position.xy) + 0.5;
  let m = motion(X);
  let hF = limited(m.xy * u.half);
  let hB = limited(m.zw * u.half);
  let hX = limited(0.5 * (m.xy - m.zw) * u.half);
  let lenX = length(hX);
  let reachX = max(length(hF), length(hB));
  let j = ign(floor(position.xy)) - 0.5;
  var own: vec3f;
  var still = reachX < 0.5;
  if (still) {
    own = lightAt(X);
  } else {
    let n1 = clamp(ceil(2.0 * reachX / u.step), 2.0, u.maxTaps);
    let jitter = 0.35 * j * clamp(2.0 * reachX / n1 - 1.25, 0.0, 1.0);
    let dirX = hX / max(lenX, 1e-3);
    var total = lightAt(X);
    var wSum = 1.0;
    for (var k = 0.0; k < n1; k += 1.0) {
      let s = ((k + 0.5 + jitter) / n1) * 2.0 - 1.0;
      let Y = select(X + s * hB, X - s * hF, s >= 0.0);
      let mY = motion(Y);
      let hY = limited(0.5 * (mY.xy - mY.zw) * u.half);
      let lenY = length(hY);
      // Weight taps by compatible motion so a moving edge does not pull sharp static UI pixels
      // into its own blur streak while preserving smooth background blending when Y is behind.
      let align = smoothstep(0.2, 0.65, abs(dot(dirX, hY / max(lenY, 1e-3))));
      let movingY = smoothstep(0.35, 1.0, lenY) * align;
      let w = mix(0.25, 1.0, movingY);
      total += lightAt(Y) * w;
      wSum += w;
    }
    own = total / max(wSum, 1e-5);
  }
  var result = own;
  let tileSide = vec2f(u.rx, u.ry) * f32(u.T);
  let tile = min(vec2u(floor(X / tileSide)), vec2u(u.tw - 1u, u.th - 1u));
  let hN = limited(textureLoad(neighbors, tile, 0).xy * u.half);
  let lenN = length(hN);
  if (lenN > lenX * 1.15 + 1.0) {
    let n2Max = max(16.0, u.maxTaps * 0.5);
    let n2 = clamp(ceil(lenN / u.step), 2.0, n2Max);
    let dir = hN / lenN;
    let delta = lenN / n2;
    let jitterN = 0.35 * j * clamp(delta - 1.25, 0.0, 1.0);
    var cover = 0.0;
    var front = vec3f(0.0);
    for (var k = 0.0; k < n2; k += 1.0) {
      let r = (k + 0.5 + jitterN) * delta;
      for (var side = -1.0; side <= 1.0; side += 2.0) {
        let Y = X + dir * (r * side);
        let mY = motion(Y);
        let fY = length(mY.xy);
        let bY = length(mY.zw);
        let symY = smoothstep(0.35, 0.75, min(fY, bY) / max(max(fY, bY), 1e-4));
        let hY = limited(0.5 * (mY.xy - mY.zw) * u.half);
        let lenY = length(hY);
        let dv = lenY - lenX;
        let ahead = smoothstep(0.25, 0.5, dv / max(lenY, 1.0)) * smoothstep(1.0, 3.0, dv);
        let reach = 1.0 - smoothstep(lenY - 0.5, lenY + 0.5, r);
        let along = smoothstep(0.3, 0.7, abs(dot(dir, hY / max(lenY, 1e-3))));
        let w = ahead * reach * along * symY * delta / (2.0 * max(lenY, 0.5));
        cover += w;
        front += w * lightAt(Y);
      }
    }
    let effCover = min(cover, 1.0) * smoothstep(0.03, 0.10, cover);
    if (effCover > 1e-5) {
      result = mix(own, front / cover, effCover);
      still = false;
    }
  }
  return Blurred(result, still);
}

@fragment
fn onlyMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let texel = textureLoad(picture, vec2i(position.xy), 0);
  if (u.half <= 0.0) { return texel; }
  let b = blurred(position);
  if (b.still) { return texel; }
  return vec4f(round_half(from_linear(b.light)), texel.a); // float32: return vec4f(from_linear(b.light), texel.a);
}

@fragment
fn sumMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let b = blurred(position);
  let alpha = textureLoad(picture, vec2i(position.xy), 0).a;
  return vec4f(b.light, alpha) * u.weight;
}

@fragment
fn lastMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let b = blurred(position);
  let alpha = textureLoad(picture, vec2i(position.xy), 0).a;
  let total = vec4f(b.light, alpha) * u.weight + textureLoad(sum, vec2i(position.xy), 0);
  return vec4f(round_half(from_linear(total.rgb)), total.a); // float32: return vec4f(from_linear(total.rgb), total.a);
}

// A middle pass on a device that does not blend the accumulator: adds this sample to the sum read from `sum`.
@fragment
fn addMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let b = blurred(position);
  let alpha = textureLoad(picture, vec2i(position.xy), 0).a;
  return vec4f(b.light, alpha) * u.weight + textureLoad(sum, vec2i(position.xy), 0);
}
