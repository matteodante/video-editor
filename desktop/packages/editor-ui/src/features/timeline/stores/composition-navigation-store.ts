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
}

interface CompositionNavigationState {
  breadcrumbs: CompositionBreadcrumb[]
  activeCompositionId: string | null
  stashStack: StashedTimeline[]
  mainHolder: StashedTimeline | null
}

interface CompositionNavigationActions {
  enterComposition: (compositionId: string, label: string, entryItemId?: string) => void
  exitComposition: () => void
  navigateTo: (index: number) => void
  resetToRoot: () => void
  switchToSequence: (sequenceId: string | null) => void
}

import { useItemsStore } from './items-store'
import { useTransitionsStore } from './transitions-store'
import { useKeyframesStore } from './keyframes-store'
import { useCompositionsStore } from './compositions-store'
import { useMarkersStore } from './markers-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useZoomStore } from './zoom-store'
import { useTimelineCommandStore, ROOT_HISTORY_CONTEXT } from './timeline-command-store'
import { useSequencesStore, type SequenceViewState } from './sequences-store'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { setActiveCompositionId } from './composition-navigation-active'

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
  useMarkersStore.getState().setInOutPoints(stash.inPoint, stash.outPoint)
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
  useMarkersStore.getState().setInOutPoints(subComp.inPoint ?? null, subComp.outPoint ?? null)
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

const MAX_DEPTH = 16

export const useCompositionNavigationStore = create<
  CompositionNavigationState & CompositionNavigationActions
>()((set, get) => ({
  breadcrumbs: [{ compositionId: null, label: 'Main Timeline' }],
  activeCompositionId: null,
  stashStack: [],
  mainHolder: null,

  enterComposition: (compositionId, label, entryItemId) => {
    usePlaybackStore.getState().pause()

    const state = get()

    if (state.breadcrumbs.length >= MAX_DEPTH) return

    if (state.activeCompositionId === compositionId) return

    if (state.breadcrumbs.some((b) => b.compositionId === compositionId)) return

    if (state.activeCompositionId !== null) {
      saveCurrentToComposition(state.activeCompositionId)
    }

    const stash = captureCurrentTimeline(state.activeCompositionId)

    if (!loadComposition(compositionId)) return

    const globalFrame = usePlaybackStore.getState().currentFrame
    const compItem = findCompositionEntryItem(stash.items, compositionId, entryItemId)
    let localFrame = 0
    if (compItem) {
      const relativeFrame = globalFrame - compItem.from
      if (relativeFrame >= 0 && relativeFrame < compItem.durationInFrames) {
        localFrame = relativeFrame
      }
    }
    usePlaybackStore.getState().setCurrentFrame(localFrame)

    setActiveCompositionId(compositionId)
    useTimelineCommandStore.getState().setActiveContext(compositionId)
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
    useTimelineCommandStore.getState().setActiveContext(lastEntry.compositionId)
    set({
      breadcrumbs: newBreadcrumbs,
      activeCompositionId: lastEntry.compositionId,
      stashStack: state.stashStack.slice(0, -1),
    })
  },

  navigateTo: (index) => {
    usePlaybackStore.getState().pause()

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
    useTimelineCommandStore.getState().setActiveContext(lastEntry.compositionId)
    set({
      breadcrumbs: newBreadcrumbs,
      activeCompositionId: lastEntry.compositionId,
      stashStack: state.stashStack.slice(0, state.stashStack.length - levelsToExit),
    })
  },

  resetToRoot: () => {
    usePlaybackStore.getState().pause()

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
    useTimelineCommandStore.getState().setActiveContext(null)
    set({
      breadcrumbs: [{ compositionId: null, label: 'Main Timeline' }],
      activeCompositionId: null,
      stashStack: [],
      mainHolder: null,
    })
  },

  switchToSequence: (sequenceId) => {
    usePlaybackStore.getState().pause()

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
        useTimelineCommandStore.getState().setActiveContext(sequenceId)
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
      useTimelineCommandStore.getState().setActiveContext(sequenceId)
      set({
        breadcrumbs: [{ compositionId: sequenceId, label: comp.name }],
        activeCompositionId: sequenceId,
        stashStack: [],
        mainHolder: mainStash,
      })
    }

    applySequenceView(useSequencesStore.getState().getSequenceView(tabViewKey(sequenceId)))
  },
}))
