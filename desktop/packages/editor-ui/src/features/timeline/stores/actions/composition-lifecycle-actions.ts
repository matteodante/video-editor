import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { getTrackKind, type TrackKind } from '../../utils/classic-tracks'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useCompositionsStore } from '../compositions-store'
import { useSequencesStore } from '../sequences-store'
import { useSessionStore } from '../session-store'
import { useSelectionStore } from '@/shared/state/selection'
import { DEFAULT_TRACK_HEIGHT } from '../../constants'
import { useCompositionNavigationStore } from '../composition-navigation-store'
import { isCompositionAudioItem } from '@/shared/utils/linked-media'
import { getDirectReferencedCompositionIds } from '../../utils/composition-graph'
import {
  computeCompositionDuration,
  getCurrentTimelineSnapshot,
  getEffectiveCompositions,
  getRootTimelineSnapshot,
  recordUi,
  submitTyped,
  type TimelineSnapshotLike,
} from './shared'

export function getTrackKindForSelectedItems(
  track: TimelineTrack | undefined,
  trackItems: TimelineItem[],
): TrackKind {
  return (
    getTrackKind(
      track ?? {
        id: '',
        name: '',
        height: DEFAULT_TRACK_HEIGHT,
        locked: false,
        visible: true,
        muted: false,
        solo: false,
        order: 0,
        items: [],
      },
    ) ?? (trackItems.every((item) => item.type === 'audio') ? 'audio' : 'video')
  )
}

export interface CompoundClipDeletionImpact {
  rootReferenceCount: number
  nestedReferenceCount: number
  totalReferenceCount: number
}

function isCompoundClipReference(item: TimelineItem, targetIds: ReadonlySet<string>): boolean {
  return (
    !!item.compositionId &&
    (item.type === 'composition' || isCompositionAudioItem(item)) &&
    targetIds.has(item.compositionId)
  )
}

function renameCompositionReferences(
  items: TimelineItem[],
  compositionId: string,
  nextLabel: string,
): TimelineItem[] {
  const targetIds = new Set([compositionId])
  let changed = false
  const renamedItems = items.map((item) => {
    if (!isCompoundClipReference(item, targetIds)) {
      return item
    }
    if (item.label === nextLabel) {
      return item
    }
    changed = true
    return {
      ...item,
      label: nextLabel,
    }
  })

  return changed ? renamedItems : items
}

function countCompoundClipReferences(
  items: TimelineItem[],
  targetIds: ReadonlySet<string>,
): number {
  return items.filter((item) => isCompoundClipReference(item, targetIds)).length
}

function sanitizeTimelineSnapshot<TSnapshot extends TimelineSnapshotLike>(
  snapshot: TSnapshot,
  targetIds: ReadonlySet<string>,
): TSnapshot & { removedItemIds: string[] } {
  const removedItemIds = snapshot.items
    .filter((item) => isCompoundClipReference(item, targetIds))
    .map((item) => item.id)

  if (removedItemIds.length === 0) {
    return {
      ...snapshot,
      removedItemIds,
    }
  }

  const removedIdSet = new Set(removedItemIds)
  return {
    ...snapshot,
    items: snapshot.items.filter((item) => !removedIdSet.has(item.id)),
    transitions: snapshot.transitions.filter(
      (transition) =>
        !removedIdSet.has(transition.leftClipId) && !removedIdSet.has(transition.rightClipId),
    ),
    keyframes: snapshot.keyframes.filter((keyframe) => !removedIdSet.has(keyframe.itemId)),
    removedItemIds,
  }
}

export function getCompoundClipDeletionImpact(
  compositionIds: string[],
): CompoundClipDeletionImpact {
  const targetIds = new Set(compositionIds.filter(Boolean))
  if (targetIds.size === 0) {
    return {
      rootReferenceCount: 0,
      nestedReferenceCount: 0,
      totalReferenceCount: 0,
    }
  }

  const currentSnapshot = getCurrentTimelineSnapshot()
  const rootReferenceCount = countCompoundClipReferences(
    getRootTimelineSnapshot(currentSnapshot).items,
    targetIds,
  )
  const nestedReferenceCount = getEffectiveCompositions(currentSnapshot)
    .filter((composition) => !targetIds.has(composition.id))
    .reduce(
      (count, composition) => count + countCompoundClipReferences(composition.items, targetIds),
      0,
    )

  return {
    rootReferenceCount,
    nestedReferenceCount,
    totalReferenceCount: rootReferenceCount + nestedReferenceCount,
  }
}

