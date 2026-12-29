struct ColorOp {
  header: vec4u,
  values0: vec4f,
  values1: vec4f,
};
struct ColorBatchParams {
  header: vec4u,
  ops: array<ColorOp, 12>,
};
@group(0) @binding(0) var colorBatchSampler: sampler;
@group(0) @binding(1) var colorBatchInput: texture_2d<f32>;
@group(0) @binding(2) var<uniform> colorBatch: ColorBatchParams;

@fragment
fn colorBatchFragment(input: VertexOutput) -> @location(0) vec4f {
  let sampled = textureSample(colorBatchInput, colorBatchSampler, input.uv);
  var color = sampled.rgb;
  for (var index = 0u; index < 12u; index += 1u) {
    if (index < colorBatch.header.x) {
      let op = colorBatch.ops[index];
      if (op.header.x == 1u) {
        color = color + vec3f(op.values0.x);
      } else if (op.header.x == 2u) {
        color = (color - vec3f(0.5)) * op.values0.x + vec3f(0.5);
      } else if (op.header.x == 3u) {
        let safeGamma = max(op.values0.z, 0.05);
        color = color * pow(2.0, op.values0.x) + vec3f(op.values0.y);
        color = pow(max(color, vec3f(0.0)), vec3f(1.0 / safeGamma));
      } else if (op.header.x == 4u) {
        var hsv = rgb2hsv(max(color, vec3f(0.0)));
        hsv.x = fract(op.values0.x + op.values0.z * op.values0.w + hsv.x * op.values0.y);
        color = hsv2rgb(hsv);
      } else if (op.header.x == 5u) {
        color = vec3f(1.0) - color;
      } else if (op.header.x == 6u) {
        let safeRange = max(op.values0.y - op.values0.x, 1.0e-5);
        let safeGamma = max(op.values0.z, 0.05);
        color = (color - vec3f(op.values0.x)) / safeRange;
        color = clamp(color, vec3f(0.0), vec3f(1.0)); // float32: color = max(color, vec3f(0.0));
        color = pow(color, vec3f(1.0 / safeGamma));
        color = mix(vec3f(op.values0.w), vec3f(op.values1.x), color);
      } else if (op.header.x == 7u) {
        let gray = luminance601(color);
        color = mix(vec3f(gray), color, op.values0.x);
      } else if (op.header.x == 8u) {
        color.r += op.values0.x * 0.1;
        color.b -= op.values0.x * 0.1;
        color.g -= op.values0.y * 0.1;
        color.r += op.values0.y * 0.05;
        color.b += op.values0.y * 0.05;
      } else if (op.header.x == 9u) {
        color = mix(color, vec3f(luminance601(color)), op.values0.x);
      } else if (op.header.x == 10u) {
        let sepia = vec3f(
          dot(color, vec3f(0.393, 0.769, 0.189)),
          dot(color, vec3f(0.349, 0.686, 0.168)),
          dot(color, vec3f(0.272, 0.534, 0.131))
        );
        color = mix(color, sepia, op.values0.x);
      } else if (op.header.x == 11u) {
        let maxChannel = max(max(color.r, color.g), color.b);
        let minChannel = min(min(color.r, color.g), color.b);
        let saturation = (maxChannel - minChannel) / (max(maxChannel, 0.0) + 0.001);
        let amount = op.values0.x * (1.0 - saturation);
        color = mix(vec3f(luminance601(color)), color, 1.0 + amount);
      } else if (op.header.x == 12u) {
        let levels = max(op.values0.x, 2.0);
        color = floor(color * levels) / (levels - 1.0);
      } else if (op.header.x == 13u) {
        let value = select(0.0, 1.0, luminance(color) > op.values0.x);
        color = vec3f(value);
      }
      color = max(color, vec3f(0.0));
    }
  }
  return vec4f(color, sampled.a);
}