import type { DuplicateItemSpecCommand, EditorCommand } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type {
  DirectPropertyLink,
  EasingConfig,
  ItemKeyframes,
  Keyframe,
  PropertyKeyframes,
  StoredPropertyExpression,
  VectorKeyframe,
  VectorPropertyKeyframes,
} from '@/types/keyframe'
import type { Transition } from '@/types/transition'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { emitUiSound } from '@/shared/ui/ui-sound'
import { useClipboardStore, type ItemsClipboard } from '@/shared/state/clipboard'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { serializeTracksForSession, submitTyped } from './shared'
import { isCompositionWrapperItem, wouldCreateCompositionCycle } from '../../utils/composition-graph'
import { getActiveCompositionId } from '../composition-navigation-active'
import { useCompositionsStore } from '../compositions-store'
import { normalizeFrameFields, roundFrame } from '../items-store-normalize'
import { commitTimelineItems } from './item-mutation-actions'

function copyInternalTransitionsForDuplicatedItems(
  itemIds: string[],
  newItems: TimelineItem[],
): void {
  if (newItems.length === 0) return

  const duplicatedItemByOriginalId = new Map<string, TimelineItem>()
  for (let index = 0; index < itemIds.length; index += 1) {
    const newItem = newItems[index]
    if (newItem) {
      duplicatedItemByOriginalId.set(itemIds[index]!, newItem)
    }
  }

  const copiedTransitions: Transition[] = []
  for (const transition of useTransitionsStore.getState().transitions) {
    const leftClip = duplicatedItemByOriginalId.get(transition.leftClipId)
    const rightClip = duplicatedItemByOriginalId.get(transition.rightClipId)
    if (!leftClip || !rightClip || leftClip.trackId !== rightClip.trackId) {
      continue
    }

    copiedTransitions.push({
      ...transition,
      id: crypto.randomUUID(),
      leftClipId: leftClip.id,
      rightClipId: rightClip.id,
      trackId: leftClip.trackId,
    })
  }

  if (copiedTransitions.length > 0) {
    useTransitionsStore
      .getState()
      .setTransitions([...useTransitionsStore.getState().transitions, ...copiedTransitions])
  }
}

function cloneEasingConfig(config: EasingConfig | undefined): EasingConfig | undefined {
  if (!config) return undefined
  return {
    ...config,
    ...(config.bezier && { bezier: { ...config.bezier } }),
    ...(config.spring && { spring: { ...config.spring } }),
  }
}

function cloneScalarKeyframe(keyframe: Keyframe): Keyframe {
  return {
    ...keyframe,
    id: crypto.randomUUID(),
    easingConfig: cloneEasingConfig(keyframe.easingConfig),
  }
}

function cloneVectorKeyframeForDuplicate(keyframe: VectorKeyframe): VectorKeyframe {
  return {
    ...keyframe,
    id: crypto.randomUUID(),
    value: { ...keyframe.value },
    easingConfig: cloneEasingConfig(keyframe.easingConfig),
    temporalEase: keyframe.temporalEase
      ? {
          ...(keyframe.temporalEase.in && { in: { ...keyframe.temporalEase.in } }),
          ...(keyframe.temporalEase.out && { out: { ...keyframe.temporalEase.out } }),
        }
      : undefined,
    spatial: keyframe.spatial
      ? {
          ...keyframe.spatial,
          inTangent: { ...keyframe.spatial.inTangent },
          outTangent: { ...keyframe.spatial.outTangent },
        }
      : undefined,
  }
}

function clonePropertyKeyframes(property: PropertyKeyframes): PropertyKeyframes {
  return { property: property.property, keyframes: property.keyframes.map(cloneScalarKeyframe) }
}

function cloneVectorPropertyKeyframes(property: VectorPropertyKeyframes): VectorPropertyKeyframes {
  return {
    property: property.property,
    keyframes: property.keyframes.map(cloneVectorKeyframeForDuplicate),
  }
}

function remapDirectPropertyLink(
  link: DirectPropertyLink,
  duplicatedItemIdMap: Map<string, string>,
): DirectPropertyLink {
  return {
    ...link,
    sourceItemId: duplicatedItemIdMap.get(link.sourceItemId) ?? link.sourceItemId,
  }
}

function cloneStoredExpression(
  expression: StoredPropertyExpression,
  duplicatedItemIdMap: Map<string, string>,
): StoredPropertyExpression {
  return expression.type === 'link'
    ? remapDirectPropertyLink(expression, duplicatedItemIdMap)
    : { ...expression }
}

