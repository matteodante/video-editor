import {
  CUBE_MAX_SHAPER_SIZE,
  CUBE_MAX_SIZE,
  CUBE_MIN_SIZE,
  type CubeLut1D,
  type CubeLut3D,
  type ParsedCube,
} from '../cube'
import {
  LUT_TEXTURE_BYTES_PER_TEXEL,
  LUT_TEXTURE_FORMAT,
  createLutTextureLayout,
  encodeLutTexture,
  floatToHalfBits,
  type LookId,
  type LookPass,
} from '../lut-texture'
import { FULLSCREEN_VERTEX_WGSL, assertPassSize, createPassPipeline } from './pass'

export const LOOK_UNIFORM_FLOATS = 16

const LOOK_UNIFORM_BYTES = LOOK_UNIFORM_FLOATS * 4

export const LOOK_SHAPER_SIZE = 1024

export const LOOK_FORMATS: readonly GPUTextureFormat[] = ['rgba8unorm', 'rgba16float']

const LOOK_TEXTURE_USAGE = 0x04 | 0x02

const HALF_ONE_BITS = 0x3c00

export interface LookUploads {
  upload(data: ArrayBufferView): { readonly buffer: GPUBuffer; readonly offset: number; readonly size: number }
}

export interface LookStage extends LookPass {
  encode(
    encoder: GPUCommandEncoder,
    input: GPUTextureView,
    output: GPUTextureView,
    look: LookId,
    intensity: number,
    size: { readonly width: number; readonly height: number },
    uploads?: LookUploads,
  ): void
  setLook(look: LookId, cube: ParsedCube): void
  removeLook(look: LookId): void
  destroy(): void
}

export function packLookUniforms(cube: ParsedCube, intensity: number): Float32Array {
  const table = cube.lut3d
  if (table === null) {
    throw new Error(
      'packLookUniforms: the .cube file has no LUT_3D_SIZE, so it holds a shaper and not a look',
    )
  }
  if (!Number.isInteger(table.size) || table.size < CUBE_MIN_SIZE || table.size > CUBE_MAX_SIZE) {
    throw new RangeError(
      `packLookUniforms: the table's size must be an integer between ${CUBE_MIN_SIZE} and ${CUBE_MAX_SIZE}, got ${table.size}`,
    )
  }
  if (!Number.isFinite(intensity) || intensity < 0 || intensity > 1) {
    throw new RangeError(
      `packLookUniforms: the intensity must be a number from 0 to 1, got ${intensity}`,
    )
  }
  const floats = new Float32Array(LOOK_UNIFORM_FLOATS)
  floats[0] = table.domainMin[0]
  floats[1] = table.domainMin[1]
  floats[2] = table.domainMin[2]
  floats[3] = intensity
  floats[4] = table.domainMax[0]
  floats[5] = table.domainMax[1]
  floats[6] = table.domainMax[2]
  floats[7] = table.size
  const shaper = cube.shaper
  if (shaper !== null) {
    floats[8] = shaper.domainMin[0]
    floats[9] = shaper.domainMin[1]
    floats[10] = shaper.domainMin[2]
    floats[11] = 1
    floats[12] = shaper.domainMax[0]
    floats[13] = shaper.domainMax[1]
    floats[14] = shaper.domainMax[2]
  }
  return floats
}

function assertShaper(functionName: string, shaper: CubeLut1D): void {
  if (
    !Number.isInteger(shaper.size) ||
    shaper.size < CUBE_MIN_SIZE ||
    shaper.size > CUBE_MAX_SHAPER_SIZE
  ) {
    throw new RangeError(
      `${functionName}: the shaper's size must be an integer between ${CUBE_MIN_SIZE} and ${CUBE_MAX_SHAPER_SIZE}, got ${shaper.size}`,
    )
  }
  if (shaper.data.length !== shaper.size * 3) {
    throw new RangeError(
      `${functionName}: the shaper's data must hold ${shaper.size * 3} values, got ${shaper.data.length}`,
    )
  }
}

function shaperChannel(shaper: CubeLut1D, value: number, channel: number): number {
  const minimum = shaper.domainMin[channel] as number
  const maximum = shaper.domainMax[channel] as number
  const range = maximum - minimum
  const normalized = range === 0 ? 0 : Math.min(Math.max((value - minimum) / range, 0), 1)
  const coordinate = normalized * (shaper.size - 1)
  const index = Math.min(Math.floor(coordinate), shaper.size - 2)
  const fraction = coordinate - index
  const from = shaper.data[index * 3 + channel] as number
  const to = shaper.data[(index + 1) * 3 + channel] as number
  return from + (to - from) * fraction
}

