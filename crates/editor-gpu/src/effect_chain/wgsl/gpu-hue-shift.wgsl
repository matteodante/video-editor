struct HueShiftParams { shift: f32, span: f32, flow: f32, time: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: HueShiftParams;
@fragment
fn hueShiftFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  var hsv = rgb2hsv(max(color.rgb, vec3f(0.0)));
  hsv.x = fract(params.shift + params.flow * params.time + hsv.x * params.span);
  return vec4f(max(hsv2rgb(hsv), vec3f(0.0)), color.a);
}