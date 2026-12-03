import type { UpscaleVariant } from '@/_legacy/infrastructure/upscale'

export type UpscaleStage = 'preparing' | 'rendering'

export const UPSCALE_TMP_DIR = 'upscale-tmp'

export const UPSCALED_MEDIA_TAG = 'upscaled'

export function upscaleTmpPath(jobId: string): string {
  return `${UPSCALE_TMP_DIR}/${jobId}.mp4`
}

export interface UpscaleResult {
  variant: UpscaleVariant
  width: number
  height: number
  sourceWidth: number
  sourceHeight: number
  fps: number
  codec: string
  frameCount: number
}

export function upscaledFileName(sourceFileName: string, width: number, height: number): string {
  const dot = sourceFileName.lastIndexOf('.')
  const base = dot > 0 ? sourceFileName.slice(0, dot) : sourceFileName
  return `${base} (${width}x${height}).mp4`
}
