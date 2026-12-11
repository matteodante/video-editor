import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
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
import { useCompositionNavigationStore } from '../composition-navigation-store'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useSessionStore } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { execute, getLogger } from './shared'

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

export type SetTimeRemapInput =
  | number
  | null
  | {
      enabled: boolean
      seconds?: number
      frame?: number
    }

/**
 * Turn time remap on (at the engine's natural nested composition time at `frame`, or at an
 * explicit `seconds` value), edit it, or turn it off with `null` / `{ enabled: false }`, which
 * also drops the `timeRemap` keyframe lane in the same undo step.
 */
export function setTimeRemap(itemId: string, value: SetTimeRemapInput): void {
  const item = findItem(itemId)
  if (item?.type !== 'composition') return
  const opts =
    typeof value === 'object' && value !== null
      ? value
      : value === null
        ? { enabled: false }
        : { enabled: true, seconds: value }
  if (opts.seconds !== undefined && !Number.isFinite(opts.seconds)) return
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  const command: EditorCommand = {
    op: 'setTimeRemap',
    composition_id: compositionId,
    item_id: itemId,
    enabled: opts.enabled,
    ...(opts.seconds !== undefined ? { seconds: opts.seconds } : {}),
    ...(opts.frame !== undefined ? { frame: Math.trunc(opts.frame) } : {}),
  }
  void useSessionStore
    .getState()
    .dispatchCommand(command, {
      type: 'SET_TIME_REMAP',
      payload: { itemId, enabled: opts.enabled },
    })
    .then((delta) => {
      if (delta) useTimelineSettingsStore.getState().markDirty()
    })
    .catch((error) => {
      getLogger().warn('setTimeRemap failed', error)
    })
}