function applyCompoundClipName(compositionId: string, nextName: string): void {
  useCompositionsStore.getState().updateComposition(compositionId, { name: nextName })

  const currentSnapshot = getCurrentTimelineSnapshot()
  const renamedCurrentItems = renameCompositionReferences(
    currentSnapshot.items,
    compositionId,
    nextName,
  )
  if (renamedCurrentItems !== currentSnapshot.items) {
    useItemsStore.getState().setItems(renamedCurrentItems)
  }

  const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
  const nextCompositions = useCompositionsStore.getState().compositions.map((entry) => {
    if (entry.id === compositionId) {
      return entry
    }

    const sourceItems = entry.id === activeCompositionId ? renamedCurrentItems : entry.items
    const renamedItems = renameCompositionReferences(sourceItems, compositionId, nextName)
    return renamedItems === sourceItems
      ? entry
      : {
          ...entry,
          items: renamedItems,
        }
  })
  useCompositionsStore.getState().setCompositions(nextCompositions)

  useCompositionNavigationStore.setState((state) => ({
    breadcrumbs: state.breadcrumbs.map((breadcrumb) =>
      breadcrumb.compositionId === compositionId
        ? { ...breadcrumb, label: nextName }
        : breadcrumb,
    ),
    stashStack: state.stashStack.map((stash) => ({
      ...stash,
      items: renameCompositionReferences(stash.items, compositionId, nextName),
    })),
    mainHolder: state.mainHolder
      ? {
          ...state.mainHolder,
          items: renameCompositionReferences(
            state.mainHolder.items,
            compositionId,
            nextName,
          ),
        }
      : null,
  }))

  useTimelineSettingsStore.getState().markDirty()
}

export function renameCompoundClip(compositionId: string, nextName: string): boolean {
  const trimmedName = nextName.trim()
  if (!compositionId || !trimmedName) return false

  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (!composition || composition.name === trimmedName) {
    return false
  }
  const previousName = composition.name

  if (!useSessionStore.getState().sessionOpen) {
    return recordUi(
      'RENAME_COMPOUND_CLIP',
      () => {
        applyCompoundClipName(compositionId, trimmedName)
        return true
      },
      { compositionId, nextName: trimmedName },
      {
        undo: () => applyCompoundClipName(compositionId, previousName),
        redo: () => applyCompoundClipName(compositionId, trimmedName),
      },
    )
  }

  const targetIds = new Set([compositionId])
  const currentSnapshot = getCurrentTimelineSnapshot()
  const rootItems = getRootTimelineSnapshot(currentSnapshot).items
  const commands: EditorCommand[] = [
    {
      op: 'setUiMeta',
      composition_id: compositionId,
      composition_json: JSON.stringify({ name: trimmedName }),
    },
  ]
  const rootRefIds = rootItems
    .filter((item) => isCompoundClipReference(item, targetIds) && item.label !== trimmedName)
    .map((item) => ({ id: item.id, label: trimmedName }))
  if (rootRefIds.length > 0) {
    commands.push({
      op: 'setUiMeta',
      composition_id: undefined,
      items_json: JSON.stringify(rootRefIds),
    })
  }
  for (const entry of getEffectiveCompositions(currentSnapshot)) {
    if (entry.id === compositionId) continue
    const compRefIds = entry.items
      .filter((item) => isCompoundClipReference(item, targetIds) && item.label !== trimmedName)
      .map((item) => ({ id: item.id, label: trimmedName }))
    if (compRefIds.length > 0) {
      commands.push({
        op: 'setUiMeta',
        composition_id: entry.id,
        items_json: JSON.stringify(compRefIds),
      })
    }
  }

  return submitTyped('RENAME_COMPOUND_CLIP', commands, {
    crossScope: true,
    payload: { compositionId, nextName: trimmedName },
    optimisticApply: () => {
      applyCompoundClipName(compositionId, trimmedName)
      return true
    },
  })
}

