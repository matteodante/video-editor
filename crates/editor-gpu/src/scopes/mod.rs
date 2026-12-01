//! Native GPU Video Scopes (`Waveform`, `Parade`, `Vectorscope`, `Histogram`, and `Quad` layout,
//! Wave 7D): runs compute accumulation passes directly on pre-blit `Rgba16Float` composed frames and
//! resolves graticules + phosphor traces into a `1024x512` `Bgra8Unorm` presentation target.

use std::num::NonZeroU64;

pub const SCOPE_WIDTH: u32 = 1024;
pub const SCOPE_HEIGHT: u32 = 512;
pub const VECTOR_SIZE: u32 = 512;

/// Active scope visualization mode streamed from the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopeMode {
    WaveformRgb,
    WaveformR,
    WaveformG,
    WaveformB,
    WaveformLuma,
    Parade,
    Vectorscope,
    HistogramRgb,
    HistogramR,
    HistogramG,
    HistogramB,
    HistogramLuma,
    /// Multi-panel grid: Waveform (TL), Parade (TR), Histogram (BL), Vectorscope (BR).
    Quad,
}

impl ScopeMode {
    pub fn from_id(s: &str) -> Option<Self> {
        Some(match s {
            "waveform" | "waveform-rgb" => Self::WaveformRgb,
            "waveform-r" => Self::WaveformR,
            "waveform-g" => Self::WaveformG,
            "waveform-b" => Self::WaveformB,
            "waveform-luma" => Self::WaveformLuma,
            "parade" => Self::Parade,
            "vectorscope" => Self::Vectorscope,
            "histogram" | "histogram-rgb" => Self::HistogramRgb,
            "histogram-r" => Self::HistogramR,
            "histogram-g" => Self::HistogramG,
            "histogram-b" => Self::HistogramB,
            "histogram-luma" => Self::HistogramLuma,
            "quad" => Self::Quad,
            _ => return None,
        })
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::WaveformRgb => "waveform-rgb",
            Self::WaveformR => "waveform-r",
            Self::WaveformG => "waveform-g",
            Self::WaveformB => "waveform-b",
            Self::WaveformLuma => "waveform-luma",
            Self::Parade => "parade",
            Self::Vectorscope => "vectorscope",
            Self::HistogramRgb => "histogram-rgb",
            Self::HistogramR => "histogram-r",
            Self::HistogramG => "histogram-g",
            Self::HistogramB => "histogram-b",
            Self::HistogramLuma => "histogram-luma",
            Self::Quad => "quad",
        }
    }

    fn waveform_channel(self) -> Option<u32> {
        Some(match self {
            Self::WaveformRgb => 0,
            Self::WaveformR => 1,
            Self::WaveformG => 2,
            Self::WaveformB => 3,
            Self::WaveformLuma => 4,
            Self::Parade => 5,
            _ => return None,
        })
    }

    fn histogram_channel(self) -> Option<u32> {
        Some(match self {
            Self::HistogramRgb => 0,
            Self::HistogramR => 1,
            Self::HistogramG => 2,
            Self::HistogramB => 3,
            Self::HistogramLuma => 4,
            _ => return None,
        })
    }
}

/// Configuration pushed to the engine (`Message::ConfigureScopes`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScopeConfig {
    pub enabled: bool,
    pub mode: ScopeMode,
    pub intensity: f32,
}

impl Default for ScopeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: ScopeMode::Parade,
            intensity: 1.0,
        }
    }
}

const WAVEFORM_COMPUTE_WGSL: &str = r#"
struct Params {
  outW: u32,
  outH: u32,
  srcW: u32,
  srcH: u32,
  kr: f32,
  kb: f32,
  rangeMin: f32,
  rangeMax: f32,
};

@group(0) @binding(0) var inputTex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> accumR: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> accumG: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> accumB: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read_write> accumL: array<atomic<u32>>;
@group(0) @binding(5) var<uniform> params: Params;

fn normRange(v: f32, rMin: f32, rMax: f32) -> f32 {
  return clamp((v - rMin) / max(rMax - rMin, 0.001), 0.0, 1.0);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= params.srcW || gid.y >= params.srcH) { return; }
  let pixel = textureLoad(inputTex, vec2i(gid.xy), 0);

  let fxStart = f32(gid.x) * f32(params.outW) / f32(params.srcW);
  let fxEnd = f32(gid.x + 1u) * f32(params.outW) / f32(params.srcW);
  let xStart = u32(fxStart);
  let xEnd = min(max(xStart + 1u, u32(ceil(fxEnd))), params.outW);
  let colWeight = max(256u / max(xEnd - xStart, 1u), 16u);

  let hm1 = f32(params.outH - 1u);
  let maxY = i32(params.outH - 1u);
  let gK = array<f32, 5>(0.06, 0.24, 0.40, 0.24, 0.06);

  let rn = normRange(pixel.r, params.rangeMin, params.rangeMax);
  let gn = normRange(pixel.g, params.rangeMin, params.rangeMax);
  let bn = normRange(pixel.b, params.rangeMin, params.rangeMax);
  let kg = 1.0 - params.kr - params.kb;
  let ln = normRange(params.kr * pixel.r + kg * pixel.g + params.kb * pixel.b, params.rangeMin, params.rangeMax);

  let ryC = i32(hm1 - rn * hm1);
  let gyC = i32(hm1 - gn * hm1);
  let byC = i32(hm1 - bn * hm1);
  let lyC = i32(hm1 - ln * hm1);

  for (var d: i32 = -2; d <= 2; d += 1) {
    let w = u32(f32(colWeight) * gK[u32(d + 2)]);
    if (w > 0u) {
      let ri = u32(clamp(ryC + d, 0, maxY)) * params.outW;
      let gi = u32(clamp(gyC + d, 0, maxY)) * params.outW;
      let bi = u32(clamp(byC + d, 0, maxY)) * params.outW;
      let li = u32(clamp(lyC + d, 0, maxY)) * params.outW;
      for (var xx: u32 = xStart; xx < xEnd; xx += 1u) {
        atomicAdd(&accumR[ri + xx], w);
        atomicAdd(&accumG[gi + xx], w);
        atomicAdd(&accumB[bi + xx], w);
        atomicAdd(&accumL[li + xx], w);
      }
    }
  }
}
"#;

