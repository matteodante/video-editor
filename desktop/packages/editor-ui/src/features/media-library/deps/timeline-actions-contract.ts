import type { TimelineItem } from '@/types/timeline'
import { registerMediaRelinkingTimelineActions } from '../stores/media-relinking-timeline-actions'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTransitionsStore } from '@/features/timeline/stores/transitions-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useCompositionNavigationStore } from '@/features/timeline/stores/composition-navigation-store'
import { getSynchronizedLinkedItems } from '@/features/timeline/utils/linked-items'
import {
  addItems,
  commitTimelineItems,
  deleteCompoundClips,
  getCompoundClipDeletionImpact,
  findSkyScopesUsingMedia,
  getMediaDeletionImpact,
  openComposition,
  openCompositionAsTab,
  removeItems,
  removeProjectItems,
  renameCompoundClip,
  resetSkiesUsingMedia,
  setTracks,
  updateItem,
  updateProjectItem,
  updateProjectItems,
} from '@/features/timeline/stores/actions'
import { getActiveSessionCompositionId, useSessionStore } from '@/features/timeline/stores/session-store'
import { submitTyped } from '@/features/timeline/stores/actions/shared'

const unregisterMediaRelinkingTimelineActions = registerMediaRelinkingTimelineActions({
  removeProjectItems,
  updateProjectItem,
  updateProjectItems,
  getItemsState: () => {
    const { items, itemById } = useItemsStore.getState()
    return { items, itemById }
  },
  getFps: () => useTimelineSettingsStore.getState().fps,
  getSynchronizedLinkedItems,
})

if (import.meta.hot) {
  import.meta.hot.dispose(unregisterMediaRelinkingTimelineActions)
}

function removeTimelineItemsExact(ids: string[]): void {
  const existingIds = ids.filter((id) => useItemsStore.getState().itemById[id] !== undefined)
  if (existingIds.length === 0) return

  submitTyped(
    'REMOVE_ITEMS',
    {
      op: 'removeItems',
      composition_id: getActiveSessionCompositionId(),
      item_ids: existingIds,
      repair_transitions: false,
    },
    {
      payload: { ids: existingIds, exact: true },
      optimisticApply: () => {
        useItemsStore.getState()._removeItems(existingIds)
        useTransitionsStore.getState()._removeTransitionsForItems(existingIds)
        useKeyframesStore.getState()._removeKeyframesForItems(existingIds)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

function collectChangedTranscriptCaptionPatches(
  before: readonly TimelineItem[],
  after: readonly TimelineItem[],
): Array<{ id: string; transcriptCaptions: unknown }> {
  const beforeById = new Map(before.map((item) => [item.id, item]))
  const patches: Array<{ id: string; transcriptCaptions: unknown }> = []
  for (const item of after) {
    if (item === beforeById.get(item.id)) continue
    patches.push({
      id: item.id,
      transcriptCaptions:
        (item as { transcriptCaptions?: unknown }).transcriptCaptions ?? null,
    })
  }
  return patches
}

function syncInactiveTranscriptCaptions(
  syncItems: (items: TimelineItem[]) => { items: TimelineItem[]; updatedClipCount: number },
): number {
  const compositionsState = useCompositionsStore.getState()
  const navigationState = useCompositionNavigationStore.getState()
  const activeCompId = navigationState.activeCompositionId
  const compUpdates: Array<{ id: string; items: TimelineItem[] }> = []
  const sessionPatches = new Map<
    string,
    { compositionId?: string; items: Array<{ id: string; transcriptCaptions: unknown }> }
  >()
  let updatedClipCount = 0

  for (const composition of compositionsState.compositions) {
    const synced = syncItems(composition.items)
    if (synced.updatedClipCount === 0) continue
    compUpdates.push({ id: composition.id, items: synced.items })
    updatedClipCount += synced.updatedClipCount
    if (composition.id !== activeCompId) {
      const patches = collectChangedTranscriptCaptionPatches(composition.items, synced.items)
      if (patches.length > 0) {
        sessionPatches.set(composition.id, { compositionId: composition.id, items: patches })
      }
    }
  }

  let updatedStashedClipCount = 0
  const syncStash = <T extends { compositionId: string | null; items: TimelineItem[] }>(
    stash: T,
  ): T => {
    const synced = syncItems(stash.items)
    updatedStashedClipCount += synced.updatedClipCount
    if (synced.updatedClipCount > 0) {
      const scopeKey = stash.compositionId ?? '__root__'
      if (stash.compositionId !== activeCompId && !sessionPatches.has(scopeKey)) {
        const patches = collectChangedTranscriptCaptionPatches(stash.items, synced.items)
        if (patches.length > 0) {
          sessionPatches.set(scopeKey, {
            compositionId: stash.compositionId ?? undefined,
            items: patches,
          })
        }
      }
      return { ...stash, items: synced.items }
    }
    return stash
  }
  const nextStashStack = navigationState.stashStack.map(syncStash)
  const nextMainHolder = navigationState.mainHolder ? syncStash(navigationState.mainHolder) : null
  updatedClipCount += updatedStashedClipCount

  if (compUpdates.length === 0 && updatedStashedClipCount === 0) return 0

  const applyUi = () => {
    const store = useCompositionsStore.getState()
    for (const entry of compUpdates) {
      store.updateComposition(entry.id, { items: entry.items })
    }
    if (updatedStashedClipCount > 0) {
      useCompositionNavigationStore.setState({
        stashStack: nextStashStack,
        mainHolder: nextMainHolder,
      })
    }
    useTimelineSettingsStore.getState().markDirty()
  }

  if (sessionPatches.size > 0 && useSessionStore.getState().sessionOpen) {
    submitTyped(
      'SYNC_TRANSCRIPT_CAPTIONS',
      [...sessionPatches.values()].map((entry) => ({
        op: 'setUiMeta',
        composition_id: entry.compositionId,
        items_json: JSON.stringify(entry.items),
      })),
      { crossScope: true, optimisticApply: applyUi },
    )
  } else {
    applyUi()
  }

  return updatedClipCount
}

export {
  addItems,
  commitTimelineItems,
  deleteCompoundClips,
  getCompoundClipDeletionImpact,
  findSkyScopesUsingMedia,
  getMediaDeletionImpact,
  openComposition,
  openCompositionAsTab,
  removeTimelineItemsExact,
  removeItems,
  removeProjectItems,
  renameCompoundClip,
  resetSkiesUsingMedia,
  setTracks,
  syncInactiveTranscriptCaptions,
  updateItem,
  useItemsStore,
  useTimelineSettingsStore,
}
