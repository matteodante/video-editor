export const UPSCALE_VARIANTS = ['liveAction', 'animation', 'threeD'] as const

export type UpscaleVariant = (typeof UPSCALE_VARIANTS)[number]

export const UPSCALE_FACTOR = 2