const WAVEFORM_RENDER_WGSL: &str = r#"
struct VertexOutput {
  @builtin(position) pos: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn vs(@builtin(vertex_index) vid: u32) -> VertexOutput {
  var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: VertexOutput;
  out.pos = vec4f(p[vid], 0.0, 1.0);
  out.uv = vec2f((p[vid].x + 1.0) * 0.5, (1.0 - p[vid].y) * 0.5);
  return out;
}

struct RenderParams {
  outW: f32,
  outH: f32,
  refValue: f32,
  intensity: f32,
  mode: u32,
  _p0: u32,
  _p1: u32,
  _p2: u32,
};

@group(0) @binding(0) var<storage, read> accumR: array<u32>;
@group(0) @binding(1) var<storage, read> accumG: array<u32>;
@group(0) @binding(2) var<storage, read> accumB: array<u32>;
@group(0) @binding(3) var<storage, read> accumL: array<u32>;
@group(0) @binding(4) var<uniform> params: RenderParams;

fn readAccum(ch: u32, x: i32, y: i32, w: i32, h: i32) -> f32 {
  let idx = u32(clamp(y, 0, h - 1)) * u32(w) + u32(clamp(x, 0, w - 1));
  if (ch == 0u) { return f32(accumR[idx]); }
  if (ch == 1u) { return f32(accumG[idx]); }
  if (ch == 2u) { return f32(accumB[idx]); }
  return f32(accumL[idx]);
}

fn sampleAccum(ch: u32, fx: f32, fy: f32, w: i32, h: i32) -> f32 {
  let x0 = i32(clamp(fx, 0.0, f32(w - 1)));
  let y0 = i32(clamp(fy, 0.0, f32(h - 1)));
  let x1 = min(x0 + 1, w - 1);
  let y1 = min(y0 + 1, h - 1);
  let dx = fract(fx);
  let dy = fract(fy);
  return mix(
    mix(readAccum(ch, x0, y0, w, h), readAccum(ch, x1, y0, w, h), dx),
    mix(readAccum(ch, x0, y1, w, h), readAccum(ch, x1, y1, w, h), dx),
    dy,
  );
}

fn bloom(ch: u32, ix: i32, iy: i32, w: i32, h: i32) -> f32 {
  let k = array<f32, 3>(0.25, 0.50, 0.25);
  var sum = 0.0;
  for (var dy: i32 = -1; dy <= 1; dy += 1) {
    for (var dx: i32 = -1; dx <= 1; dx += 1) {
      sum += readAccum(ch, ix + dx * 3, iy + dy * 3, w, h) * k[u32(dx + 1)] * k[u32(dy + 1)];
    }
  }
  return sum;
}

fn curve(v: f32, rv: f32, scale: f32) -> f32 {
  return clamp(pow(clamp(sqrt(v) / rv, 0.0, 1.0), 0.72) * scale, 0.0, 1.0);
}

@fragment
fn fs(in: VertexOutput) -> @location(0) vec4f {
  let uv = in.uv;
  let iw = i32(params.outW);
  let ih = i32(params.outH);
  let rv = max(params.refValue, 1.0);
  let s = params.intensity;

  var color = vec3f(0.035, 0.04, 0.048);

  // Horizontal IRE grid lines (0, 25, 50, 75, 100%)
  let yPct = 1.0 - uv.y;
  for (var i: i32 = 0; i <= 4; i += 1) {
    let level = f32(i) * 0.25;
    let d = abs(yPct - level);
    let line = smoothstep(0.004, 0.001, d);
    color = max(color, vec3f(0.11, 0.13, 0.16) * line);
  }

  let fy = uv.y * params.outH - 0.5;
  let iy = i32(fy + 0.5);

  if (params.mode == 5u) {
    let section = min(u32(uv.x * 3.0), 2u);
    let localX = fract(uv.x * 3.0);
    let fx = localX * params.outW - 0.5;
    let ix = i32(fx + 0.5);
    var trace = vec3f(0.0);
    if (section == 0u) {
      let c = curve(sampleAccum(0u, fx, fy, iw, ih), rv, s);
      let b = curve(bloom(0u, ix, iy, iw, ih), rv, s) * 0.25;
      trace = vec3f(1.0, 0.20, 0.18) * (c + b) + vec3f(c * c * 0.20);
    } else if (section == 1u) {
      let c = curve(sampleAccum(1u, fx, fy, iw, ih), rv, s);
      let b = curve(bloom(1u, ix, iy, iw, ih), rv, s) * 0.25;
      trace = vec3f(0.18, 1.0, 0.26) * (c + b) + vec3f(c * c * 0.20);
    } else {
      let c = curve(sampleAccum(2u, fx, fy, iw, ih), rv, s);
      let b = curve(bloom(2u, ix, iy, iw, ih), rv, s) * 0.25;
      trace = vec3f(0.22, 0.45, 1.0) * (c + b) + vec3f(c * c * 0.20);
    }
    let sep = smoothstep(0.004, 0.001, abs(localX));
    color = max(color, vec3f(0.15) * sep);
    color = max(color, trace);
  } else {
    let fx = uv.x * params.outW - 0.5;
    let ix = i32(fx + 0.5);
    if (params.mode == 0u) {
      let rc = curve(sampleAccum(0u, fx, fy, iw, ih), rv, s);
      let gc = curve(sampleAccum(1u, fx, fy, iw, ih), rv, s);
      let bc = curve(sampleAccum(2u, fx, fy, iw, ih), rv, s);
      color += vec3f(rc * 0.95, gc * 0.95, bc * 0.95);
    } else if (params.mode == 1u) {
      let c = curve(sampleAccum(0u, fx, fy, iw, ih), rv, s);
      color = max(color, vec3f(1.0, 0.24, 0.22) * c + vec3f(c * c * 0.35));
    } else if (params.mode == 2u) {
      let c = curve(sampleAccum(1u, fx, fy, iw, ih), rv, s);
      color = max(color, vec3f(0.22, 1.0, 0.32) * c + vec3f(c * c * 0.35));
    } else if (params.mode == 3u) {
      let c = curve(sampleAccum(2u, fx, fy, iw, ih), rv, s);
      color = max(color, vec3f(0.26, 0.52, 1.0) * c + vec3f(c * c * 0.35));
    } else {
      let c = curve(sampleAccum(3u, fx, fy, iw, ih), rv, s);
      let b = curve(bloom(3u, ix, iy, iw, ih), rv, s) * 0.22;
      color = max(color, vec3f(0.85, 0.92, 0.98) * (c + b));
    }
  }

  return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}
"#;

const VECTORSCOPE_COMPUTE_WGSL: &str = r#"
struct Params {
  outSize: u32,
  srcW: u32,
  srcH: u32,
  _pad: u32,
  kr: f32,
  kb: f32,
  _pad2: f32,
  _pad3: f32,
};

@group(0) @binding(0) var inputTex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> accumR: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> accumG: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> accumB: array<atomic<u32>>;
@group(0) @binding(4) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= params.srcW || gid.y >= params.srcH) { return; }
  let pixel = textureLoad(inputTex, vec2i(gid.xy), 0);
  let r = clamp(pixel.r, 0.0, 1.0);
  let g = clamp(pixel.g, 0.0, 1.0);
  let b = clamp(pixel.b, 0.0, 1.0);
  let kg = 1.0 - params.kr - params.kb;

  let y = params.kr * r + kg * g + params.kb * b;
  let cb = (b - y) / (2.0 * (1.0 - params.kb));
  let cr = (r - y) / (2.0 * (1.0 - params.kr));

  let center = f32(params.outSize) * 0.5;
  let scale = center * 0.92;
  let px = u32(clamp(center + cb * 2.0 * scale, 0.0, f32(params.outSize - 1u)));
  let py = u32(clamp(center - cr * 2.0 * scale, 0.0, f32(params.outSize - 1u)));

  let idx = py * params.outSize + px;
  atomicAdd(&accumR[idx], u32(max(r * 255.0, 1.0)));
  atomicAdd(&accumG[idx], u32(max(g * 255.0, 1.0)));
  atomicAdd(&accumB[idx], u32(max(b * 255.0, 1.0)));
}
"#;

