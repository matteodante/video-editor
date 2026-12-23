import type { CubeEntryOrder } from '@/studio/color/cube'

export const DEFAULT_LOOK_INTENSITY = 1

export interface ClipLook {
  readonly id: string
  readonly intensity: number
  /** The text of the `.cube` file. The engine draws the look from it: the id alone changes nothing. */
  readonly cube?: string
  readonly blueFastest?: boolean
}

export interface LookEntry {
  readonly id: string
  readonly name: string
  readonly fileName: string
  readonly filePath: string
  readonly size: number
  readonly hasShaper: boolean
  readonly entryOrder: CubeEntryOrder
  readonly hash: string
  readonly addedAt: number
}

export interface LooksIndexFile {
  readonly version: 1
  readonly looks: readonly LookEntry[]
}

function clampLookIntensity(value: number | undefined): number {
  if (value === undefined || !Number.isFinite(value)) return DEFAULT_LOOK_INTENSITY
  return Math.min(1, Math.max(0, value))
}

export function lookIntensityPercent(look: ClipLook | undefined): number {
  return Math.round(clampLookIntensity(look?.intensity) * 100)
}
