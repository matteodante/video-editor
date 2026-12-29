@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(3) var curveLut: texture_2d<f32>;

fn sampleCurveLut(value: f32) -> vec3f {
  let lutWidth = 256.0;
  let u = (clamp(value, 0.0, 1.0) * (lutWidth - 1.0) + 0.5) / lutWidth;
  return textureSampleLevel(curveLut, texSampler, vec2f(u, 0.5), 0.0).rgb; // float32: return textureSampleLevel(curveLut, texSampler, vec2f(u, 0.5), 0.0).rgb + curveSlopeAtOne() * max(value - 1.0, 0.0);
}

// The slopes of the curves at 1.0 ride in the alpha of the LUT's last three texels (red, green, blue from the end).
// float32: fn curveSlopeAtOne() -> vec3f { return vec3f(textureLoad(curveLut, vec2i(255, 0), 0).a, textureLoad(curveLut, vec2i(254, 0), 0).a, textureLoad(curveLut, vec2i(253, 0), 0).a); }

@fragment
fn curvesFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let c = vec3f(
    sampleCurveLut(color.r).r,
    sampleCurveLut(color.g).g,
    sampleCurveLut(color.b).b,
  );
  return vec4f(c, color.a);
}