const VECTORSCOPE_RENDER_WGSL: &str = r#"
struct VertexOutput {
  @builtin(position) pos: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn vs(@builtin(vertex_index) vid: u32) -> VertexOutput {
  var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: VertexOutput;
  out.pos = vec4f(p[vid], 0.0, 1.0);
  out.uv = vec2f((p[vid].x + 1.0) * 0.5, (1.0 - p[vid].y) * 0.5);
  return out;
}

struct Params {
  outSize: f32,
  refValue: f32,
  intensity: f32,
  _p0: f32,
};

@group(0) @binding(0) var<storage, read> accumR: array<u32>;
@group(0) @binding(1) var<storage, read> accumG: array<u32>;
@group(0) @binding(2) var<storage, read> accumB: array<u32>;
@group(0) @binding(3) var<uniform> params: Params;

fn readVS(ch: u32, x: i32, y: i32, sz: i32) -> f32 {
  let idx = u32(clamp(y, 0, sz - 1)) * u32(sz) + u32(clamp(x, 0, sz - 1));
  if (ch == 0u) { return f32(accumR[idx]); }
  if (ch == 1u) { return f32(accumG[idx]); }
  return f32(accumB[idx]);
}

fn sampleVS(ch: u32, fx: f32, fy: f32, sz: i32) -> f32 {
  let x0 = i32(clamp(fx, 0.0, f32(sz - 1)));
  let y0 = i32(clamp(fy, 0.0, f32(sz - 1)));
  let x1 = min(x0 + 1, sz - 1);
  let y1 = min(y0 + 1, sz - 1);
  let dx = fract(fx);
  let dy = fract(fy);
  return mix(
    mix(readVS(ch, x0, y0, sz), readVS(ch, x1, y0, sz), dx),
    mix(readVS(ch, x0, y1, sz), readVS(ch, x1, y1, sz), dx),
    dy,
  );
}

@fragment
fn fs(in: VertexOutput) -> @location(0) vec4f {
  // Center the 512x512 square graticule horizontally inside 1024x512 (`x` in `[0.25..0.75]`).
  let sqUv = vec2f((in.uv.x - 0.25) * 2.0, in.uv.y);
  var color = vec3f(0.035, 0.04, 0.048);
  if (sqUv.x < 0.0 || sqUv.x >= 1.0) {
    return vec4f(color, 1.0);
  }

  let size = params.outSize;
  let isz = i32(size);
  let center = 0.5;
  let d = distance(sqUv, vec2f(center));
  let radiusFull = 0.46;
  let radius75 = radiusFull * 0.75;
  let radius25 = radiusFull * 0.25;
  let lineW = 1.5 / size;

  color = mix(vec3f(0.20), color, smoothstep(0.0, lineW, abs(d - radiusFull)));
  color = mix(vec3f(0.14), color, smoothstep(0.0, lineW, abs(d - radius75)));
  color = mix(vec3f(0.10), color, smoothstep(0.0, lineW, abs(d - radius25)));

  if (d < radiusFull + 0.01) {
    color = mix(vec3f(0.12), color, smoothstep(0.0, lineW, abs(sqUv.y - center)));
    color = mix(vec3f(0.12), color, smoothstep(0.0, lineW, abs(sqUv.x - center)));
    let angle = atan2(-(sqUv.y - center), sqUv.x - center);
    if (d > 0.01) {
      color = mix(vec3f(0.32, 0.22, 0.09), color, smoothstep(0.0, lineW, abs(angle - radians(123.0))));
    }
  }

  let fx = sqUv.x * size - 0.5;
  let fy = sqUv.y * size - 0.5;
  let rc = sampleVS(0u, fx, fy, isz);
  let gc = sampleVS(1u, fx, fy, isz);
  let bc = sampleVS(2u, fx, fy, isz);
  let total = rc + gc + bc;
  if (total > 0.0) {
    let rv = max(params.refValue, 1.0);
    let density = pow(clamp(sqrt(total / 3.0) / rv, 0.0, 1.0), 0.7) * params.intensity;
    let chroma = vec3f(rc / total, gc / total, bc / total) * 3.0;
    let trace = mix(chroma, vec3f(1.0), density * density * 0.5) * density;
    color = max(color, clamp(trace, vec3f(0.0), vec3f(1.0)));
  }

  return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}
"#;

const HISTOGRAM_COMPUTE_WGSL: &str = r#"
struct Params {
  srcW: u32,
  srcH: u32,
  _pad0: u32,
  _pad1: u32,
  kr: f32,
  kb: f32,
  rangeMin: f32,
  rangeMax: f32,
};

@group(0) @binding(0) var inputTex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> histR: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> histG: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> histB: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read_write> histL: array<atomic<u32>>;
@group(0) @binding(5) var<uniform> params: Params;

fn normRange(v: f32, rMin: f32, rMax: f32) -> f32 {
  return clamp((v - rMin) / max(rMax - rMin, 0.001), 0.0, 1.0);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= params.srcW || gid.y >= params.srcH) { return; }
  let pixel = textureLoad(inputTex, vec2i(gid.xy), 0);
  let r = min(u32(normRange(pixel.r, params.rangeMin, params.rangeMax) * 255.0), 255u);
  let g = min(u32(normRange(pixel.g, params.rangeMin, params.rangeMax) * 255.0), 255u);
  let b = min(u32(normRange(pixel.b, params.rangeMin, params.rangeMax) * 255.0), 255u);
  let kg = 1.0 - params.kr - params.kb;
  let lum = normRange(params.kr * pixel.r + kg * pixel.g + params.kb * pixel.b, params.rangeMin, params.rangeMax);
  let l = min(u32(lum * 255.0), 255u);
  atomicAdd(&histR[r], 1u);
  atomicAdd(&histG[g], 1u);
  atomicAdd(&histB[b], 1u);
  atomicAdd(&histL[l], 1u);
}
"#;

