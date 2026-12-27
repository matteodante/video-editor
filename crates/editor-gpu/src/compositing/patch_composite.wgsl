struct Geometry {
    origin: vec2f,
    size: vec2f,
    source_size: vec2f,
}
@group(0) @binding(0) var original_tex: texture_2d<f32>;
@group(0) @binding(1) var patch_tex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> geometry: Geometry;

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let original = textureLoad(original_tex, vec2i(position.xy), 0);
    // Map reduced preview texels back to native pixel centres before locating the geometry.
    let scale = geometry.source_size / vec2f(textureDimensions(original_tex));
    let local = floor(position.xy * scale) - geometry.origin;
    if any(local < vec2f(0)) || any(local >= geometry.size) {
        return original;
    }
    let alpha = textureLoad(patch_tex, vec2i(local + vec2f(0, geometry.size.y)), 0).r;
    if alpha <= 0.008 {
        return original;
    }
    let a = clamp((alpha - 0.008) / (0.992 - 0.008), 0.0, 1.0);
    let rgb = textureLoad(patch_tex, vec2i(local), 0).rgb;
    return vec4f(mix(original.rgb, rgb, a), original.a);
}
