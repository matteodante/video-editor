// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/motion-blur/vector-kernels.ts BLUR_WGSL. Edit there or re-run the tool.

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

// The GPU truncates the value it stores in a half float: the encoded picture is rounded to the nearest half first.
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
fn motion(p: vec2f) -> vec4f { return textureSampleLevel(velocity, linearSampler, uv(p), 0.0); }
fn lightAt(p: vec2f) -> vec3f { return textureSampleLevel(light, linearSampler, uv(p), 0.0).rgb; }
fn limited(h: vec2f) -> vec2f {
  let l = length(h);
  if (l > u.maxR) { return h * (u.maxR / l); }
  return h;
}
// interleaved gradient noise (Jimenez 2014): a fixed offset of each pixel's taps, so the steps between taps become
// fine grain; a function of the pixel alone, so a render is deterministic. Taps 1 px apart or closer show no steps, so
// the offset grows from nothing at 1 px to half the spacing at 2 px (only a blur longer than the taps can cover).
fn ign(p: vec2f) -> f32 { return fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715)))); }

struct Blurred { light: vec3f, still: bool }

fn blurred(position: vec4f) -> Blurred {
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
    let jitter = j * clamp(2.0 * reachX / n1 - 1.0, 0.0, 1.0);
    var total = vec3f(0.0);
    for (var k = 0.0; k < n1; k += 1.0) {
      let s = ((k + 0.5 + jitter) / n1) * 2.0 - 1.0;
      // the content at X a fraction s of the shutter after the frame came from X - s F; before it, from X - |s| B
      total += lightAt(select(X + s * hB, X - s * hF, s >= 0.0));
    }
    own = total / n1;
  }
  var result = own;
  let tileSide = vec2f(u.rx, u.ry) * f32(u.T);
  let tile = min(vec2u(floor(X / tileSide)), vec2u(u.tw - 1u, u.th - 1u));
  let hN = limited(textureLoad(neighbors, tile, 0).xy * u.half);
  let lenN = length(hN);
  if (lenN > lenX * 1.15 + 1.0) {
    let n2 = clamp(ceil(lenN / u.step), 2.0, u.maxTaps);
    let dir = hN / lenN;
    let delta = lenN / n2;
    let jitterN = j * clamp(delta - 1.0, 0.0, 1.0);
    var cover = 0.0;
    var front = vec3f(0.0);
    for (var k = 0.0; k < n2; k += 1.0) {
      let r = (k + 0.5 + jitterN) * delta;
      for (var side = -1.0; side <= 1.0; side += 2.0) {
        let Y = X + dir * (r * side);
        let mY = motion(Y);
        let hY = limited(0.5 * (mY.xy - mY.zw) * u.half);
        let lenY = length(hY);
        // in front only across a jump in speed (a nearer object), not along a smooth change (receding ground)
        let dv = lenY - lenX;
        let ahead = smoothstep(0.25, 0.5, dv / max(lenY, 1.0)) * smoothstep(1.0, 3.0, dv);
        let reach = 1.0 - smoothstep(lenY - 0.5, lenY + 0.5, r);
        let along = smoothstep(0.3, 0.7, abs(dot(dir, hY / max(lenY, 1e-3))));
        let w = ahead * reach * along * delta / (2.0 * max(lenY, 0.5));
        cover += w;
        front += w * lightAt(Y);
      }
    }
    if (cover > 1e-5) {
      result = mix(own, front / cover, min(cover, 1.0));
      still = false;
    }
  }
  return Blurred(result, still);
}

@fragment
fn onlyMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let b = blurred(position);
  let texel = textureLoad(picture, vec2i(position.xy), 0);
  if (b.still) { return texel; }
  return vec4f(round_half(from_linear(b.light)), texel.a);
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
  return vec4f(round_half(from_linear(total.rgb)), total.a);
}
