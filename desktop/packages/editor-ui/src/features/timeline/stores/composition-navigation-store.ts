import { create } from 'zustand'
import type { TimelineItem, TimelineTrack, ProjectMarker } from '@/types/timeline'
import type { AudioEqSettings } from '@/types/audio'
import type { Transition } from '@/types/transition'
import type { ItemKeyframes } from '@/types/keyframe'

interface CompositionBreadcrumb {
  compositionId: string | null
  label: string
  entryItemId?: string
}

interface StashedTimeline {
  compositionId: string | null
  items: TimelineItem[]
  tracks: TimelineTrack[]
  transitions: Transition[]
  keyframes: ItemKeyframes[]
  currentFrame: number
  zoomLevel?: number
  scrollPosition?: number
  busAudioEq?: AudioEqSettings
  markers: ProjectMarker[]
  inPoint: number | null
  outPoint: number | null
  autoMark: InOutAutoMark
}

interface CompositionNavigationState {
  breadcrumbs: CompositionBreadcrumb[]
  activeCompositionId: string | null
  stashStack: StashedTimeline[]
  mainHolder: StashedTimeline | null
  pendingMotionReturnTab: { captured: boolean; tabId: string | null }
}

interface CompositionNavigationActions {
  enterComposition: (compositionId: string, label: string, entryItemId?: string) => void
  exitComposition: () => void
  navigateTo: (index: number) => void
  resetToRoot: () => void
  switchToSequence: (sequenceId: string | null) => void
  setPendingMotionReturnTab: (tabId: string | null) => void
  consumePendingMotionReturnTab: () => { captured: boolean; tabId: string | null }
}

import { useItemsStore } from './items-store'
import { useTransitionsStore } from './transitions-store'
import { useKeyframesStore } from './keyframes-store'
import { useCompositionsStore } from './compositions-store'
import { useMarkersStore, type InOutAutoMark } from './markers-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useZoomStore } from './zoom-store'
import { useSequencesStore, type SequenceViewState } from './sequences-store'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { setActiveCompositionId } from './composition-navigation-active'

const ROOT_HISTORY_CONTEXT = '__root__'
let sessionContextSync: ((compositionId: string | null) => void) | null = null
let beforeNavigationAbort: (() => void) | null = null

/**
 * The automatic-mark flag of each composition left this session. A composition persists its In
 * and Out but not which one the editor filled in, so the flag is kept here and applies again
 * only while the composition still has the marks it was saved with.
 */
const compositionAutoMarks = new Map<
  string,
  { inPoint: number | null; outPoint: number | null; autoMark: InOutAutoMark }
>()

export function registerSessionContextSync(fn: (compositionId: string | null) => void): void {
  sessionContextSync = fn
}

export function registerBeforeNavigationAbort(fn: () => void): void {
  beforeNavigationAbort = fn
}

export function getActiveTabId(breadcrumbs: CompositionBreadcrumb[]): string | null {
  return breadcrumbs[0]?.compositionId ?? null
}

function tabViewKey(tabId: string | null): string {
  return tabId ?? ROOT_HISTORY_CONTEXT
}

function captureSequenceView(): SequenceViewState {
  return {
    currentFrame: usePlaybackStore.getState().currentFrame,
    zoomLevel: useZoomStore.getState().level,
    scrollPosition: useTimelineSettingsStore.getState().scrollPosition,
    selectedItemIds: useSelectionStore.getState().selectedItemIds,
  }
}

function applySequenceView(view: SequenceViewState | undefined): void {
  if (view) {
    useZoomStore.getState().setZoomLevel(view.zoomLevel)
    useTimelineSettingsStore.getState().setScrollPosition(view.scrollPosition)
    usePlaybackStore.getState().setCurrentFrame(view.currentFrame)
    useSelectionStore.getState().selectItems(view.selectedItemIds)
  } else {
    useZoomStore.getState().setZoomLevel(1)
    useTimelineSettingsStore.getState().setScrollPosition(0)
  }
}

