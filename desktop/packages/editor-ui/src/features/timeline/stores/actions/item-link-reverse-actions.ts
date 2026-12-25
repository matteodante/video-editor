import type { TimelineItem } from '@/types/timeline'
import type { ReverseConformResult } from '../../services/reverse-conform-service'
import { useItemsStore } from '../items-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useSelectionStore } from '@/shared/state/selection'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { hasCleanedShadowPieces } from '@/shared/utils/reverse-conform-item'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { notifyRefusedChange } from '../session-refusal'
import { resolveEffectiveTrackStates } from '../../utils/group-utils'
import { serializeItemPatchesForSession, submitTyped, type ItemPatchEntry } from './shared'
import {
  canLinkSelection,
  expandSelectionWithLinkedItems,
  filterUnlockedItemIds,
  getLinkedItemIds,
  getSynchronizedLinkedItems,
} from '../../utils/linked-items'
import { useReverseConformDialogStore } from '../reverse-conform-dialog-store'

export function unlinkItems(ids: string[]): void {
  const items = useItemsStore.getState().items
  const unlinkIds = new Set<string>()

  for (const id of ids) {
    for (const linkedId of getLinkedItemIds(items, id)) {
      unlinkIds.add(linkedId)
    }
  }

  const linkedItems = items.filter((item) => unlinkIds.has(item.id) && item.linkedGroupId)
  if (linkedItems.length === 0) return

  const videoIdsWithAudioCompanion = new Set<string>()
  for (const item of linkedItems) {
    if (item.type === 'video') {
      const hasAudio = linkedItems.some(
        (other) => other.type === 'audio' && other.linkedGroupId === item.linkedGroupId,
      )
      if (hasAudio) videoIdsWithAudioCompanion.add(item.id)
    }
  }

  const unlinkPatches: ItemPatchEntry[] = linkedItems.map((item) => ({
    id: item.id,
    linkedGroupId: item.id,
    ...(videoIdsWithAudioCompanion.has(item.id) ? { embeddedAudioMuted: true } : {}),
  }))

  submitTyped(
    'UNLINK_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(unlinkPatches),
      repair_transitions: false,
    },
    {
      payload: { ids: linkedItems.map((item) => item.id) },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const item of linkedItems) {
          store._updateItem(item.id, {
            linkedGroupId: item.id,
            ...(videoIdsWithAudioCompanion.has(item.id) && { embeddedAudioMuted: true }),
          })
        }
        useSelectionStore.getState().selectItems(linkedItems.map((item) => item.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function linkItems(ids: string[]): boolean {
  const items = useItemsStore.getState().items
  const expandedIds = expandSelectionWithLinkedItems(items, ids)
  const selectedItems = expandedIds
    .map((id) => items.find((item) => item.id === id))
    .filter((item): item is TimelineItem => item !== undefined)

  if (!canLinkSelection(items, ids) || selectedItems.length < 2) {
    return false
  }

  const linkedGroupId = crypto.randomUUID()
  const linkPatches: ItemPatchEntry[] = selectedItems.map((item) => ({
    id: item.id,
    linkedGroupId,
    ...(item.type === 'video' && !item.speedCurve ? { embeddedAudioMuted: null } : {}),
  }))

  submitTyped(
    'LINK_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(linkPatches),
      repair_transitions: false,
    },
    {
      payload: { ids: selectedItems.map((item) => item.id) },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const item of selectedItems) {
          store._updateItem(item.id, {
            linkedGroupId,
            ...(item.type === 'video' && !item.speedCurve && { embeddedAudioMuted: undefined }),
          })
        }
        useSelectionStore.getState().selectItems(selectedItems.map((item) => item.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )

  return true
}

function refuseReversingCleanedClips(items: TimelineItem[]): boolean {
  if (!items.some(hasCleanedShadowPieces)) return false
  toast.warning(i18n.t('editor.shadowSection.reverseRefused'))
  return true
}

/** The video and audio items reversing `ids` touches, their linked partners included. */
function reverseTargets(ids: string[]): TimelineItem[] {
  const items = useItemsStore.getState().items
  const expandedIds = new Set<string>()
  for (const id of ids) {
    const synchronizedItems = getSynchronizedLinkedItems(items, id)
    if (synchronizedItems.length === 0) {
      expandedIds.add(id)
      continue
    }
    for (const item of synchronizedItems) {
      expandedIds.add(item.id)
    }
  }

  return Array.from(expandedIds)
    .map((id) => items.find((item) => item.id === id))
    .filter(
      (item): item is TimelineItem =>
        item !== undefined && (item.type === 'video' || item.type === 'audio'),
    )
}

/**
 * Reversed video clips are rendered directly by the native v2 engine without a web conform pass.
 */
export function isReversingVideoRefused(_ids: string[]): boolean {
  return false
}

export function reverseItems(ids: string[]): void {
  const timelineFps = useTimelineSettingsStore.getState().fps
  const reversibleItems = reverseTargets(ids)

  if (reversibleItems.length === 0) return
  const shouldReverse = !reversibleItems.every((item) => item.isReversed === true)
  if (shouldReverse && refuseReversingCleanedClips(reversibleItems)) return
  const hasNativeSession = typeof window !== 'undefined' && Boolean(window.editorHost?.session)
  if (shouldReverse && !hasNativeSession) {
    const videoItems = reversibleItems.filter((item) => item.type === 'video')
    if (videoItems.length > 0) {
      useReverseConformDialogStore.getState().open({
        items: reversibleItems,
        videoItems,
        timelineFps,
      })
      return
    }
  }

  const reversePatches: ItemPatchEntry[] = reversibleItems.map((item) => ({
    id: item.id,
    isReversed: shouldReverse ? true : null,
    sourceFrameOffset: null,
    ...(shouldReverse && item.type === 'video'
      ? {
          speedCurve: null,
          motionBlur: null,
        }
      : {}),
    ...(!shouldReverse
      ? {
          reverseConformSrc: null,
          reverseConformPath: null,
          reverseConformKey: null,
          reverseConformPreviewSrc: null,
          reverseConformPreviewPath: null,
          reverseConformPreviewKey: null,
          reverseConformPreviewUsesProxy: null,
          reverseConformPreviewIsSourceLevel: null,
          reverseConformPreviewSourceDuration: null,
          reverseConformPreviewFps: null,
          reverseConformStatus: null,
        }
      : {}),
  }))

  const nextReversedUpdates = reversibleItems.map((item) => ({
    id: item.id,
    updates: {
      isReversed: shouldReverse ? true : undefined,
      sourceFrameOffset: undefined,
      ...(!shouldReverse && {
        reverseConformSrc: undefined,
        reverseConformPath: undefined,
        reverseConformKey: undefined,
        reverseConformPreviewSrc: undefined,
        reverseConformPreviewPath: undefined,
        reverseConformPreviewKey: undefined,
        reverseConformPreviewUsesProxy: undefined,
        reverseConformPreviewIsSourceLevel: undefined,
        reverseConformPreviewSourceDuration: undefined,
        reverseConformPreviewFps: undefined,
        reverseConformStatus: undefined,
      }),
    } as Partial<TimelineItem>,
  }))

  submitTyped(
    'REVERSE_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(reversePatches),
      repair_transitions: false,
    },
    {
      payload: { ids: reversibleItems.map((item) => item.id), reversed: shouldReverse },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const next of nextReversedUpdates) {
          store._updateItem(next.id, next.updates)
        }
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function commitPreparedReverseItems(
  items: TimelineItem[],
  results: ReverseConformResult[],
): void {
  if (items.length === 0) return
  if (refuseReversingCleanedClips(items)) return
  const resultByItemId = new Map(results.map((result) => [result.itemId, result]))
  const reversePatches: ItemPatchEntry[] = items.map((item) => {
    const result = resultByItemId.get(item.id)
    return {
      id: item.id,
      isReversed: true,
      sourceFrameOffset: null,
      ...(item.type === 'video' ? { speedCurve: null, motionBlur: null } : {}),
      ...(item.type === 'video' &&
        result && {
          ...(result.quality === 'full'
            ? {
                reverseConformSrc: result.src,
                reverseConformPath: result.path,
                reverseConformKey: result.key,
              }
            : {
                reverseConformPreviewSrc: result.src,
                reverseConformPreviewPath: result.path,
                reverseConformPreviewKey: result.key,
                reverseConformPreviewUsesProxy: result.usesProxy,
                reverseConformPreviewIsSourceLevel: result.isSourceLevel,
                reverseConformPreviewSourceDuration: result.sourceDuration,
                reverseConformPreviewFps: result.conformFps,
              }),
          reverseConformStatus: 'ready',
        }),
    }
  })

  submitTyped(
    'REVERSE_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(reversePatches),
      repair_transitions: false,
    },
    {
      payload: { ids: items.map((item) => item.id), reversed: true, conformed: results.length },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const patch of reversePatches) {
          const { id, sourceFrameOffset: _clearOffset, ...rest } = patch
          store._updateItem(id, {
            ...rest,
            sourceFrameOffset: undefined,
          } as Partial<TimelineItem>)
        }
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

/** Expands selected clip IDs with synchronized linked clips and skips locked tracks. */
export function resolveEnabledToggleTargetIds(selectedIds: readonly string[]): {
  allTargetIds: string[]
  unlockedIds: string[]
} {
  const { items, tracks } = useItemsStore.getState()
  const expanded = new Set<string>()
  for (const id of selectedIds) {
    expanded.add(id)
    for (const linked of getSynchronizedLinkedItems(items, id)) {
      expanded.add(linked.id)
    }
  }
  const allTargetIds = Array.from(expanded)
  const unlockedIds = filterUnlockedItemIds(items, resolveEffectiveTrackStates(tracks), allTargetIds)
  return { allTargetIds, unlockedIds }
}

/** Enables or disables selected clips and their linked companions in one undo step. Locked tracks are skipped. */
export function toggleItemsEnabled(selectedIds: readonly string[], explicitEnabled?: boolean): void {
  const { itemById } = useItemsStore.getState()
  const { allTargetIds, unlockedIds } = resolveEnabledToggleTargetIds(selectedIds)
  if (allTargetIds.length === 0) return
  if (unlockedIds.length === 0) {
    toast.info(i18n.t('timeline.contextMenu.unlockTrackToToggleClip'))
    return
  }
  const nextEnabled =
    explicitEnabled ?? unlockedIds.every((id) => itemById[id]?.enabled === false)
  const compositionId = getActiveSessionCompositionId()
  const commands = unlockedIds.map((id) => ({
    op: 'setItemEnabled' as const,
    composition_id: compositionId,
    item_id: id,
    enabled: nextEnabled,
  }))
  const command =
    commands.length === 1
      ? commands[0]!
      : { op: 'batch' as const, composition_id: compositionId, commands }
  useSessionStore
    .getState()
    .dispatchCommand(command, {
      type: 'SET_ITEM_ENABLED',
      payload: { ids: unlockedIds, enabled: nextEnabled },
    })
    .then((delta) => {
      if (delta) useTimelineSettingsStore.getState().markDirty()
    })
    .catch(notifyRefusedChange)
}
