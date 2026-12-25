import { useCompositionsStore } from '../compositions-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { parseHexRgbForSession, submitTyped } from './shared'

export interface CompositionCanvasSettingsUpdate {
  width?: number
  height?: number
  fps?: number
  backgroundColor?: string
}

function normalizeDimension(value: number, max: number): number | undefined {
  if (!Number.isFinite(value)) return undefined
  return Math.max(1, Math.min(max, Math.round(value)))
}

function normalizeFps(value: number): number | undefined {
  if (!Number.isFinite(value) || value <= 0) return undefined
  return Math.max(1, Math.min(240, value))
}

export function setCompositionCanvasSettings(
  compositionId: string,
  updates: CompositionCanvasSettingsUpdate,
): void {
  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (!composition) return

  const next: CompositionCanvasSettingsUpdate = {}
  if (updates.width !== undefined) {
    const width = normalizeDimension(updates.width, 7680)
    if (width !== undefined && width !== composition.width) next.width = width
  }
  if (updates.height !== undefined) {
    const height = normalizeDimension(updates.height, 4320)
    if (height !== undefined && height !== composition.height) next.height = height
  }
  if (updates.fps !== undefined) {
    const fps = normalizeFps(updates.fps)
    if (fps !== undefined && Math.abs(fps - composition.fps) > 1e-6) next.fps = fps
  }
  if (
    updates.backgroundColor !== undefined &&
    updates.backgroundColor !== composition.backgroundColor
  ) {
    next.backgroundColor = updates.backgroundColor
  }

  if (Object.keys(next).length === 0) return

  const bgRgb =
    next.backgroundColor !== undefined
      ? parseHexRgbForSession(next.backgroundColor) ?? null
      : undefined

  submitTyped(
    'SET_COMPOSITION_CANVAS_SETTINGS',
    {
      op: 'updateComposition',
      id: compositionId,
      composition_id: getActiveSessionCompositionId(),
      ...(next.fps !== undefined ? { fps: next.fps } : {}),
      ...(next.width !== undefined ? { width: next.width } : {}),
      ...(next.height !== undefined ? { height: next.height } : {}),
      ...(bgRgb !== undefined ? { background: bgRgb } : {}),
    },
    {
      payload: { compositionId, ...updates },
      ...(next.fps === undefined
        ? {
            optimisticApply: () => {
              useCompositionsStore.getState().updateComposition(compositionId, next)
              useTimelineSettingsStore.getState().markDirty()
            },
          }
        : {}),
    },
  )
}