function cloneSeparatedVectorProperties(source: ItemKeyframes, clone: ItemKeyframes): void {
  if (!source.separatedVectorProperties?.length) return
  clone.separatedVectorProperties = [...source.separatedVectorProperties]
}

function cloneItemKeyframes(
  source: ItemKeyframes,
  itemId: string,
  duplicatedItemIdMap: Map<string, string>,
): ItemKeyframes {
  const clone: ItemKeyframes = {
    itemId,
    properties: source.properties.map(clonePropertyKeyframes),
  }
  if (source.animationVersion) clone.animationVersion = source.animationVersion
  if (source.expressions?.length) {
    clone.expressions = source.expressions.map((expression) =>
      cloneStoredExpression(expression, duplicatedItemIdMap),
    )
  }
  if (source.propertyLinks?.length) {
    clone.propertyLinks = source.propertyLinks.map((link) =>
      remapDirectPropertyLink(link, duplicatedItemIdMap),
    )
  }
  if (source.vectorProperties?.length) {
    clone.vectorProperties = source.vectorProperties.map(cloneVectorPropertyKeyframes)
  }
  if (source.controls?.length) {
    clone.controls = source.controls.map((control) =>
      control.kind === 'layer'
        ? { ...control, value: duplicatedItemIdMap.get(control.value) ?? control.value }
        : { ...control },
    )
  }
  cloneSeparatedVectorProperties(source, clone)
  return clone
}

const pendingCutPastes = new WeakSet<ItemsClipboard>()

// Resolve references after filtering composition cycles and choosing paste positions.
// The original layer may have been cut or edited since the clipboard was populated.
export function pasteTimelineItems(
  sources: TimelineItem[],
  clipboard: ItemsClipboard,
  tracks?: TimelineTrack[],
  onPasted?: (items: TimelineItem[]) => void,
): TimelineItem[] {
  if (pendingCutPastes.has(clipboard)) return []
  const idMap = new Map<string, string>(sources.map((item) => [item.id, crypto.randomUUID()]))
  const items = sources.map((source) => {
    const id = idMap.get(source.id)!
    const item = { ...source, id, originId: id }
    if (item.transformParent?.parentItemId) {
      const parentItemId = idMap.get(item.transformParent.parentItemId)
      if (parentItemId) item.transformParent = { ...item.transformParent, parentItemId }
    }
    if ('trackMatte' in item && item.trackMatte) {
      const layerId = idMap.get(item.trackMatte.layerId)
      if (layerId) item.trackMatte = { ...item.trackMatte, layerId }
    }
    if (item.type === 'text' && item.captionSource) {
      const clipId = idMap.get(item.captionSource.clipId)
      if (clipId) item.captionSource = { ...item.captionSource, clipId }
    }
    return item
  })
  const insertedKeyframes = clipboard.keyframes.flatMap((animation) => {
    const id = idMap.get(animation.itemId)
    return id ? [cloneItemKeyframes(animation, id, idMap)] : []
  })
  const consumeCut = clipboard.copyType === 'cut' && sources.length === clipboard.items.length
  if (consumeCut) pendingCutPastes.add(clipboard)
  commitTimelineItems({
    items, tracks, insertedKeyframes,
    afterCommitUi: () => {
      const state = useClipboardStore.getState()
      if (consumeCut && state.itemsClipboard === clipboard) state.clearItemsClipboard()
      onPasted?.(items)
    },
  })
  if (consumeCut) void useSessionStore.getState().flush().then(() => pendingCutPastes.delete(clipboard))
  return items
}

function copyKeyframesForDuplicatedItems(itemIds: string[], newItems: TimelineItem[]): void {
  if (newItems.length === 0) return

  const keyframesState = useKeyframesStore.getState()
  const duplicatedItemIdMap = new Map(
    itemIds.flatMap((itemId, index) => {
      const newItem = newItems[index]
      return newItem ? [[itemId, newItem.id] as const] : []
    }),
  )
  const copiedKeyframes = itemIds.flatMap((itemId, index) => {
    const newItem = newItems[index]
    const source = keyframesState.keyframesByItemId[itemId]
    if (!newItem || !source) return []
    return [cloneItemKeyframes(source, newItem.id, duplicatedItemIdMap)]
  })

  if (copiedKeyframes.length > 0) {
    keyframesState.setKeyframes([...keyframesState.keyframes, ...copiedKeyframes])
  }
}