const HISTOGRAM_RENDER_WGSL: &str = r#"
struct VertexOutput {
  @builtin(position) pos: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn vs(@builtin(vertex_index) vid: u32) -> VertexOutput {
  var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: VertexOutput;
  out.pos = vec4f(p[vid], 0.0, 1.0);
  out.uv = vec2f((p[vid].x + 1.0) * 0.5, (1.0 - p[vid].y) * 0.5);
  return out;
}

struct Params {
  totalPixels: f32,
  mode: f32,
  intensity: f32,
  _pad: f32,
};

@group(0) @binding(0) var<storage, read> histR: array<u32>;
@group(0) @binding(1) var<storage, read> histG: array<u32>;
@group(0) @binding(2) var<storage, read> histB: array<u32>;
@group(0) @binding(3) var<storage, read> histL: array<u32>;
@group(0) @binding(4) var<uniform> params: Params;

fn readHist(ch: u32, bin: u32) -> f32 {
  if (ch == 0u) { return f32(histR[bin]); }
  if (ch == 1u) { return f32(histG[bin]); }
  if (ch == 2u) { return f32(histB[bin]); }
  return f32(histL[bin]);
}

fn sampleHist(ch: u32, fx: f32) -> f32 {
  let b0 = u32(clamp(fx, 0.0, 255.0));
  let b1 = min(b0 + 1u, 255u);
  return mix(readHist(ch, b0), readHist(ch, b1), fract(fx));
}

@fragment
fn fs(in: VertexOutput) -> @location(0) vec4f {
  let uv = in.uv;
  let fx = uv.x * 255.0;
  let scale = params.intensity / sqrt(max(params.totalPixels, 1.0) * 0.08);
  let rH = sqrt(sampleHist(0u, fx)) * scale;
  let gH = sqrt(sampleHist(1u, fx)) * scale;
  let bH = sqrt(sampleHist(2u, fx)) * scale;
  let lH = sqrt(sampleHist(3u, fx)) * scale;

  let y = 1.0 - uv.y;
  let aaW = 0.004;
  let mode = u32(params.mode + 0.5);
  var color = vec3f(0.035, 0.04, 0.048);

  if (mode == 0u) {
    let lFill = smoothstep(lH, lH - aaW, y);
    let rFill = smoothstep(rH, rH - aaW, y);
    let gFill = smoothstep(gH, gH - aaW, y);
    let bFill = smoothstep(bH, bH - aaW, y);
    color += vec3f(0.08) * lFill;
    color += vec3f(0.55, 0.08, 0.08) * rFill;
    color += vec3f(0.08, 0.52, 0.08) * gFill;
    color += vec3f(0.08, 0.10, 0.58) * bFill;
  } else if (mode == 1u) {
    color = max(color, vec3f(0.75, 0.14, 0.14) * smoothstep(rH, rH - aaW, y));
  } else if (mode == 2u) {
    color = max(color, vec3f(0.14, 0.72, 0.14) * smoothstep(gH, gH - aaW, y));
  } else if (mode == 3u) {
    color = max(color, vec3f(0.16, 0.24, 0.80) * smoothstep(bH, bH - aaW, y));
  } else {
    color = max(color, vec3f(0.65) * smoothstep(lH, lH - aaW, y));
  }

  for (var i = 1u; i <= 3u; i += 1u) {
    let gx = f32(i) * 0.25;
    color = max(color, vec3f(0.10) * smoothstep(0.003, 0.001, abs(uv.x - gx)));
    color = max(color, vec3f(0.07) * smoothstep(0.004, 0.001, abs(y - gx)));
  }

  return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}
"#;

/// Stateful GPU scope evaluator & renderer (one per engine producer).
pub struct ScopeRenderer {
    wf_compute: wgpu::ComputePipeline,
    wf_compute_bgl: wgpu::BindGroupLayout,
    wf_render: wgpu::RenderPipeline,
    wf_render_bgl: wgpu::BindGroupLayout,
    vs_compute: wgpu::ComputePipeline,
    vs_compute_bgl: wgpu::BindGroupLayout,
    vs_render: wgpu::RenderPipeline,
    vs_render_bgl: wgpu::BindGroupLayout,
    hist_compute: wgpu::ComputePipeline,
    hist_compute_bgl: wgpu::BindGroupLayout,
    hist_render: wgpu::RenderPipeline,
    hist_render_bgl: wgpu::BindGroupLayout,
    accum_r: wgpu::Buffer,
    accum_g: wgpu::Buffer,
    accum_b: wgpu::Buffer,
    accum_l: wgpu::Buffer,
    vs_r: wgpu::Buffer,
    vs_g: wgpu::Buffer,
    vs_b: wgpu::Buffer,
    hist_r: wgpu::Buffer,
    hist_g: wgpu::Buffer,
    hist_b: wgpu::Buffer,
    hist_l: wgpu::Buffer,
}

fn storage_buf(device: &wgpu::Device, label: &str, bytes: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn uniform_buf(device: &wgpu::Device, label: &str, words: &[u32]) -> wgpu::Buffer {
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: true,
    });
    buf.slice(..)
        .get_mapped_range_mut()
        .expect("mapped")
        .copy_from_slice(&bytes);
    buf.unmap();
    buf
}

