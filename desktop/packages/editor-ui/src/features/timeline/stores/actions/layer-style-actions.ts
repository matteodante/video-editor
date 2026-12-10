import type { CompositionItem, TimelineItem } from '@/types/timeline'
import {
  applyLayerStyleUpdate,
  buildLayerStyleAnimatableProperty,
  createLayerStyle,
  layerStyleNumberParams,
  nextLayerStyleId,
  type LayerStyle,
  type LayerStyleKind,
  type LayerStyleUpdate,
} from '@/types/layer-style'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { execute } from './shared'

function findItem(itemId: string): TimelineItem | undefined {
  return useItemsStore.getState().itemById[itemId]
}

function writeLayerStyles(itemId: string, styles: LayerStyle[]): void {
  useItemsStore
    .getState()
    ._updateItem(itemId, { layerStyles: styles.length > 0 ? styles : undefined })
  useTimelineSettingsStore.getState().markDirty()
}

/** Append a style of `kind` at Rust's defaults; at most one style per kind. Returns its id. */
export function addLayerStyle(itemId: string, kind: LayerStyleKind): string | null {
  const styles = findItem(itemId)?.layerStyles ?? []
  if (!findItem(itemId) || styles.some((style) => style.kind === kind)) return null
  const id = nextLayerStyleId(kind, styles)
  execute('ADD_LAYER_STYLE', () => writeLayerStyles(itemId, [...styles, createLayerStyle(id, kind)]), {
    itemId,
    kind,
  })
  return id
}

export function updateLayerStyle(itemId: string, styleId: string, update: LayerStyleUpdate): void {
  const styles = findItem(itemId)?.layerStyles
  if (!styles?.some((style) => style.id === styleId)) return
  execute(
    'UPDATE_LAYER_STYLE',
    () =>
      writeLayerStyles(
        itemId,
        styles.map((style) => (style.id === styleId ? applyLayerStyleUpdate(style, update) : style)),
      ),
    { itemId, styleId },
  )
}

/** Remove a style together with its keyframe lanes, as one undo step. */
export function removeLayerStyle(itemId: string, styleId: string): void {
  const styles = findItem(itemId)?.layerStyles
  const removed = styles?.find((style) => style.id === styleId)
  if (!styles || !removed) return
  execute(
    'REMOVE_LAYER_STYLE',
    () => {
      writeLayerStyles(
        itemId,
        styles.filter((style) => style.id !== styleId),
      )
      const keyframes = useKeyframesStore.getState()
      for (const param of layerStyleNumberParams(removed.kind)) {
        keyframes._removeKeyframesForProperty(
          itemId,
          buildLayerStyleAnimatableProperty(removed.kind, styleId, param),
        )
      }
    },
    { itemId, styleId },
  )
}

/**
 * Turn time remap on with `seconds` (nested composition time), edit it, or turn it off with
 * `null`, which also drops the `timeRemap` keyframe lane in the same undo step.
 */
export function setTimeRemap(itemId: string, seconds: number | null): void {
  const item = findItem(itemId)
  if (item?.type !== 'composition') return
  if (seconds !== null && !Number.isFinite(seconds)) return
  execute(
    'SET_TIME_REMAP',
    () => {
      const update: Partial<CompositionItem> = {
        timeRemap: seconds === null ? undefined : Math.max(0, seconds),
      }
      useItemsStore.getState()._updateItem(itemId, update)
      if (seconds === null) {
        useKeyframesStore.getState()._removeKeyframesForProperty(itemId, 'timeRemap')
      }
      useTimelineSettingsStore.getState().markDirty()
    },
    { itemId, enabled: seconds !== null },
  )
}