function captureCurrentTimeline(compositionId: string | null): StashedTimeline {
  const markersState = useMarkersStore.getState()
  return {
    compositionId,
    items: useItemsStore.getState().items,
    tracks: useItemsStore.getState().tracks,
    transitions: useTransitionsStore.getState().transitions,
    keyframes: useKeyframesStore.getState().keyframes,
    currentFrame: usePlaybackStore.getState().currentFrame,
    zoomLevel: useZoomStore.getState().level,
    scrollPosition: useTimelineSettingsStore.getState().scrollPosition,
    busAudioEq: usePlaybackStore.getState().busAudioEq,
    markers: markersState.markers,
    inPoint: markersState.inPoint,
    outPoint: markersState.outPoint,
    autoMark: markersState.autoMark,
  }
}

function restoreTimeline(stash: StashedTimeline) {
  useItemsStore.getState().setItems(stash.items)
  useItemsStore.getState().setTracks(stash.tracks)
  useTransitionsStore.getState().setTransitions(stash.transitions)
  useKeyframesStore.getState().setKeyframes(stash.keyframes)
  useSelectionStore.getState().clearSelection()
  usePlaybackStore.getState().setCurrentFrame(stash.currentFrame)
  usePlaybackStore.getState().setBusAudioEq(stash.busAudioEq)
  useMarkersStore.getState().setMarkers(stash.markers)
  useMarkersStore.getState().setInOutPoints(stash.inPoint, stash.outPoint, stash.autoMark)
}

function saveCurrentToComposition(compositionId: string) {
  const items = useItemsStore.getState().items
  const currentComposition = useCompositionsStore.getState().getComposition(compositionId)
  const contentEnd =
    items.length > 0 ? Math.max(...items.map((i) => i.from + i.durationInFrames)) : 0
  const durationInFrames =
    currentComposition?.editorKind === 'composite-2d'
      ? Math.max(1, currentComposition.durationInFrames)
      : contentEnd
  const markersState = useMarkersStore.getState()

  useCompositionsStore.getState().updateComposition(compositionId, {
    items,
    tracks: useItemsStore.getState().tracks,
    transitions: useTransitionsStore.getState().transitions,
    keyframes: useKeyframesStore.getState().keyframes,
    durationInFrames,
    busAudioEq: usePlaybackStore.getState().busAudioEq,
    markers: markersState.markers,
    inPoint: markersState.inPoint,
    outPoint: markersState.outPoint,
  })
  compositionAutoMarks.set(compositionId, {
    inPoint: markersState.inPoint,
    outPoint: markersState.outPoint,
    autoMark: markersState.autoMark,
  })
}

function loadComposition(compositionId: string): boolean {
  const subComp = useCompositionsStore.getState().getComposition(compositionId)
  if (!subComp) return false

  useItemsStore.getState().setItems(subComp.items)
  useItemsStore.getState().setTracks(subComp.tracks)
  useTransitionsStore.getState().setTransitions(subComp.transitions ?? [])
  useKeyframesStore.getState().setKeyframes(subComp.keyframes ?? [])
  useSelectionStore.getState().clearSelection()
  usePlaybackStore.getState().setBusAudioEq(subComp.busAudioEq)
  useMarkersStore.getState().setMarkers(subComp.markers ?? [])
  const inPoint = subComp.inPoint ?? null
  const outPoint = subComp.outPoint ?? null
  const remembered = compositionAutoMarks.get(compositionId)
  const autoMark =
    remembered && remembered.inPoint === inPoint && remembered.outPoint === outPoint
      ? remembered.autoMark
      : null
  useMarkersStore.getState().setInOutPoints(inPoint, outPoint, autoMark)
  return true
}

function findCompositionEntryItem(
  items: TimelineItem[],
  compositionId: string,
  entryItemId?: string,
): TimelineItem | null {
  if (entryItemId) {
    const exactMatch = items.find(
      (item) =>
        item.id === entryItemId &&
        item.compositionId === compositionId &&
        (item.type === 'composition' || item.type === 'audio'),
    )
    if (exactMatch) {
      return exactMatch
    }
  }

  const visualMatch = items.find(
    (item) => item.type === 'composition' && item.compositionId === compositionId,
  )
  if (visualMatch) {
    return visualMatch
  }

  return items.find((item) => item.type === 'audio' && item.compositionId === compositionId) ?? null
}