export function encodeShaperTexture(shaper: CubeLut1D): Uint8Array {
  assertShaper('encodeShaperTexture', shaper)
  const bytes = new Uint8Array(LOOK_SHAPER_SIZE * LUT_TEXTURE_BYTES_PER_TEXEL)
  let offset = 0
  for (let index = 0; index < LOOK_SHAPER_SIZE; index++) {
    const position = index / (LOOK_SHAPER_SIZE - 1)
    for (let channel = 0; channel < 3; channel++) {
      const minimum = shaper.domainMin[channel] as number
      const maximum = shaper.domainMax[channel] as number
      const value = minimum + (maximum - minimum) * position
      const bits = floatToHalfBits(shaperChannel(shaper, value, channel))
      bytes[offset++] = bits & 0xff
      bytes[offset++] = bits >>> 8
    }
    bytes[offset++] = HALF_ONE_BITS & 0xff
    bytes[offset++] = HALF_ONE_BITS >>> 8
  }
  return bytes
}

function identityShaper(): CubeLut1D {
  const data = new Float32Array(LOOK_SHAPER_SIZE * 3)
  for (let index = 0; index < LOOK_SHAPER_SIZE; index++) {
    const value = index / (LOOK_SHAPER_SIZE - 1)
    data[index * 3] = value
    data[index * 3 + 1] = value
    data[index * 3 + 2] = value
  }
  return { size: LOOK_SHAPER_SIZE, data, domainMin: [0, 0, 0], domainMax: [1, 1, 1] }
}

const LOOK_FRAGMENT_WGSL = `
struct Uniforms {
  gridMin: vec4f,
  gridMax: vec4f,
  shaperMin: vec4f,
  shaperMax: vec4f,
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var inputTexture: texture_2d<f32>;
@group(0) @binding(2) var lutTexture: texture_3d<f32>;
@group(0) @binding(3) var shaperTexture: texture_2d<f32>;

const SHAPER_SIZE: f32 = ${LOOK_SHAPER_SIZE}.0;

// One channel of the shaper: the file's domain, then the two neighbouring entries blended by the
// fraction — a 10-bit code lands on an entry and interpolates with weight 0.
fn shaperChannel(value: f32, minimum: f32, maximum: f32, channel: u32) -> f32 {
  let range = maximum - minimum;
  let normalized = select(0.0, clamp((value - minimum) / range, 0.0, 1.0), range != 0.0);
  let coordinate = normalized * (SHAPER_SIZE - 1.0);
  let index = min(i32(floor(coordinate)), i32(SHAPER_SIZE) - 2);
  let fraction = coordinate - f32(index);
  let lower = textureLoad(shaperTexture, vec2i(index, 0), 0);
  let upper = textureLoad(shaperTexture, vec2i(index + 1, 0), 0);
  return lower[channel] + (upper[channel] - lower[channel]) * fraction;
}

fn shaper(value: vec3f) -> vec3f {
  if (uniforms.shaperMin.w < 0.5) {
    return value;
  }
  return vec3f(
    shaperChannel(value.x, uniforms.shaperMin.x, uniforms.shaperMax.x, 0u),
    shaperChannel(value.y, uniforms.shaperMin.y, uniforms.shaperMax.y, 1u),
    shaperChannel(value.z, uniforms.shaperMin.z, uniforms.shaperMax.z, 2u),
  );
}

fn corner(cell: vec3u, offset: vec3u) -> vec4f {
  return textureLoad(lutTexture, vec3i(cell + offset), 0);
}

// The six tetrahedra of tetrahedral.ts's tetrahedralChannel, with the same conditions in the same
// order: a = c000, b = the first corner after it, c = the second, d = c111. The four weights sum to
// 1, and the blend runs left to right.
fn tetrahedral(cell: vec3u, f: vec3f) -> vec3f {
  let c000 = corner(cell, vec3u(0u, 0u, 0u));
  let c100 = corner(cell, vec3u(1u, 0u, 0u));
  let c010 = corner(cell, vec3u(0u, 1u, 0u));
  let c110 = corner(cell, vec3u(1u, 1u, 0u));
  let c001 = corner(cell, vec3u(0u, 0u, 1u));
  let c101 = corner(cell, vec3u(1u, 0u, 1u));
  let c011 = corner(cell, vec3u(0u, 1u, 1u));
  let c111 = corner(cell, vec3u(1u, 1u, 1u));
  var a = c000.rgb;
  var b = c100.rgb;
  var c = c110.rgb;
  var d = c111.rgb;
  var w0 = 1.0 - f.x;
  var w1 = f.x - f.y;
  var w2 = f.y - f.z;
  var w3 = f.z;
  if (f.x > f.y) {
    if (f.y <= f.z) {
      if (f.x > f.z) {
        // x > z >= y
        b = c100.rgb;
        c = c101.rgb;
        d = c111.rgb;
        w0 = 1.0 - f.x;
        w1 = f.x - f.z;
        w2 = f.z - f.y;
        w3 = f.y;
      } else {
        // z >= x > y
        b = c001.rgb;
        c = c101.rgb;
        d = c111.rgb;
        w0 = 1.0 - f.z;
        w1 = f.z - f.x;
        w2 = f.x - f.y;
        w3 = f.y;
      }
    }
  } else if (f.z > f.y) {
    // z > y >= x
    b = c001.rgb;
    c = c011.rgb;
    d = c111.rgb;
    w0 = 1.0 - f.z;
    w1 = f.z - f.y;
    w2 = f.y - f.x;
    w3 = f.x;
  } else if (f.z > f.x) {
    // y >= z > x
    b = c010.rgb;
    c = c011.rgb;
    d = c111.rgb;
    w0 = 1.0 - f.y;
    w1 = f.y - f.z;
    w2 = f.z - f.x;
    w3 = f.x;
  } else {
    // y >= x >= z
    b = c010.rgb;
    c = c110.rgb;
    d = c111.rgb;
    w0 = 1.0 - f.y;
    w1 = f.y - f.x;
    w2 = f.x - f.z;
    w3 = f.z;
  }
  return a * w0 + b * w1 + c * w2 + d * w3;
}

@fragment
fn fragmentMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let texel = textureLoad(inputTexture, vec2i(position.xy), 0);
  let source = shaper(texel.rgb);
  let range = uniforms.gridMax.xyz - uniforms.gridMin.xyz;
  let t = select(
    vec3f(0.0),
    clamp((source - uniforms.gridMin.xyz) / range, vec3f(0.0), vec3f(1.0)),
    range != vec3f(0.0),
  );
  let size = u32(uniforms.gridMax.w);
  let coordinate = t * f32(size - 1u);
  let cell = min(vec3u(coordinate), vec3u(size - 2u));
  let f = coordinate - vec3f(cell);
  let looked = tetrahedral(cell, f);
  return vec4f(mix(texel.rgb, looked, uniforms.gridMin.w), 1.0);
}
`

