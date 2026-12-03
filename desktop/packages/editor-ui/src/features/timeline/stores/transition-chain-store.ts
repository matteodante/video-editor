import { create } from 'zustand'
import { useItemsStore } from './items-store'
import { useTransitionsStore } from './transitions-store'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { Transition, ClipTransitionIndex } from '@/types/transition'
import { buildTransitionIndexes, type TransitionIndexes } from '../utils/transition-indexes'

type EnrichedVisualItem = TimelineItem & {
  zIndex: number
  muted: boolean
  trackOrder: number
  trackVisible: boolean
}

interface TransitionChainState {
  transitionsByClipId: Map<string, ClipTransitionIndex>
  transitionsByTrackId: Map<string, Transition[]>
  transitionsById: Map<string, Transition>

  enrichedItemsById: Map<string, EnrichedVisualItem>

  computeVersion: number
}

interface TransitionChainActions {
  recompute: (items: TimelineItem[], transitions: Transition[], tracks: TimelineTrack[]) => void

  getEnrichedItemsForTrack: (trackId: string) => EnrichedVisualItem[]

  getTransitionBetween: (leftClipId: string, rightClipId: string) => Transition | undefined
}

type TransitionChainStore = TransitionChainState & TransitionChainActions

const useTransitionChainStore = create<TransitionChainStore>()((set, get) => ({
  transitionsByClipId: new Map(),
  transitionsByTrackId: new Map(),
  transitionsById: new Map(),
  enrichedItemsById: new Map(),
  computeVersion: 0,

  recompute: (items, transitions, tracks) => {
    const state = get()

    const indexes: TransitionIndexes = buildTransitionIndexes(transitions)

    const enrichedItemsById = new Map<string, EnrichedVisualItem>()
    const maxOrder = Math.max(...tracks.map((t) => t.order ?? 0), 0)

    for (const track of tracks) {
      for (const item of items.filter((i) => i.trackId === track.id)) {
        if (item.type === 'video' || item.type === 'image') {
          enrichedItemsById.set(item.id, {
            ...item,
            zIndex: maxOrder - (track.order ?? 0),
            muted: track.muted ?? false,
            trackOrder: track.order ?? 0,
            trackVisible: track.visible !== false,
          } as EnrichedVisualItem)
        }
      }
    }

    set({
      transitionsByClipId: indexes.transitionsByClipId,
      transitionsByTrackId: indexes.transitionsByTrackId,
      transitionsById: indexes.transitionsById,
      enrichedItemsById,
      computeVersion: state.computeVersion + 1,
    })
  },

  getEnrichedItemsForTrack: (trackId) => {
    const { enrichedItemsById } = get()
    const items: EnrichedVisualItem[] = []
    for (const item of enrichedItemsById.values()) {
      if (item.trackId === trackId) {
        items.push(item)
      }
    }
    return items.sort((a, b) => a.from - b.from)
  },

  getTransitionBetween: (leftClipId, rightClipId) => {
    const { transitionsByClipId } = get()
    const leftIndex = transitionsByClipId.get(leftClipId)
    if (leftIndex?.outgoing && leftIndex.outgoing.rightClipId === rightClipId) {
      return leftIndex.outgoing
    }
    return undefined
  },
}))

export function initTransitionChainSubscription(): () => void {
  const itemsState = useItemsStore.getState()
  const transitions = useTransitionsStore.getState().transitions
  useTransitionChainStore.getState().recompute(itemsState.items, transitions, itemsState.tracks)

  let prevItems = itemsState.items
  let prevTransitions = transitions
  let prevTracks = itemsState.tracks

  const sync = () => {
    const nextItems = useItemsStore.getState().items
    const nextTracks = useItemsStore.getState().tracks
    const nextTransitions = useTransitionsStore.getState().transitions

    if (
      nextItems === prevItems &&
      nextTransitions === prevTransitions &&
      nextTracks === prevTracks
    ) {
      return
    }

    prevItems = nextItems
    prevTransitions = nextTransitions
    prevTracks = nextTracks

    useTransitionChainStore.getState().recompute(nextItems, nextTransitions, nextTracks)
  }

  const unsubscribeItems = useItemsStore.subscribe(sync)
  const unsubscribeTransitions = useTransitionsStore.subscribe(sync)

  return () => {
    unsubscribeItems()
    unsubscribeTransitions()
  }
}
