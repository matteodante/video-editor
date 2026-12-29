struct SkyParams {
  skyR: f32, skyG: f32, skyB: f32, horizon: f32,
  horR: f32, horG: f32, horB: f32, angle: f32,
  softness: f32, strength: f32, density: f32, lumaThreshold: f32,
  satLimit: f32, protection: f32, showMask: f32, aspect: f32,
};
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: SkyParams;

fn heightAboveHorizon(uv: vec2f) -> f32 {
  let a = params.angle * PI / 180.0;
  let dx = (uv.x - 0.5) * params.aspect;
  let dy = uv.y - params.horizon;
  return dx * sin(a) - dy * cos(a);
}

@fragment
fn skyFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let height = heightAboveHorizon(input.uv);

  let edge = max(params.softness, 0.001) * 0.5;
  let region = smoothstep(-edge, edge, height);

  let maxC = max(max(color.r, color.g), color.b);
  let minC = min(min(color.r, color.g), color.b);
  let sat = (maxC - minC) / (maxC + 0.001);
  let bright = smoothstep(params.lumaThreshold - 0.15, params.lumaThreshold + 0.15, luminance601(color.rgb));
  let plain = 1.0 - smoothstep(params.satLimit, params.satLimit + 0.15, sat);
  let select = 1.0 - params.protection + params.protection * bright * plain;
  let mask = clamp(region * params.strength * select, 0.0, 1.0);

  if (params.showMask > 0.5) {
    return vec4f(vec3f(mask), color.a);
  }

  let span = max(params.horizon, 0.05);
  let s = smoothstep(0.0, 1.0, clamp(height / span, 0.0, 1.0));
  let fill = mix(vec3f(params.horR, params.horG, params.horB), vec3f(params.skyR, params.skyG, params.skyB), s);
  let shift = (luminance601(color.rgb) - luminance601(fill)) * (1.0 - params.density);
  let filled = max(fill + vec3f(shift), vec3f(0.0));
  return vec4f(mix(color.rgb, filled, mask), color.a);
}