export function lookShader(): string {
  return `${FULLSCREEN_VERTEX_WGSL}${LOOK_FRAGMENT_WGSL}`
}

export interface LookFormats {
  readonly input: GPUTextureFormat
  readonly output: GPUTextureFormat
}

function assertFormat(
  functionName: string,
  what: 'input' | 'output',
  format: GPUTextureFormat,
): void {
  if (!LOOK_FORMATS.includes(format)) {
    throw new Error(
      `${functionName}: the ${what} format is ${format}; the look pass reads and writes ` +
        `${LOOK_FORMATS.join(' or ')} textures`,
    )
  }
}

interface LookTextures {
  readonly lut: GPUTexture
  readonly lutView: GPUTextureView
  readonly shaper: GPUTexture | null
}

interface LoadedLook extends LookTextures {
  readonly shaperView: GPUTextureView
  readonly cube: ParsedCube
}

function createShaperTexture(device: GPUDevice, shaper: CubeLut1D): GPUTexture {
  const texture = device.createTexture({
    label: `look shaper ${shaper.size}`,
    size: { width: LOOK_SHAPER_SIZE, height: 1 },
    format: LUT_TEXTURE_FORMAT,
    usage: LOOK_TEXTURE_USAGE,
  })
  device.queue.writeTexture(
    { texture },
    encodeShaperTexture(shaper),
    { bytesPerRow: LOOK_SHAPER_SIZE * LUT_TEXTURE_BYTES_PER_TEXEL },
    { width: LOOK_SHAPER_SIZE, height: 1 },
  )
  return texture
}

function lookLayout(device: GPUDevice): GPUBindGroupLayout {
  return device.createBindGroupLayout({
    label: 'look',
    entries: [
      {
        binding: 0,
        visibility: GPUShaderStage.FRAGMENT,
        buffer: { type: 'uniform', hasDynamicOffset: true, minBindingSize: LOOK_UNIFORM_BYTES },
      },
      {
        binding: 1,
        visibility: GPUShaderStage.FRAGMENT,
        texture: { sampleType: 'unfilterable-float' },
      },
      {
        binding: 2,
        visibility: GPUShaderStage.FRAGMENT,
        texture: { sampleType: 'unfilterable-float', viewDimension: '3d' },
      },
      {
        binding: 3,
        visibility: GPUShaderStage.FRAGMENT,
        texture: { sampleType: 'unfilterable-float' },
      },
    ],
  })
}