function findSyncedCompositeWrapper(
  items: readonly TimelineItem[],
  compositionId: string,
  selectedItemIds: readonly string[],
  referenceFrame: number,
): TimelineItem | null {
  const visual = items.filter(
    (item) => item.type === 'composition' && item.compositionId === compositionId,
  )
  const candidates =
    visual.length > 0
      ? visual
      : items.filter((item) => item.type === 'audio' && item.compositionId === compositionId)
  if (candidates.length === 0) return null
  const selectedSet = new Set(selectedItemIds)
  return (
    candidates.find(
      (item) =>
        selectedSet.has(item.id) &&
        referenceFrame >= item.from &&
        referenceFrame < item.from + item.durationInFrames,
    ) ??
    candidates.find((item) => selectedSet.has(item.id)) ??
    candidates.find(
      (item) => referenceFrame >= item.from && referenceFrame < item.from + item.durationInFrames,
    ) ??
    candidates[0]!
  )
}

function hasActiveTimeRemap(
  wrapper: TimelineItem,
  keyframesByItemId: Record<string, ItemKeyframes | undefined>,
): boolean {
  if (wrapper.type !== 'composition') return false
  if (wrapper.timeRemap !== undefined) return true
  const entry = keyframesByItemId[wrapper.id]
  return Boolean(
    entry?.properties.some((prop) => prop.property === 'timeRemap' && prop.keyframes.length > 0),
  )
}

function wrapperSpeed(wrapper: TimelineItem): number {
  return typeof wrapper.speed === 'number' && Number.isFinite(wrapper.speed) && wrapper.speed > 0
    ? wrapper.speed
    : 1
}

function wrapperSourceStart(wrapper: TimelineItem): number {
  return typeof wrapper.sourceStart === 'number' && Number.isFinite(wrapper.sourceStart)
    ? wrapper.sourceStart
    : 0
}

function resolveCompositeLocalFrameFromParent(
  parentItems: readonly TimelineItem[],
  parentKeyframesByItemId: Record<string, ItemKeyframes | undefined>,
  compositionId: string,
  compositionDuration: number,
  parentFrame: number,
  selectedItemIds: readonly string[],
  parentFps: number,
  compositionFps: number,
  entryItemId?: string,
): number | null {
  const wrapper =
    (entryItemId
      ? findCompositionEntryItem([...parentItems], compositionId, entryItemId)
      : null) ??
    findSyncedCompositeWrapper(parentItems, compositionId, selectedItemIds, parentFrame)
  if (!wrapper || hasActiveTimeRemap(wrapper, parentKeyframesByItemId)) return null
  if (parentFrame < wrapper.from || parentFrame >= wrapper.from + wrapper.durationInFrames) {
    return null
  }
  const fpsRatio = parentFps > 0 && compositionFps > 0 ? compositionFps / parentFps : 1
  const maxLocal = Math.max(0, Math.round(compositionDuration) - 1)
  const mapped = Math.round(
    wrapperSourceStart(wrapper) + (parentFrame - wrapper.from) * wrapperSpeed(wrapper) * fpsRatio,
  )
  return Math.max(0, Math.min(maxLocal, mapped))
}

