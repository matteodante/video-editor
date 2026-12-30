import { useTranslation } from 'react-i18next'
import { memo, useEffect, useMemo, type PointerEvent } from 'react'
import { getSpatialPointEffectConfig } from '@/infrastructure/gpu-effects/spatial-point-editor'
import type { ItemEffect } from '@/types/effects'
import type { TimelineItem } from '@/types/timeline'
import { useSelectionStore } from '@/shared/state/selection'
import { useEffectHandle } from '../hooks/use-effect-handle'
import {
  applyKeyedAndStored,
  setItemEffects,
  useItemsStore,
} from '../deps/timeline-store'
import { useGizmoStore } from '../stores/gizmo-store'
import { useSpatialEffectEditorStore } from '../stores/spatial-effect-editor-store'
import type { CoordinateParams, Point } from '../types/gizmo'
import { screenToCanvas } from '../utils/coordinate-transform'
import { planEffectGizmoCommit } from '../utils/effect-gizmo-keyframes'
import { canvasPointToSpatialEffectUv } from '../utils/spatial-effect-coordinates'
import { buildSpatialPointEffects } from './spatial-effect-point-overlay-utils'

interface SpatialEffectPointOverlayContainerProps {
  containerRect: DOMRect | null
  playerSize: { width: number; height: number }
  projectSize: { width: number; height: number }
  zoom: number
}

interface SpatialEffectPointOverlayProps {
  coordParams: CoordinateParams
  playerSize: { width: number; height: number }
  item: TimelineItem
  effect: ItemEffect
  xParam: string
  yParam: string
}

function findSpatialEffect(item: TimelineItem, effectId: string): ItemEffect | null {
  const effect = (item.effects ?? []).find((entry) => entry.id === effectId)
  if (!effect?.enabled || effect.effect.type !== 'gpu-effect') return null
  return getSpatialPointEffectConfig(effect.effect.gpuEffectType) ? effect : null
}

function readPoint(effect: ItemEffect, xParam: string, yParam: string): Point | null {
  if (effect.effect.type !== 'gpu-effect') return null
  const x = effect.effect.params[xParam]
  const y = effect.effect.params[yParam]
  return {
    x: typeof x === 'number' ? x : 0.5,
    y: typeof y === 'number' ? y : 0.5,
  }
}

function pointerToCanvasUv(
  event: Pick<PointerEvent<HTMLElement>, 'clientX' | 'clientY'>,
  coordParams: CoordinateParams,
): Point {
  const projectPoint = screenToCanvas(event.clientX, event.clientY, coordParams)
  return canvasPointToSpatialEffectUv(projectPoint, coordParams.projectSize)
}

