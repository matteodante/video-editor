struct BulgeParams { amount: f32, radius: f32, centerX: f32, centerY: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: BulgeParams;
@fragment
fn bulgeFragment(input: VertexOutput) -> @location(0) vec4f {
  let center = vec2f(params.centerX, params.centerY);
  let delta = input.uv - center;
  let dist = length(delta);
  let safeRadius = max(params.radius, 1.0e-4);
  let safeDist = max(dist, 0.0001);
  let normalizedDist = safeDist / safeRadius;
  let factor = pow(normalizedDist, params.amount);
  let newDist = factor * safeRadius;
  let direction = delta / safeDist;
  let bulgedUV = center + direction * newDist;
  let inRadius = params.radius > 1.0e-4 && dist < safeRadius && dist > 0.0;
  let finalUV = select(input.uv, bulgedUV, inRadius);
  return textureSample(inputTex, texSampler, finalUV);
}