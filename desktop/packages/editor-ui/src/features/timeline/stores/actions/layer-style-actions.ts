import type { EditorCommand } from '@editor/host-bridge'
import type { AnimatableProperty } from '@/types/keyframe'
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
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import {
  buildSetItemKeyframesCommands,
  getLogger,
  serializeItemPatchesForSession,
  submitTyped,
} from './shared'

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
  const item = findItem(itemId)
  const styles = item?.layerStyles ?? []
  if (!item || styles.some((style) => style.kind === kind)) return null
  const id = nextLayerStyleId(kind, styles)
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  submitTyped(
    'ADD_LAYER_STYLE',
    {
      op: 'addLayerStyle',
      composition_id: compositionId,
      item_id: itemId,
      style_id: id,
      kind,
    },
    {
      payload: { itemId, kind },
      optimisticApply: () => writeLayerStyles(itemId, [...styles, createLayerStyle(id, kind)]),
    },
  )
  return id
}

export function updateLayerStyle(itemId: string, styleId: string, update: LayerStyleUpdate): void {
  const item = findItem(itemId)
  const styles = item?.layerStyles
  if (!item || !styles?.some((style) => style.id === styleId)) return
  const nextStyles = styles.map((style) =>
    style.id === styleId ? applyLayerStyleUpdate(style, update) : style,
  )
  if (JSON.stringify(nextStyles) === JSON.stringify(styles)) return
  submitTyped(
    'UPDATE_LAYER_STYLE',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession([
        {
          id: itemId,
          layerStyles: nextStyles.length > 0 ? nextStyles : null,
        },
      ]),
      repair_transitions: false,
    },
    {
      payload: { itemId, styleId },
      optimisticApply: () => writeLayerStyles(itemId, nextStyles),
    },
  )
}

/** Remove a style together with its keyframe lanes, as one undo step. */
export function removeLayerStyle(itemId: string, styleId: string): void {
  const item = findItem(itemId)
  const styles = item?.layerStyles
  const removed = styles?.find((style) => style.id === styleId)
  if (!item || !styles || !removed) return

  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  const compId = getActiveSessionCompositionId()
  const keyframesBefore = useKeyframesStore.getState().keyframesByItemId[itemId]
  const styleProps = new Set<AnimatableProperty>(
    layerStyleNumberParams(removed.kind).map((param) =>
      buildLayerStyleAnimatableProperty(removed.kind, styleId, param),
    ),
  )
  const hadStyleKeyframes = Boolean(
    keyframesBefore?.properties.some((entry) => styleProps.has(entry.property)),
  )

  writeLayerStyles(
    itemId,
    styles.filter((style) => style.id !== styleId),
  )
  if (hadStyleKeyframes) {
    const keyframes = useKeyframesStore.getState()
    for (const prop of styleProps) {
      keyframes._removeKeyframesForProperty(itemId, prop)
    }
  }

  const commands: EditorCommand[] = [
    {
      op: 'removeLayerStyle',
      composition_id: compositionId,
      item_id: itemId,
      style_id: styleId,
    },
  ]
  if (hadStyleKeyframes) {
    commands.push(...buildSetItemKeyframesCommands([itemId], compId))
  }

  submitTyped('REMOVE_LAYER_STYLE', commands, {
    payload: { itemId, styleId },
    optimisticApply: () => {
      useTimelineSettingsStore.getState().markDirty()
    },
  })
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
