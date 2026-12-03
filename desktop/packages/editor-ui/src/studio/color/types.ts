export type ColorProfileId = 'dlog-m' | 'dlog' | 'none'

export type Rgb = readonly [number, number, number]

export interface InputColorPass {
  encode(
    encoder: GPUCommandEncoder,
    input: GPUTextureView,
    output: GPUTextureView,
    profile: ColorProfileId,
    size: { readonly width: number; readonly height: number },
  ): void
}
