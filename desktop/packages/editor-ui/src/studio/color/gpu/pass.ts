export const FULLSCREEN_VERTEX_WGSL = `
struct VertexOut {
  @builtin(position) position: vec4f,
}

@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> VertexOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  var out: VertexOut;
  out.position = vec4f(corners[index], 0.0, 1.0);
  return out;
}
`

export interface PassPipelineOptions {
  readonly label: string
  readonly code: string
  readonly layout: GPUBindGroupLayout
  readonly format: GPUTextureFormat
}

export async function createPassPipeline(
  device: GPUDevice,
  options: PassPipelineOptions,
): Promise<GPURenderPipeline> {
  const module = device.createShaderModule({ label: options.label, code: options.code })
  const compilation = await module.getCompilationInfo()
  const errors = compilation.messages.filter((message) => message.type === 'error')
  if (errors.length > 0) {
    throw new Error(
      `the ${options.label} shader does not compile:\n${errors
        .map((message) => `${message.lineNum}:${message.linePos} ${message.message}`)
        .join('\n')}`,
    )
  }
  return device.createRenderPipelineAsync({
    label: options.label,
    layout: device.createPipelineLayout({
      label: options.label,
      bindGroupLayouts: [options.layout],
    }),
    vertex: { module, entryPoint: 'vertexMain' },
    fragment: { module, entryPoint: 'fragmentMain', targets: [{ format: options.format }] },
    primitive: { topology: 'triangle-list' },
  })
}

export function assertPassSize(
  functionName: string,
  size: { readonly width: number; readonly height: number },
): void {
  if (
    !Number.isInteger(size.width) ||
    size.width < 1 ||
    !Number.isInteger(size.height) ||
    size.height < 1
  ) {
    throw new RangeError(
      `${functionName}: the size must be positive whole pixels, got ${size.width}x${size.height}`,
    )
  }
}
