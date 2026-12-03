import type { InterpolationFactor } from '@/_legacy/infrastructure/interpolation'

export type InterpolationStage = 'downloading-model' | 'preparing' | 'rendering'

export const INTERPOLATION_TMP_DIR = 'interpolation-tmp'

export const INTERPOLATED_MEDIA_TAG = 'interpolated'

export function interpolationTmpPath(jobId: string): string {
  return `${INTERPOLATION_TMP_DIR}/${jobId}.mp4`
}

export interface InterpolationResult {
  factor: InterpolationFactor
  width: number
  height: number
  sourceWidth: number
  sourceHeight: number
  sourceFps: number
  outputFps: number
  codec: string
  frameCount: number
}

export function interpolatedFileName(sourceFileName: string, outputFps: number): string {
  const dot = sourceFileName.lastIndexOf('.')
  const base = dot > 0 ? sourceFileName.slice(0, dot) : sourceFileName
  const rounded = Math.round(outputFps * 100) / 100
  return `${base} (${rounded}fps).mp4`
}
