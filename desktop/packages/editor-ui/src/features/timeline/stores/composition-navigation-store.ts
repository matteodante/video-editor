import { create } from 'zustand'
import { compositionFrameMap, type MainPreview } from '@/shared/state/preview-bridge/main-preview'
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
  fps: number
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
import { useCompositionsStore, type SubComposition } from './compositions-store'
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

function applySequenceView(view: SequenceViewState | undefined, restoredFrame?: number): void {
  if (view) {
    useZoomStore.getState().setZoomLevelSynchronized(view.zoomLevel)
    useTimelineSettingsStore.getState().setScrollPosition(view.scrollPosition)
    usePlaybackStore.getState().setCurrentFrame(restoredFrame ?? view.currentFrame)
    useSelectionStore.getState().selectItems(view.selectedItemIds)
  } else {
    useZoomStore.getState().setZoomLevelSynchronized(1)
    useTimelineSettingsStore.getState().setScrollPosition(0)
  }
}

function captureCurrentTimeline(compositionId: string | null): StashedTimeline {
  const markersState = useMarkersStore.getState()
  return {
    compositionId,
    fps: useTimelineSettingsStore.getState().fps,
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

function restoreTimeline(stash: StashedTimeline, frame = stash.currentFrame) {
  useTimelineSettingsStore.getState().setFps(stash.fps)
  useItemsStore.getState().setItems(stash.items)
  useItemsStore.getState().setTracks(stash.tracks)
  useTransitionsStore.getState().setTransitions(stash.transitions)
  useKeyframesStore.getState().setKeyframes(stash.keyframes)
  useSelectionStore.getState().clearSelection()
  usePlaybackStore.getState().setCurrentFrame(frame)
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

  useTimelineSettingsStore.getState().setFps(subComp.fps)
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

function frameMapFor(
  wrapper: TimelineItem | null,
  parentFps: number,
  child: SubComposition | undefined,
  keyframes: ItemKeyframes[],
): MainPreview | null {
  if (!wrapper || !child) return null
  const durationInFrames = child.durationInFrames > 0
    ? child.durationInFrames
    : child.items.reduce((max, item) => Math.max(max, item.from + item.durationInFrames), 1)
  return compositionFrameMap(wrapper, parentFps, { fps: child.fps, durationInFrames }, keyframes)
}

function localFrameAt(map: MainPreview | null, frame: number): number | null {
  return map && frame >= map.first && frame < map.end ? map.toLocal(frame) : null
}

function parentFrameAt(map: MainPreview | null, savedFrame: number, localFrame: number): number {
  // At lower child rates several parent frames show the same picture. Avoid jumping on a round trip.
  const original = localFrameAt(map, savedFrame)
  return map && original !== null && localFrame !== original ? map.toMain(localFrame) : savedFrame
}

function frameAtLevel(state: CompositionNavigationState, index: number): number {
  let frame = usePlaybackStore.getState().currentFrame
  for (let i = state.stashStack.length - 1; i >= index; i--) {
    const parent = state.stashStack[i]!
    const entry = state.breadcrumbs[i + 1]
    const child = entry?.compositionId && useCompositionsStore.getState().getComposition(entry.compositionId)
    const wrapper = parent.items.find(item => item.id === entry?.entryItemId)
    const map = child && wrapper?.compositionId === child.id
      ? frameMapFor(wrapper, parent.fps, child, parent.keyframes)
      : null
    frame = parentFrameAt(map, parent.currentFrame, frame)
  }
  return frame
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
    const compItem = entryItemId
      ? findCompositionEntryItem(stash.items, compositionId, entryItemId)
      : findSyncedCompositeWrapper(
          stash.items, compositionId, useSelectionStore.getState().selectedItemIds, stash.currentFrame,
        )
    const child = useCompositionsStore.getState().getComposition(compositionId)
    const map = frameMapFor(compItem, stash.fps, child, stash.keyframes)
    const mappedLocalFrame = localFrameAt(map, stash.currentFrame)
    if (!loadComposition(compositionId)) return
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

  exitComposition: () => get().navigateTo(get().breadcrumbs.length - 2),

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
      restoreTimeline(targetStash, frameAtLevel(state, index))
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
    const targetComp = sequenceId !== null
      ? useCompositionsStore.getState().getComposition(sequenceId)
      : undefined
    // Promoting a breadcrumb to its own tab keeps the playhead in that sequence's time base.
    const promoting = sequenceId === state.activeCompositionId
    const wrapper = targetComp && !promoting
      ? findSyncedCompositeWrapper(
          useItemsStore.getState().items,
          targetComp.id,
          useSelectionStore.getState().selectedItemIds,
          outgoingFrame,
        )
      : null
    const map = frameMapFor(
      wrapper,
      useTimelineSettingsStore.getState().fps,
      targetComp,
      useKeyframesStore.getState().keyframes,
    )
    const syncedLocalFrame = promoting ? outgoingFrame : localFrameAt(map, outgoingFrame)

    // Save the tab in its own time base, even when leaving it from a nested breadcrumb.
    if (state.breadcrumbs.length > 1) get().navigateTo(0)
    const tabFrame = usePlaybackStore.getState().currentFrame
    const outgoingComp = currentTabId !== null
      ? useCompositionsStore.getState().getComposition(currentTabId)
      : undefined
    useSequencesStore.getState().saveSequenceView(tabViewKey(currentTabId), captureSequenceView())

    get().resetToRoot()

    if (sequenceId !== null) {
      const comp = useCompositionsStore.getState().getComposition(sequenceId)
      if (!comp) {
        applySequenceView(useSequencesStore.getState().getSequenceView(tabViewKey(null)), state.mainHolder?.currentFrame)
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

    // The projected root stash also follows FPS changes made while another tab is open.
    applySequenceView(
      useSequencesStore.getState().getSequenceView(tabViewKey(sequenceId)),
      sequenceId === null ? state.mainHolder?.currentFrame : undefined,
    )

    if (syncedLocalFrame !== null) {
      usePlaybackStore.getState().setCurrentFrame(syncedLocalFrame)
    } else if (currentTabId !== null && outgoingComp) {
      const parentFrame = usePlaybackStore.getState().currentFrame
      const parentWrapper = findSyncedCompositeWrapper(
        useItemsStore.getState().items,
        currentTabId,
        useSelectionStore.getState().selectedItemIds,
        parentFrame,
      )
      const parentMap = frameMapFor(
        parentWrapper,
        useTimelineSettingsStore.getState().fps,
        outgoingComp,
        useKeyframesStore.getState().keyframes,
      )
      usePlaybackStore.getState().setCurrentFrame(parentFrameAt(parentMap, parentFrame, tabFrame))
    }
  },
}))