fn bgl_tex_ro(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn bgl_storage(
    binding: u32,
    visibility: wgpu::ShaderStages,
    read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: Some(NonZeroU64::new(4).unwrap()),
        },
        count: None,
    }
}

fn bgl_uniform(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn make_compute(
    device: &wgpu::Device,
    label: &str,
    wgsl: &str,
    bgl: &wgpu::BindGroupLayout,
) -> wgpu::ComputePipeline {
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pl),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn make_render(
    device: &wgpu::Device,
    label: &str,
    wgsl: &str,
    bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl ScopeRenderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let wf_bytes = u64::from(SCOPE_WIDTH * SCOPE_HEIGHT * 4);
        let vs_bytes = u64::from(VECTOR_SIZE * VECTOR_SIZE * 4);
        let hist_bytes = 256 * 4u64;

        let wf_compute_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scope wf compute bgl"),
            entries: &[
                bgl_tex_ro(0),
                bgl_storage(1, wgpu::ShaderStages::COMPUTE, false),
                bgl_storage(2, wgpu::ShaderStages::COMPUTE, false),
                bgl_storage(3, wgpu::ShaderStages::COMPUTE, false),
                bgl_storage(4, wgpu::ShaderStages::COMPUTE, false),
                bgl_uniform(5, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let wf_render_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scope wf render bgl"),
            entries: &[
                bgl_storage(0, wgpu::ShaderStages::FRAGMENT, true),
                bgl_storage(1, wgpu::ShaderStages::FRAGMENT, true),
                bgl_storage(2, wgpu::ShaderStages::FRAGMENT, true),
                bgl_storage(3, wgpu::ShaderStages::FRAGMENT, true),
                bgl_uniform(4, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let vs_compute_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scope vs compute bgl"),
            entries: &[
                bgl_tex_ro(0),
                bgl_storage(1, wgpu::ShaderStages::COMPUTE, false),
                bgl_storage(2, wgpu::ShaderStages::COMPUTE, false),
                bgl_storage(3, wgpu::ShaderStages::COMPUTE, false),
                bgl_uniform(4, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let vs_render_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scope vs render bgl"),
            entries: &[
                bgl_storage(0, wgpu::ShaderStages::FRAGMENT, true),
                bgl_storage(1, wgpu::ShaderStages::FRAGMENT, true),
                bgl_storage(2, wgpu::ShaderStages::FRAGMENT, true),
                bgl_uniform(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let hist_compute_bgl = wf_compute_bgl.clone();
        let hist_render_bgl = wf_render_bgl.clone();

        Self {
            wf_compute: make_compute(
                device,
                "scope wf compute",
                WAVEFORM_COMPUTE_WGSL,
                &wf_compute_bgl,
            ),
            wf_compute_bgl,
            wf_render: make_render(
                device,
                "scope wf render",
                WAVEFORM_RENDER_WGSL,
                &wf_render_bgl,
                target_format,
            ),
            wf_render_bgl,
            vs_compute: make_compute(
                device,
                "scope vs compute",
                VECTORSCOPE_COMPUTE_WGSL,
                &vs_compute_bgl,
            ),
            vs_compute_bgl,
            vs_render: make_render(
                device,
                "scope vs render",
                VECTORSCOPE_RENDER_WGSL,
                &vs_render_bgl,
                target_format,
            ),
            vs_render_bgl,
            hist_compute: make_compute(
                device,
                "scope hist compute",
                HISTOGRAM_COMPUTE_WGSL,
                &hist_compute_bgl,
            ),
            hist_compute_bgl,
            hist_render: make_render(
                device,
                "scope hist render",
                HISTOGRAM_RENDER_WGSL,
                &hist_render_bgl,
                target_format,
            ),
            hist_render_bgl,
            accum_r: storage_buf(device, "scope wf r", wf_bytes),
            accum_g: storage_buf(device, "scope wf g", wf_bytes),
            accum_b: storage_buf(device, "scope wf b", wf_bytes),
            accum_l: storage_buf(device, "scope wf l", wf_bytes),
            vs_r: storage_buf(device, "scope vs r", vs_bytes),
            vs_g: storage_buf(device, "scope vs g", vs_bytes),
            vs_b: storage_buf(device, "scope vs b", vs_bytes),
            hist_r: storage_buf(device, "scope hist r", hist_bytes),
            hist_g: storage_buf(device, "scope hist g", hist_bytes),
            hist_b: storage_buf(device, "scope hist b", hist_bytes),
            hist_l: storage_buf(device, "scope hist l", hist_bytes),
        }
    }

    /// Encode compute analysis on `source` (`src_size`) and draw the requested scope into `target` (`1024x512`).
    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        src_size: (u32, u32),
        target: &wgpu::Texture,
        config: ScopeConfig,
    ) {
        let src_view = source.create_view(&Default::default());
        let dst_view = target.create_view(&Default::default());
        let (src_w, src_h) = (src_size.0.max(1), src_size.1.max(1));
        let total_px = f32::from_bits(0) + (src_w * src_h) as f32;
        let intensity = config.intensity.clamp(0.1, 3.0);
        let ref_val_wf =
            ((src_w as f32 * src_h as f32 / (SCOPE_WIDTH as f32 * 4.0)).sqrt() * 8.0).max(12.0);
        let ref_val_vs = ((src_w as f32 * src_h as f32).sqrt() * 1.4).max(16.0);

        let want_wf =
            matches!(config.mode, ScopeMode::Quad) || config.mode.waveform_channel().is_some();
        let want_vs = matches!(config.mode, ScopeMode::Quad | ScopeMode::Vectorscope);
        let want_hist =
            matches!(config.mode, ScopeMode::Quad) || config.mode.histogram_channel().is_some();

        if want_wf {
            for b in [&self.accum_r, &self.accum_g, &self.accum_b, &self.accum_l] {
                encoder.clear_buffer(b, 0, None);
            }
            let u = uniform_buf(
                device,
                "wf cparams",
                &[
                    SCOPE_WIDTH,
                    SCOPE_HEIGHT,
                    src_w,
                    src_h,
                    0.2126f32.to_bits(),
                    0.0722f32.to_bits(),
                    0.0f32.to_bits(),
                    1.0f32.to_bits(),
                ],
            );
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("wf compute bg"),
                layout: &self.wf_compute_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.accum_r.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.accum_g.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.accum_b.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: self.accum_l.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: u.as_entire_binding(),
                    },
                ],
            });
            let mut cp = encoder.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.wf_compute);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(src_w.div_ceil(16), src_h.div_ceil(16), 1);
        }

        if want_vs {
            for b in [&self.vs_r, &self.vs_g, &self.vs_b] {
                encoder.clear_buffer(b, 0, None);
            }
            let u = uniform_buf(
                device,
                "vs cparams",
                &[
                    VECTOR_SIZE,
                    src_w,
                    src_h,
                    0,
                    0.2126f32.to_bits(),
                    0.0722f32.to_bits(),
                    0,
                    0,
                ],
            );
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vs compute bg"),
                layout: &self.vs_compute_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.vs_r.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.vs_g.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.vs_b.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: u.as_entire_binding(),
                    },
                ],
            });
            let mut cp = encoder.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.vs_compute);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(src_w.div_ceil(16), src_h.div_ceil(16), 1);
        }

        if want_hist {
            for b in [&self.hist_r, &self.hist_g, &self.hist_b, &self.hist_l] {
                encoder.clear_buffer(b, 0, None);
            }
            let u = uniform_buf(
                device,
                "hist cparams",
                &[
                    src_w,
                    src_h,
                    0,
                    0,
                    0.2126f32.to_bits(),
                    0.0722f32.to_bits(),
                    0.0f32.to_bits(),
                    1.0f32.to_bits(),
                ],
            );
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hist compute bg"),
                layout: &self.hist_compute_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.hist_r.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.hist_g.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.hist_b.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: self.hist_l.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: u.as_entire_binding(),
                    },
                ],
            });
            let mut cp = encoder.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.hist_compute);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(src_w.div_ceil(16), src_h.div_ceil(16), 1);
        }

        let wf_bg = |mode_num: u32| {
            let u = uniform_buf(
                device,
                "wf rparams",
                &[
                    (SCOPE_WIDTH as f32).to_bits(),
                    (SCOPE_HEIGHT as f32).to_bits(),
                    ref_val_wf.to_bits(),
                    intensity.to_bits(),
                    mode_num,
                    0,
                    0,
                    0,
                ],
            );
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("wf render bg"),
                layout: &self.wf_render_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.accum_r.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.accum_g.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.accum_b.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.accum_l.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: u.as_entire_binding(),
                    },
                ],
            })
        };
        let vs_bg = || {
            let u = uniform_buf(
                device,
                "vs rparams",
                &[
                    (VECTOR_SIZE as f32).to_bits(),
                    ref_val_vs.to_bits(),
                    intensity.to_bits(),
                    0,
                ],
            );
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vs render bg"),
                layout: &self.vs_render_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.vs_r.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.vs_g.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.vs_b.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: u.as_entire_binding(),
                    },
                ],
            })
        };
        let hist_bg = |mode_num: u32| {
            let u = uniform_buf(
                device,
                "hist rparams",
                &[
                    total_px.to_bits(),
                    (mode_num as f32).to_bits(),
                    intensity.to_bits(),
                    0,
                ],
            );
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hist render bg"),
                layout: &self.hist_render_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.hist_r.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.hist_g.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.hist_b.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.hist_l.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: u.as_entire_binding(),
                    },
                ],
            })
        };

        let bg_wf_main = want_wf.then(|| wf_bg(config.mode.waveform_channel().unwrap_or(0)));
        let bg_parade_quad = matches!(config.mode, ScopeMode::Quad).then(|| wf_bg(5));
        let bg_vs = want_vs.then(vs_bg);
        let bg_hist = want_hist.then(|| hist_bg(config.mode.histogram_channel().unwrap_or(0)));

        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scope render"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.035,
                        g: 0.04,
                        b: 0.048,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        if matches!(config.mode, ScopeMode::Quad) {
            let hw = (SCOPE_WIDTH / 2) as f32;
            let hh = (SCOPE_HEIGHT / 2) as f32;
            // TL: Waveform Luma/RGB, TR: Parade, BL: Histogram, BR: Vectorscope
            rp.set_viewport(0.0, 0.0, hw, hh, 0.0, 1.0);
            rp.set_pipeline(&self.wf_render);
            rp.set_bind_group(0, bg_wf_main.as_ref().unwrap(), &[]);
            rp.draw(0..3, 0..1);

            rp.set_viewport(hw, 0.0, hw, hh, 0.0, 1.0);
            rp.set_pipeline(&self.wf_render);
            rp.set_bind_group(0, bg_parade_quad.as_ref().unwrap(), &[]);
            rp.draw(0..3, 0..1);

            rp.set_viewport(0.0, hh, hw, hh, 0.0, 1.0);
            rp.set_pipeline(&self.hist_render);
            rp.set_bind_group(0, bg_hist.as_ref().unwrap(), &[]);
            rp.draw(0..3, 0..1);

            rp.set_viewport(hw, hh, hw, hh, 0.0, 1.0);
            rp.set_pipeline(&self.vs_render);
            rp.set_bind_group(0, bg_vs.as_ref().unwrap(), &[]);
            rp.draw(0..3, 0..1);
        } else if let Some(bg) = bg_wf_main.as_ref() {
            rp.set_pipeline(&self.wf_render);
            rp.set_bind_group(0, bg, &[]);
            rp.draw(0..3, 0..1);
        } else if let Some(bg) = bg_vs.as_ref() {
            rp.set_pipeline(&self.vs_render);
            rp.set_bind_group(0, bg, &[]);
            rp.draw(0..3, 0..1);
        } else if let Some(bg) = bg_hist.as_ref() {
            rp.set_pipeline(&self.hist_render);
            rp.set_bind_group(0, bg, &[]);
            rp.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    fn f32_to_f16_word(v: f32) -> u16 {
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        if exp <= 0 {
            return sign;
        }
        if exp >= 31 {
            return sign | 0x7c00;
        }
        sign | ((exp as u16) << 10) | (((bits >> 13) & 0x3ff) as u16)
    }

    fn upload_test_src(
        gpu: &Gpu,
        w: u32,
        h: u32,
        f: impl Fn(u32, u32) -> [f32; 4],
    ) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scope src"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let row_bytes = (w as usize) * 8;
        let padded = row_bytes.div_ceil(256) * 256;
        let mut raw = vec![0u8; padded * h as usize];
        for y in 0..h {
            for x in 0..w {
                let p = f(x, y);
                for (c, &v) in p.iter().enumerate() {
                    let off = y as usize * padded + x as usize * 8 + c * 2;
                    raw[off..off + 2].copy_from_slice(&f32_to_f16_word(v).to_le_bytes());
                }
            }
        }
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
            tex.size(),
        );
        tex
    }

    fn read_bgra_scope(gpu: &Gpu, tex: &wgpu::Texture) -> Vec<[u8; 4]> {
        let row_bytes = (SCOPE_WIDTH as usize) * 4;
        let padded = row_bytes.div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scope rb"),
            size: (padded * SCOPE_HEIGHT as usize) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(SCOPE_HEIGHT),
                },
            },
            tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let mut out = Vec::with_capacity((SCOPE_WIDTH * SCOPE_HEIGHT) as usize);
        for y in 0..SCOPE_HEIGHT as usize {
            for x in 0..SCOPE_WIDTH as usize {
                let off = y * padded + x * 4;
                // BGRA -> [R, G, B, A]
                out.push([
                    mapped[off + 2],
                    mapped[off + 1],
                    mapped[off],
                    mapped[off + 3],
                ]);
            }
        }
        out
    }

    #[test]
    fn native_scopes_render_parade_waveform_vectorscope_histogram_and_quad() {
        let gpu = Gpu::new(true).expect("GPU");
        let scopes = ScopeRenderer::new(&gpu.device, wgpu::TextureFormat::Bgra8Unorm);
        let dst = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scope dst"),
            size: wgpu::Extent3d {
                width: SCOPE_WIDTH,
                height: SCOPE_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        // Pure mid-gray frame (0.5, 0.5, 0.5): Parade lights row 255 in R, G, and B thirds
        let gray_src = upload_test_src(&gpu, 64, 64, |_, _| [0.5, 0.5, 0.5, 1.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        scopes.encode(
            &gpu.device,
            &mut enc,
            &gray_src,
            (64, 64),
            &dst,
            ScopeConfig {
                enabled: true,
                mode: ScopeMode::Parade,
                intensity: 1.5,
            },
        );
        gpu.queue.submit([enc.finish()]);
        let px = read_bgra_scope(&gpu, &dst);
        let r_mid = px[255 * SCOPE_WIDTH as usize + 160];
        let g_mid = px[255 * SCOPE_WIDTH as usize + 512];
        let b_mid = px[255 * SCOPE_WIDTH as usize + 848];
        assert!(
            r_mid[0] > 100 && r_mid[0] > r_mid[2],
            "Parade left third not red: {r_mid:?}"
        );
        assert!(
            g_mid[1] > 100 && g_mid[1] > g_mid[0],
            "Parade middle third not green: {g_mid:?}"
        );
        assert!(
            b_mid[2] > 100 && b_mid[2] > b_mid[0],
            "Parade right third not blue: {b_mid:?}"
        );

        // Saturated red/green/blue frame -> Vectorscope + Histogram + Waveform + Quad all render cleanly
        let bars_src = upload_test_src(&gpu, 64, 64, |x, _| {
            if x < 21 {
                [0.8, 0.1, 0.1, 1.0]
            } else if x < 42 {
                [0.1, 0.8, 0.1, 1.0]
            } else {
                [0.1, 0.1, 0.8, 1.0]
            }
        });
        for mode in [
            ScopeMode::WaveformRgb,
            ScopeMode::Vectorscope,
            ScopeMode::HistogramRgb,
            ScopeMode::Quad,
        ] {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            scopes.encode(
                &gpu.device,
                &mut enc,
                &bars_src,
                (64, 64),
                &dst,
                ScopeConfig {
                    enabled: true,
                    mode,
                    intensity: 1.4,
                },
            );
            gpu.queue.submit([enc.finish()]);
            let out = read_bgra_scope(&gpu, &dst);
            let bright = out
                .iter()
                .filter(|p| p[0] > 60 || p[1] > 60 || p[2] > 60)
                .count();
            assert!(
                bright > 50,
                "scope mode {:?} produced too few lit pixels ({bright})",
                mode
            );
        }
    }
}