function resolveParentFrameFromCompositeLocal(
  parentItems: readonly TimelineItem[],
  parentKeyframesByItemId: Record<string, ItemKeyframes | undefined>,
  compositionId: string,
  localFrame: number,
  selectedItemIds: readonly string[],
  savedParentFrame: number,
  parentFps: number,
  compositionFps: number,
): number | null {
  const wrapper = findSyncedCompositeWrapper(
    parentItems,
    compositionId,
    selectedItemIds,
    savedParentFrame,
  )
  if (!wrapper || hasActiveTimeRemap(wrapper, parentKeyframesByItemId)) return null
  const fpsRatio = parentFps > 0 && compositionFps > 0 ? parentFps / compositionFps : 1
  const maxGlobal = wrapper.from + Math.max(0, wrapper.durationInFrames - 1)
  const mapped = Math.round(
    wrapper.from + ((localFrame - wrapperSourceStart(wrapper)) * fpsRatio) / wrapperSpeed(wrapper),
  )
  return Math.max(wrapper.from, Math.min(maxGlobal, mapped))
}

const MAX_DEPTH = 16

export const useCompositionNavigationStore = create<
  CompositionNavigationState & CompositionNavigationActions
>()((set, get) => ({
  breadcrumbs: [{ compositionId: null, label: 'Main Timeline' }],
  activeCompositionId: null,
  stashStack: [],
  mainHolder: null,
  pendingMotionReturnTab: { captured: false, tabId: null },

  setPendingMotionReturnTab: (tabId) =>
    set({ pendingMotionReturnTab: { captured: true, tabId } }),

  consumePendingMotionReturnTab: () => {
    const current = get().pendingMotionReturnTab
    if (current.captured) {
      set({ pendingMotionReturnTab: { captured: false, tabId: null } })
    }
    return current
  },

  enterComposition: (compositionId, label, entryItemId) => {
    usePlaybackStore.getState().pause()

    const initial = get()
    if (initial.activeCompositionId === compositionId) return
    const openLevel = initial.breadcrumbs.findIndex((b) => b.compositionId === compositionId)
    if (openLevel >= 0) {
      get().navigateTo(openLevel)
      return
    }
    if (!useCompositionsStore.getState().getComposition(compositionId)) return
    // Opened from the Media panel: when the open timeline does not hold it, the path starts again at the open
    // sequence, or at the film when the sequence does not hold it either.
    const isHeldHere = () =>
      findCompositionEntryItem(useItemsStore.getState().items, compositionId, entryItemId) !== null
    if (initial.breadcrumbs.length > 1 && !isHeldHere()) get().navigateTo(0)
    if (get().activeCompositionId !== null && !isHeldHere()) get().resetToRoot()
    if (get().breadcrumbs.length >= MAX_DEPTH) return

    beforeNavigationAbort?.()

    const state = get()
    if (state.breadcrumbs.length >= MAX_DEPTH) return
    if (state.activeCompositionId === compositionId) return
    if (state.breadcrumbs.some((b) => b.compositionId === compositionId)) return

    if (state.activeCompositionId !== null) {
      saveCurrentToComposition(state.activeCompositionId)
    }

    const stash = captureCurrentTimeline(state.activeCompositionId)
    const parentKeyframesByItemId = useKeyframesStore.getState().keyframesByItemId
    const parentSelectedIds = useSelectionStore.getState().selectedItemIds
    const parentFps =
      state.activeCompositionId !== null
        ? (useCompositionsStore.getState().getComposition(state.activeCompositionId)?.fps ??
          useTimelineSettingsStore.getState().fps)
        : useTimelineSettingsStore.getState().fps

    if (!loadComposition(compositionId)) return

    const targetComp = useCompositionsStore.getState().getComposition(compositionId)
    const globalFrame = usePlaybackStore.getState().currentFrame
    const compItem = findCompositionEntryItem(stash.items, compositionId, entryItemId)
    const compDuration =
      targetComp && targetComp.durationInFrames > 0
        ? targetComp.durationInFrames
        : Math.max(
            1,
            useItemsStore.getState().maxItemEndFrame || (compItem?.durationInFrames ?? 1),
          )
    const mappedLocalFrame = resolveCompositeLocalFrameFromParent(
      stash.items,
      parentKeyframesByItemId,
      compositionId,
      compDuration,
      globalFrame,
      parentSelectedIds,
      parentFps,
      targetComp?.fps ?? parentFps,
      compItem?.id ?? entryItemId,
    )
    const savedFrame = useSequencesStore.getState().getSequenceView(tabViewKey(compositionId))?.currentFrame
    const localFrame = mappedLocalFrame ?? savedFrame ?? 0
    usePlaybackStore.getState().setCurrentFrame(localFrame)

    setActiveCompositionId(compositionId)
    sessionContextSync?.(compositionId)
    set({
      breadcrumbs: [
        ...state.breadcrumbs,
        { compositionId, label, ...(compItem?.id && { entryItemId: compItem.id }) },
      ],
      activeCompositionId: compositionId,
      stashStack: [...state.stashStack, stash],
    })
  },

  exitComposition: () => {
    usePlaybackStore.getState().pause()

    const initial = get()
    if (initial.breadcrumbs.length <= 1) return
    if (initial.stashStack.length === 0) return

    beforeNavigationAbort?.()

    const state = get()
    if (state.breadcrumbs.length <= 1) return
    if (state.stashStack.length === 0) return

    if (state.activeCompositionId !== null) {
      saveCurrentToComposition(state.activeCompositionId)
    }

    const stash = state.stashStack[state.stashStack.length - 1]!
    restoreTimeline(stash)

    const newBreadcrumbs = state.breadcrumbs.slice(0, -1)
    const lastEntry = newBreadcrumbs[newBreadcrumbs.length - 1]!

    setActiveCompositionId(lastEntry.compositionId)
    sessionContextSync?.(lastEntry.compositionId)
    set({
      breadcrumbs: newBreadcrumbs,
      activeCompositionId: lastEntry.compositionId,
      stashStack: state.stashStack.slice(0, -1),
    })
  },

  navigateTo: (index) => {
    usePlaybackStore.getState().pause()

    const initial = get()
    if (index < 0 || index >= initial.breadcrumbs.length) return
    if (index === initial.breadcrumbs.length - 1) return

    beforeNavigationAbort?.()

    const state = get()
    if (index < 0 || index >= state.breadcrumbs.length) return
    if (index === state.breadcrumbs.length - 1) return

    if (state.activeCompositionId !== null) {
      saveCurrentToComposition(state.activeCompositionId)
    }

    const levelsToExit = state.breadcrumbs.length - 1 - index
    const targetStash = state.stashStack[state.stashStack.length - levelsToExit]

    if (targetStash) {
      restoreTimeline(targetStash)
    }

    const newBreadcrumbs = state.breadcrumbs.slice(0, index + 1)
    const lastEntry = newBreadcrumbs[newBreadcrumbs.length - 1]!

    setActiveCompositionId(lastEntry.compositionId)
    sessionContextSync?.(lastEntry.compositionId)
    set({
      breadcrumbs: newBreadcrumbs,
      activeCompositionId: lastEntry.compositionId,
      stashStack: state.stashStack.slice(0, state.stashStack.length - levelsToExit),
    })
  },

  resetToRoot: () => {
    usePlaybackStore.getState().pause()
    beforeNavigationAbort?.()

    while (get().breadcrumbs.length > 1) {
      get().exitComposition()
    }

    const state = get()
    if (state.mainHolder) {
      if (state.activeCompositionId !== null) {
        saveCurrentToComposition(state.activeCompositionId)
      }
      restoreTimeline(state.mainHolder)
    }

    setActiveCompositionId(null)
    sessionContextSync?.(null)
    set({
      breadcrumbs: [{ compositionId: null, label: 'Main Timeline' }],
      activeCompositionId: null,
      stashStack: [],
      mainHolder: null,
    })
  },

  switchToSequence: (sequenceId) => {
    usePlaybackStore.getState().pause()

    const initial = get()
    const initialTabId = getActiveTabId(initial.breadcrumbs)
    if (
      initialTabId === sequenceId &&
      (sequenceId === null || initial.mainHolder !== null) &&
      initial.breadcrumbs.length <= 1
    ) {
      return
    }

    beforeNavigationAbort?.()

    const state = get()
    const currentTabId = getActiveTabId(state.breadcrumbs)

    if (currentTabId === sequenceId) {
      if (sequenceId !== null && state.mainHolder === null) {
        const comp = useCompositionsStore.getState().getComposition(sequenceId)
        if (!comp) return
        const mainStash = captureCurrentTimeline(null)
        loadComposition(sequenceId)
        usePlaybackStore.getState().setCurrentFrame(0)
        setActiveCompositionId(sequenceId)
        sessionContextSync?.(sequenceId)
        set({
          breadcrumbs: [{ compositionId: sequenceId, label: comp.name }],
          activeCompositionId: sequenceId,
          stashStack: [],
          mainHolder: mainStash,
        })
        applySequenceView(useSequencesStore.getState().getSequenceView(tabViewKey(sequenceId)))
        return
      }
      if (state.breadcrumbs.length > 1) {
        get().navigateTo(0)
      }
      return
    }

    const outgoingFrame = usePlaybackStore.getState().currentFrame
    const outgoingSelection = useSelectionStore.getState().selectedItemIds
    const outgoingItems = useItemsStore.getState().items
    const outgoingKeyframesByItemId = useKeyframesStore.getState().keyframesByItemId
    const timelineFps = useTimelineSettingsStore.getState().fps
    const outgoingComp =
      currentTabId !== null
        ? useCompositionsStore.getState().getComposition(currentTabId)
        : undefined
    const targetComp =
      sequenceId !== null
        ? useCompositionsStore.getState().getComposition(sequenceId)
        : undefined
    const parentFps = outgoingComp?.fps ?? timelineFps
    const targetDuration =
      targetComp && targetComp.durationInFrames > 0
        ? targetComp.durationInFrames
        : targetComp
          ? targetComp.items.reduce((max, item) => Math.max(max, item.from + item.durationInFrames), 0)
          : 0
    const syncedLocalFrame =
      sequenceId !== null && targetComp
        ? resolveCompositeLocalFrameFromParent(
            outgoingItems,
            outgoingKeyframesByItemId,
            sequenceId,
            Math.max(1, targetDuration),
            outgoingFrame,
            outgoingSelection,
            parentFps,
            targetComp.fps,
          )
        : null

    useSequencesStore.getState().saveSequenceView(tabViewKey(currentTabId), captureSequenceView())

    get().resetToRoot()

    if (sequenceId !== null) {
      const comp = useCompositionsStore.getState().getComposition(sequenceId)
      if (!comp) {
        applySequenceView(useSequencesStore.getState().getSequenceView(tabViewKey(null)))
        return
      }
      const mainStash = captureCurrentTimeline(null)
      loadComposition(sequenceId)
      usePlaybackStore.getState().setCurrentFrame(0)
      setActiveCompositionId(sequenceId)
      sessionContextSync?.(sequenceId)
      set({
        breadcrumbs: [{ compositionId: sequenceId, label: comp.name }],
        activeCompositionId: sequenceId,
        stashStack: [],
        mainHolder: mainStash,
      })
    }

    applySequenceView(useSequencesStore.getState().getSequenceView(tabViewKey(sequenceId)))

    if (syncedLocalFrame !== null) {
      usePlaybackStore.getState().setCurrentFrame(syncedLocalFrame)
    } else if (currentTabId !== null && outgoingComp) {
      const destState = useItemsStore.getState()
      const destComp =
        sequenceId !== null
          ? useCompositionsStore.getState().getComposition(sequenceId)
          : undefined
      const destParentFps = destComp?.fps ?? useTimelineSettingsStore.getState().fps
      const syncedParentFrame = resolveParentFrameFromCompositeLocal(
        destState.items,
        useKeyframesStore.getState().keyframesByItemId,
        currentTabId,
        outgoingFrame,
        useSelectionStore.getState().selectedItemIds,
        usePlaybackStore.getState().currentFrame,
        destParentFps,
        outgoingComp.fps,
      )
      if (syncedParentFrame !== null) {
        usePlaybackStore.getState().setCurrentFrame(syncedParentFrame)
      }
    }
  },
}))
