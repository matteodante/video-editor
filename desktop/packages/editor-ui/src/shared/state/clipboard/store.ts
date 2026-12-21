import { create } from 'zustand'
import type {
  TransitionPresentation,
  TransitionTiming,
  WipeDirection,
  SlideDirection,
  FlipDirection,
} from '@/types/transition'
import type { TimelineItem } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'

interface TransitionClipboard {
  presentation: TransitionPresentation
  direction?: WipeDirection | SlideDirection | FlipDirection
  timing: TransitionTiming
  durationInFrames: number
}

export interface ItemsClipboard {
  items: TimelineItem[]
  referenceFrame: number
  copyType: 'cut' | 'copy'
  keyframes: ItemKeyframes[]
}

interface ClipboardState {
  transitionClipboard: TransitionClipboard | null
  itemsClipboard: ItemsClipboard | null
}

interface ClipboardActions {
  copyTransition: (data: TransitionClipboard) => void
  clearTransitionClipboard: () => void
  hasTransitionClipboard: () => boolean
  copyItems: (
    items: TimelineItem[],
    referenceFrame: number,
    copyType: 'cut' | 'copy',
    keyframesByItemId?: Readonly<Record<string, ItemKeyframes>>,
  ) => void
  clearItemsClipboard: () => void
  hasItemsClipboard: () => boolean
}

type ClipboardStore = ClipboardState & ClipboardActions

export const useClipboardStore = create<ClipboardStore>((set, get) => ({
  transitionClipboard: null,
  itemsClipboard: null,

  copyTransition: (data) => {
    set({ transitionClipboard: data })
  },

  clearTransitionClipboard: () => {
    set({ transitionClipboard: null })
  },

  hasTransitionClipboard: () => {
    return get().transitionClipboard !== null
  },

  copyItems: (items, referenceFrame, copyType, keyframesByItemId) => {
    if (items.length === 0) return

    const minFrom = Math.min(...items.map((item) => item.from))

    // Keep source IDs for references between copied layers. Paste assigns fresh IDs.
    const keyframes = items.flatMap((item) => {
      const animation = keyframesByItemId?.[item.id]
      return animation ? [structuredClone(animation)] : []
    })

    set({
      itemsClipboard: {
        items: items.map((item) => ({ ...item, from: item.from - minFrom })),
        referenceFrame,
        copyType,
        keyframes,
      },
    })
  },

  clearItemsClipboard: () => {
    set({ itemsClipboard: null })
  },

  hasItemsClipboard: () => {
    return get().itemsClipboard !== null
  },
}))