export const SpatialEffectPointOverlayContainer = memo(function SpatialEffectPointOverlayContainer({
  containerRect,
  playerSize,
  projectSize,
  zoom,
}: SpatialEffectPointOverlayContainerProps) {
  const selected = useSelectionStore(s => s.selectedItemIds)
  const items = useItemsStore((s) => s.items)
  const isEditing = useSpatialEffectEditorStore((s) => s.isEditing)
  const editingItemId = useSpatialEffectEditorStore((s) => s.editingItemId)
  const editingEffectId = useSpatialEffectEditorStore((s) => s.editingEffectId)
  const stopEditing = useSpatialEffectEditorStore((s) => s.stopEditing)
  const clearPreviewForItems = useGizmoStore((s) => s.clearPreviewForItems)

  const editingItem = useMemo(() => {
    if (!isEditing || !editingItemId || !selected.includes(editingItemId)) return null
    return items.find((item) => item.id === editingItemId) ?? null
  }, [editingItemId, isEditing, items, selected])
  const effect =
    editingItem && editingEffectId ? findSpatialEffect(editingItem, editingEffectId) : null
  const config =
    effect?.effect.type === 'gpu-effect'
      ? getSpatialPointEffectConfig(effect.effect.gpuEffectType)
      : null
  const coordParams = useMemo((): CoordinateParams | null => {
    if (!containerRect) return null
    return { containerRect, playerSize, projectSize, zoom }
  }, [containerRect, playerSize, projectSize, zoom])

  useEffect(() => {
    if (!isEditing || (editingItem && effect && config)) return
    if (editingItemId) clearPreviewForItems([editingItemId])
    stopEditing()
  }, [clearPreviewForItems, config, editingItem, editingItemId, effect, isEditing, stopEditing])

  useEffect(() => {
    if (!isEditing) return
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      if (editingItemId) clearPreviewForItems([editingItemId])
      stopEditing()
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [clearPreviewForItems, editingItemId, isEditing, stopEditing])

  if (!coordParams || !editingItem || !effect || !config) return null

  return (
    <SpatialEffectPointOverlay
      coordParams={coordParams}
      playerSize={playerSize}
      item={editingItem}
      effect={effect}
      xParam={config.xParam}
      yParam={config.yParam}
    />
  )
})

const SpatialEffectPointOverlay = memo(function SpatialEffectPointOverlay({
  coordParams,
  playerSize,
  item,
  effect,
  xParam,
  yParam,
}: SpatialEffectPointOverlayProps) {
  const { t } = useTranslation()
  const { drag, stack, display, keys, frame, clear, set, cancelPointer } = useEffectHandle<{
    pointerId: number
    start: Point
    origin: Point
  }>(item, effect)
  const point = readPoint(display, xParam, yParam)

  function handlePointerDown(event: PointerEvent<HTMLButtonElement>) {
    if (!point || drag.current || event.button !== 0) return
    event.preventDefault()
    event.stopPropagation()
    drag.current = { pointerId: event.pointerId, start: pointerToCanvasUv(event, coordParams), origin: point }
    event.currentTarget.setPointerCapture(event.pointerId)
  }

  function move(event: PointerEvent<HTMLButtonElement>, finish: boolean) {
    const state = drag.current
    if (!state || state.pointerId !== event.pointerId) return
    event.preventDefault()
    event.stopPropagation()
    const uv = pointerToCanvasUv(event, coordParams)
    const next = {
      x: Math.max(0, Math.min(1, state.origin.x + (uv.x - state.start.x))),
      y: Math.max(0, Math.min(1, state.origin.y + (uv.y - state.start.y))),
    }
    if (!finish) {
      set({ [item.id]: buildSpatialPointEffects(stack, effect.id, xParam, yParam, next) })
      return
    }
    drag.current = null
    const changes: Record<string, number> = {}
    if (Math.abs(next.x - state.origin.x) > 1e-6) changes[xParam] = next.x
    if (Math.abs(next.y - state.origin.y) > 1e-6) changes[yParam] = next.y
    const plan = planEffectGizmoCommit(item, effect, keys, frame, changes)
    const stored = Object.keys(plan.baseParamUpdates)
    const storeBase = () => setItemEffects([{
      itemId: item.id,
      effects: buildSpatialPointEffects(item.effects ?? [], effect.id, xParam, yParam, next, stored),
    }])
    if (stored.length || plan.autoKeyframeOperations.length) {
      applyKeyedAndStored(plan.autoKeyframeOperations, stored.length ? storeBase : null)
    }
    clear([item.id])
  }

  if (!point) return null

  return (
    <div
      className="pointer-events-auto absolute z-50"
      data-testid="spatial-effect-point-overlay"
      onClick={(event) => event.stopPropagation()}
      onPointerDown={(event) => event.stopPropagation()}
      onContextMenu={(event) => {
        event.preventDefault()
        event.stopPropagation()
      }}
      style={{ left: 0, top: 0, width: playerSize.width, height: playerSize.height }}
    >
      <button
        type="button"
        aria-label={t('effects.powerWindow.moveCenter')}
        title={t('effects.powerWindow.moveCenter')}
        className="pointer-events-auto absolute touch-none h-6 w-6 -translate-x-1/2 -translate-y-1/2 cursor-move rounded-full border border-white bg-black/45 shadow-[0_0_0_1px_rgba(0,0,0,0.65)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white"
        style={{ left: `${point.x * 100}%`, top: `${point.y * 100}%` }}
        onPointerDown={handlePointerDown}
        onPointerMove={event => move(event, false)}
        onPointerUp={event => move(event, true)}
        onPointerCancel={cancelPointer}
        onLostPointerCapture={cancelPointer}
      >
        <span className="pointer-events-none absolute left-1/2 top-1 h-4 -translate-x-1/2 border-l border-white" />
        <span className="pointer-events-none absolute left-1 top-1/2 w-4 -translate-y-1/2 border-t border-white" />
        <span className="pointer-events-none absolute left-1/2 top-1/2 h-1.5 w-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-white" />
      </button>
    </div>
  )
})