function uploadLook(device: GPUDevice, table: CubeLut3D, shaper: CubeLut1D | null): LookTextures {
  const layout = createLutTextureLayout(table.size)
  const bytes = encodeLutTexture(table)
  const lut = device.createTexture(layout.descriptor)
  device.queue.writeTexture(
    { texture: lut },
    bytes,
    { bytesPerRow: layout.bytesPerRow, rowsPerImage: layout.rowsPerImage },
    { width: table.size, height: table.size, depthOrArrayLayers: table.size },
  )
  return {
    lut,
    lutView: lut.createView(),
    shaper: shaper === null ? null : createShaperTexture(device, shaper),
  }
}

function releaseLook(loaded: LookTextures): void {
  loaded.lut.destroy()
  loaded.shaper?.destroy()
}

function encodeLook(
  device: GPUDevice,
  pipeline: GPURenderPipeline,
  layout: GPUBindGroupLayout,
  loaded: LoadedLook,
  encoder: GPUCommandEncoder,
  input: GPUTextureView,
  output: GPUTextureView,
  look: LookId,
  intensity: number,
  size: { readonly width: number; readonly height: number },
  uploads: LookUploads | undefined,
): void {
  assertPassSize('LookPass.encode', size)
  const values = packLookUniforms(loaded.cube, intensity)
  const range = uploads?.upload(values) ?? ownUniform(device, look, values)
  const bindGroup = device.createBindGroup({
    label: 'look',
    layout,
    entries: [
      { binding: 0, resource: { buffer: range.buffer, offset: 0, size: range.size } },
      { binding: 1, resource: input },
      { binding: 2, resource: loaded.lutView },
      { binding: 3, resource: loaded.shaperView },
    ],
  })
  const pass = encoder.beginRenderPass({
    label: 'look',
    colorAttachments: [
      { view: output, loadOp: 'clear', storeOp: 'store', clearValue: { r: 0, g: 0, b: 0, a: 0 } },
    ],
  })
  pass.setPipeline(pipeline)
  pass.setBindGroup(0, bindGroup, [range.offset])
  pass.setViewport(0, 0, size.width, size.height, 0, 1)
  pass.draw(3)
  pass.end()
}

function ownUniform(device: GPUDevice, look: LookId, values: Float32Array) {
  const buffer = device.createBuffer({
    label: `look ${look} uniforms`,
    size: LOOK_UNIFORM_BYTES,
    usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  })
  device.queue.writeBuffer(buffer, 0, values)
  return { buffer, offset: 0, size: LOOK_UNIFORM_BYTES }
}

export async function createLookPass(device: GPUDevice, formats: LookFormats): Promise<LookStage> {
  assertFormat('createLookPass', 'input', formats.input)
  assertFormat('createLookPass', 'output', formats.output)
  const layout = lookLayout(device)
  const pipeline = await createPassPipeline(device, {
    label: 'look',
    code: lookShader(),
    layout,
    format: formats.output,
  })
  const identity = createShaperTexture(device, identityShaper())
  const identityView = identity.createView()
  const looks = new Map<LookId, LoadedLook>()

  return {
    setLook(look, cube) {
      const table = cube.lut3d
      if (table === null) {
        throw new Error(
          `setLook: "${look}" has no LUT_3D_SIZE, so the file holds a shaper and not a look`,
        )
      }
      const textures = uploadLook(device, table, cube.shaper)
      const previous = looks.get(look)
      if (previous !== undefined) releaseLook(previous)
      looks.set(look, {
        ...textures,
        shaperView: textures.shaper === null ? identityView : textures.shaper.createView(),
        cube,
      })
    },

    removeLook(look) {
      const loaded = looks.get(look)
      if (loaded === undefined) return
      releaseLook(loaded)
      looks.delete(look)
    },

    destroy() {
      for (const loaded of looks.values()) releaseLook(loaded)
      looks.clear()
      identity.destroy()
    },

    encode(encoder, input, output, look, intensity, size, uploads) {
      const loaded = looks.get(look)
      if (loaded === undefined) {
        throw new Error(
          `LookPass.encode: the look "${look}" is not loaded; call setLook with its parsed .cube first`,
        )
      }
      encodeLook(device, pipeline, layout, loaded, encoder, input, output, look, intensity, size, uploads)
    },
  }
}
