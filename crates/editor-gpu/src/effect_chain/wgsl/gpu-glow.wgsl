struct VertexOutput {
  @builtin(position) position: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn vertexMain(@builtin(vertex_index) vertexIndex: u32) -> VertexOutput {
  var positions = array<vec2f, 6>(
    vec2f(-1.0, -1.0),
    vec2f(1.0, -1.0),
    vec2f(-1.0, 1.0),
    vec2f(-1.0, 1.0),
    vec2f(1.0, -1.0),
    vec2f(1.0, 1.0)
  );
  var uvs = array<vec2f, 6>(
    vec2f(0.0, 1.0),
    vec2f(1.0, 1.0),
    vec2f(0.0, 0.0),
    vec2f(0.0, 0.0),
    vec2f(1.0, 1.0),
    vec2f(1.0, 0.0)
  );
  var output: VertexOutput;
  output.position = vec4f(positions[vertexIndex], 0.0, 1.0);
  output.uv = uvs[vertexIndex];
  return output;
}

fn luminance(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn gaussian(x: f32, sigma: f32) -> f32 {
  return exp(-(x * x) / (2.0 * sigma * sigma));
}

struct GlowParams {
  amount: f32, threshold: f32, radius: f32, softness: f32,
  width: f32, height: f32, rings: f32, samplesPerRing: f32,
};
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: GlowParams;
@group(0) @binding(3) var origTex: texture_2d<f32>;

const MAX_PAIRED_RADIUS: f32 = 96.0;

fn glowBlur1D(uv: vec2f, axis: vec2f) -> vec3f {
  let dims = vec2f(textureDimensions(inputTex, 0));
  let rings = clamp(params.rings, 1.0, 32.0);
  let fullR = rings * max(params.radius, 0.0) * 10.0;
  let scaledR = select(
    fullR * (dims.y / max(params.width, 1.0)),
    fullR * (dims.x / max(params.width, 1.0)),
    axis.x > 0.5
  );
  if (scaledR < 0.5) {
    return textureSampleLevel(inputTex, texSampler, uv, 0.0).rgb;
  }
  let texel = axis / max(dims, vec2f(1.0));
  let sigma = max(scaledR * (max(params.softness, 0.0) + 0.3), 1.0e-4);
  let twoSigmaSq = 2.0 * sigma * sigma;
  var accum = textureSampleLevel(inputTex, texSampler, uv, 0.0).rgb;
  var totalWeight = 1.0;

  if (scaledR <= MAX_PAIRED_RADIUS) {
    let maxTap = i32(ceil(scaledR));
    var k = 1;
    loop {
      if (k > maxTap) { break; }
      if (k + 1 <= maxTap) {
        let d0 = f32(k);
        let d1 = f32(k + 1);
        let w0 = exp(-(d0 * d0) / twoSigmaSq);
        let w1 = exp(-(d1 * d1) / twoSigmaSq);
        let w = w0 + w1;
        let off = (d0 + w1 / max(w, 1.0e-20)) * texel;
        accum += (textureSampleLevel(inputTex, texSampler, uv + off, 0.0).rgb
                + textureSampleLevel(inputTex, texSampler, uv - off, 0.0).rgb) * w;
        totalWeight += 2.0 * w;
        k += 2;
      } else {
        let d0 = f32(k);
        let w0 = exp(-(d0 * d0) / twoSigmaSq);
        let off = d0 * texel;
        accum += (textureSampleLevel(inputTex, texSampler, uv + off, 0.0).rgb
                + textureSampleLevel(inputTex, texSampler, uv - off, 0.0).rgb) * w0;
        totalWeight += 2.0 * w0;
        k += 1;
      }
    }
  } else {
    let stepPx = scaledR / 48.0;
    for (var k = 1; k <= 48; k = k + 1) {
      let d = f32(k) * stepPx;
      let w = exp(-(d * d) / twoSigmaSq);
      let off = d * texel;
      accum += (textureSampleLevel(inputTex, texSampler, uv + off, 0.0).rgb
              + textureSampleLevel(inputTex, texSampler, uv - off, 0.0).rgb) * w;
      totalWeight += 2.0 * w;
    }
  }
  return accum / totalWeight;
}

fn glowCombine(pos: vec2i, blurredBright: vec3f) -> vec4f {
  let color = textureLoad(origTex, pos, 0);
  let centerPremul = color.rgb * color.a;
  let centerLuma = luminance(centerPremul);
  let centerBright = smoothstep(params.threshold - 0.1, params.threshold + 0.1, centerLuma);
  let centerVal = centerPremul * centerBright;

  let rings = i32(clamp(params.rings, 1.0, 32.0));
  let spr = clamp(params.samplesPerRing, 4.0, 64.0);
  var ringW = 0.0;
  for (var r = 1; r <= rings; r = r + 1) {
    ringW += gaussian(f32(r) / f32(rings), max(params.softness, 0.0) + 0.3);
  }
  let centerFrac = 2.0 / (2.0 + ringW * spr);
  let glowVal = mix(blurredBright, centerVal, centerFrac);

  let glow = max(glowVal * params.amount * 2.0, vec3f(0.0));
  let outPremul = max(centerPremul + glow, vec3f(0.0));
  let outAlpha = max(color.a, clamp(max(glow.r, max(glow.g, glow.b)), 0.0, 1.0));
  if (outAlpha <= 1.0e-6) {
    return vec4f(0.0);
  }
  return vec4f(outPremul / outAlpha, clamp(outAlpha, 0.0, 1.0));
}

@fragment
fn glowExtract(input: VertexOutput) -> @location(0) vec4f {
  let c = textureLoad(inputTex, vec2i(input.position.xy), 0);
  let premul = c.rgb * c.a;
  let luma = luminance(premul);
  let bright = smoothstep(params.threshold - 0.1, params.threshold + 0.1, luma);
  return vec4f(premul * bright, 1.0);
}

@fragment
fn glowDownsample(input: VertexOutput) -> @location(0) vec4f {
  let dims = vec2f(textureDimensions(inputTex, 0));
  let halfTexel = 0.5 / max(dims, vec2f(1.0));
  let s0 = textureSampleLevel(inputTex, texSampler, input.uv + vec2f(-halfTexel.x, -halfTexel.y), 0.0);
  let s1 = textureSampleLevel(inputTex, texSampler, input.uv + vec2f( halfTexel.x, -halfTexel.y), 0.0);
  let s2 = textureSampleLevel(inputTex, texSampler, input.uv + vec2f(-halfTexel.x,  halfTexel.y), 0.0);
  let s3 = textureSampleLevel(inputTex, texSampler, input.uv + vec2f( halfTexel.x,  halfTexel.y), 0.0);
  return (s0 + s1 + s2 + s3) * 0.25;
}

@fragment
fn glowBlurH(input: VertexOutput) -> @location(0) vec4f {
  return vec4f(glowBlur1D(input.uv, vec2f(1.0, 0.0)), 1.0);
}

@fragment
fn glowBlurV(input: VertexOutput) -> @location(0) vec4f {
  return vec4f(glowBlur1D(input.uv, vec2f(0.0, 1.0)), 1.0);
}

@fragment
fn glowBlurVComposite(input: VertexOutput) -> @location(0) vec4f {
  let blurred = glowBlur1D(input.uv, vec2f(0.0, 1.0));
  return glowCombine(vec2i(input.position.xy), blurred);
}

@fragment
fn glowComposite(input: VertexOutput) -> @location(0) vec4f {
  let blurred = textureSampleLevel(inputTex, texSampler, input.uv, 0.0).rgb;
  return glowCombine(vec2i(input.position.xy), blurred);
}
