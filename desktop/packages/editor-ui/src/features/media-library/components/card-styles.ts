import type { CSSProperties } from 'react'

export const CARD_GRID_BASE =
  'group relative panel-bg border-2 rounded-lg overflow-hidden transition-colors aspect-square flex flex-col'

export const CARD_LIST_BASE =
  'group panel-bg border rounded overflow-hidden transition-colors flex items-center gap-2 px-2 py-1'

export const CARD_PERF_STYLE = {
  contain: 'layout style paint',
  contentVisibility: 'auto',
} as const

export function getSkimIndicatorStyle(progress: number): CSSProperties {
  if (progress >= 0.999) {
    return { right: 0 }
  }

  return {
    left: `${progress * 100}%`,
  }
}