function planDuplicateItems(
  itemIds: string[],
  positions: Array<{ from: number; trackId: string }>,
): {
  sourceIds: string[]
  newItems: TimelineItem[]
  copies: DuplicateItemSpecCommand[]
} {
  const itemsState = useItemsStore.getState()
  const activeCompositionId = getActiveCompositionId()
  const compositionById = useCompositionsStore.getState().compositionById
  const linkedGroupMap = new Map<string, string>()
  const duplicatedItemIdByOriginalId = new Map<string, string>()
  const sourceIds: string[] = []
  const rawNewItems: TimelineItem[] = []
  const copies: DuplicateItemSpecCommand[] = []

  for (let i = 0; i < itemIds.length; i += 1) {
    const original = itemsState.itemById[itemIds[i]!]
    const position = positions[i]
    if (!original || !position) continue
    if (
      activeCompositionId !== null &&
      isCompositionWrapperItem(original) &&
      wouldCreateCompositionCycle({
        parentCompositionId: activeCompositionId,
        insertedCompositionId: original.compositionId,
        compositionById,
      })
    ) {
      continue
    }

    const newId = crypto.randomUUID()
    const newOriginId = crypto.randomUUID()
    const newFrom = Math.max(0, roundFrame(position.from))
    const newLinkedGroupId = original.linkedGroupId
      ? (linkedGroupMap.get(original.linkedGroupId) ??
        linkedGroupMap
          .set(original.linkedGroupId, crypto.randomUUID())
          .get(original.linkedGroupId))
      : undefined

    const duplicate = normalizeFrameFields({
      ...original,
      id: newId,
      from: newFrom,
      trackId: position.trackId,
      originId: newOriginId,
      linkedGroupId: newLinkedGroupId,
    } as TimelineItem)

    sourceIds.push(original.id)
    rawNewItems.push(duplicate)
    duplicatedItemIdByOriginalId.set(original.id, newId)
    copies.push({
      source_id: original.id,
      new_id: newId,
      new_from: newFrom,
      new_track_id: position.trackId,
      ...(newLinkedGroupId !== undefined ? { new_linked_group_id: newLinkedGroupId } : {}),
      new_origin_id: newOriginId,
    })
  }

  const newItems = rawNewItems.map((item) => {
    const originalParentId = item.transformParent?.parentItemId
    const duplicatedParentId = originalParentId
      ? duplicatedItemIdByOriginalId.get(originalParentId)
      : undefined
    return duplicatedParentId
      ? ({
          ...item,
          transformParent: { ...item.transformParent, parentItemId: duplicatedParentId },
        } as TimelineItem)
      : item
  })

  return { sourceIds, newItems, copies }
}

export function duplicateItems(
  itemIds: string[],
  positions: Array<{ from: number; trackId: string }>,
): TimelineItem[] {
  const { sourceIds, newItems, copies } = planDuplicateItems(itemIds, positions)
  if (copies.length === 0) return []

  const result = submitTyped(
    'DUPLICATE_ITEMS',
    {
      op: 'duplicateItems',
      composition_id: getActiveSessionCompositionId(),
      copies,
      copy_transitions: true,
      copy_keyframes: true,
    },
    {
      payload: { itemIds: sourceIds, count: copies.length },
      optimisticApply: () => {
        useItemsStore.getState()._addItems(newItems)
        copyInternalTransitionsForDuplicatedItems(sourceIds, newItems)
        copyKeyframesForDuplicatedItems(sourceIds, newItems)
        useTimelineSettingsStore.getState().markDirty()
        return newItems
      },
    },
  )
  emitUiSound('confirm')
  return result
}

export function duplicateItemsWithTrackChanges(
  tracks: TimelineTrack[],
  itemIds: string[],
  positions: Array<{ from: number; trackId: string }>,
): TimelineItem[] {
  const { sourceIds, newItems, copies } = planDuplicateItems(itemIds, positions)
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(tracks),
      prune_orphans: false,
    },
  ]
  if (copies.length > 0) {
    commands.push({
      op: 'duplicateItems',
      composition_id: compId,
      copies,
      copy_transitions: true,
      copy_keyframes: true,
    })
  }

  return submitTyped('DUPLICATE_ITEMS_WITH_TRACKS', commands, {
    payload: { itemIds: sourceIds, count: copies.length, trackCount: tracks.length },
    optimisticApply: () => {
      useItemsStore.getState().setTracks(tracks)
      if (newItems.length > 0) {
        useItemsStore.getState()._addItems(newItems)
        copyInternalTransitionsForDuplicatedItems(sourceIds, newItems)
        copyKeyframesForDuplicatedItems(sourceIds, newItems)
      }
      useTimelineSettingsStore.getState().markDirty()
      return newItems
    },
  })
}