export function deleteCompoundClips(compositionIds: string[]): boolean {
  const targetIds = Array.from(new Set(compositionIds.filter(Boolean)))
  if (targetIds.length === 0) return false

  const targetIdSet = new Set(targetIds)
  const navState = useCompositionNavigationStore.getState()
  const deletesOpenComposition = navState.breadcrumbs.some(
    (breadcrumb) =>
      breadcrumb.compositionId !== null && targetIdSet.has(breadcrumb.compositionId),
  )

  if (deletesOpenComposition) {
    useCompositionNavigationStore.getState().resetToRoot()
  }

  const currentSnapshot = getCurrentTimelineSnapshot()
  const rootSnapshot = getRootTimelineSnapshot(currentSnapshot)
  const effectiveComps = getEffectiveCompositions(currentSnapshot)

  const commands: EditorCommand[] = []
  const sanitizedRoot = sanitizeTimelineSnapshot(rootSnapshot, targetIdSet)
  if (sanitizedRoot.removedItemIds.length > 0) {
    commands.push({
      op: 'removeItems',
      item_ids: sanitizedRoot.removedItemIds,
      repair_transitions: false,
    })
  }
  const existingCompIds = new Set(effectiveComps.map((c) => c.id))
  const compById = new Map(effectiveComps.map((c) => [c.id, c] as const))
  for (const comp of effectiveComps) {
    const sanitizedComp = sanitizeTimelineSnapshot(comp, targetIdSet)
    if (sanitizedComp.removedItemIds.length > 0) {
      commands.push({
        op: 'removeItems',
        composition_id: comp.id,
        item_ids: sanitizedComp.removedItemIds,
        repair_transitions: false,
      })
      if (!targetIdSet.has(comp.id)) {
        const nextDuration = computeCompositionDuration(sanitizedComp.items, comp.durationInFrames)
        if (nextDuration !== comp.durationInFrames) {
          commands.push({
            op: 'updateComposition',
            id: comp.id,
            duration_in_frames: nextDuration,
          })
        }
      }
    }
  }
  // Delete parent compositions before any child compositions they reference.
  const orderedDeletes: string[] = []
  const visited = new Set<string>()
  const visitDelete = (compId: string) => {
    if (visited.has(compId) || !existingCompIds.has(compId)) return
    visited.add(compId)
    const comp = compById.get(compId)
    if (comp) {
      for (const refId of getDirectReferencedCompositionIds(comp.items)) {
        if (targetIdSet.has(refId)) visitDelete(refId)
      }
    }
    orderedDeletes.push(compId)
  }
  for (const deletedId of targetIds) visitDelete(deletedId)
  orderedDeletes.reverse()
  for (const deletedId of orderedDeletes) {
    commands.push({
      op: 'deleteComposition',
      id: deletedId,
    })
  }

  return submitTyped<boolean>('DELETE_COMPOUND_CLIPS', commands, {
    crossScope: true,
    payload: { compositionIds: targetIds },
    optimisticApply: () => {
      const sanitizedCurrent = sanitizeTimelineSnapshot(currentSnapshot, targetIdSet)
      if (sanitizedCurrent.removedItemIds.length > 0) {
        useItemsStore.getState().setItems(sanitizedCurrent.items)
        useTransitionsStore.getState().setTransitions(sanitizedCurrent.transitions)
        useKeyframesStore.getState().setKeyframes(sanitizedCurrent.keyframes)
      }

      const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
      const nextCompositions = useCompositionsStore
        .getState()
        .compositions.flatMap((composition) => {
          if (targetIdSet.has(composition.id)) {
            return []
          }

          const baseSnapshot: TimelineSnapshotLike =
            composition.id === activeCompositionId
              ? {
                  items: sanitizedCurrent.items,
                  tracks: sanitizedCurrent.tracks,
                  transitions: sanitizedCurrent.transitions,
                  keyframes: sanitizedCurrent.keyframes,
                }
              : {
                  items: composition.items,
                  tracks: composition.tracks,
                  transitions: composition.transitions,
                  keyframes: composition.keyframes,
                }

          const sanitizedComposition = sanitizeTimelineSnapshot(baseSnapshot, targetIdSet)
          return [
            {
              ...composition,
              items: sanitizedComposition.items,
              tracks: sanitizedComposition.tracks,
              transitions: sanitizedComposition.transitions,
              keyframes: sanitizedComposition.keyframes,
              durationInFrames: computeCompositionDuration(
                sanitizedComposition.items,
                composition.durationInFrames,
              ),
            },
          ]
        })
      useCompositionsStore.getState().setCompositions(nextCompositions)
      useSequencesStore.getState().pruneToValidSequenceIds(nextCompositions.map((c) => c.id))
      for (const deletedId of targetIds) {
        useSessionStore.getState().removeContext(deletedId)
      }

      const latestNavState = useCompositionNavigationStore.getState()
      if (latestNavState.stashStack.length > 0 || latestNavState.mainHolder) {
        useCompositionNavigationStore.setState((state) => ({
          stashStack: state.stashStack.map((stash) => {
            const sanitized = sanitizeTimelineSnapshot(stash, targetIdSet)
            return {
              ...stash,
              items: sanitized.items,
              transitions: sanitized.transitions,
              keyframes: sanitized.keyframes,
            }
          }),
          mainHolder: state.mainHolder
            ? (() => {
                const sanitized = sanitizeTimelineSnapshot(state.mainHolder, targetIdSet)
                return {
                  ...state.mainHolder,
                  items: sanitized.items,
                  transitions: sanitized.transitions,
                  keyframes: sanitized.keyframes,
                }
              })()
            : null,
        }))
      }

      useSelectionStore.getState().clearSelection()
      useTimelineSettingsStore.getState().markDirty()
      return true
    },
  })
}
