import { create } from 'zustand'
import type {
  TransitionPresentation,
  TransitionTiming,
  WipeDirection,
  SlideDirection,
  FlipDirection,
} from '@/types/transition'
import type { TimelineItem } from '@/types/timeline'

interface TransitionClipboard {
  presentation: TransitionPresentation
  direction?: WipeDirection | SlideDirection | FlipDirection
  timing: TransitionTiming
  durationInFrames: number
}

interface ItemsClipboard {
  items: Omit<TimelineItem, 'id'>[]
  referenceFrame: number
  copyType: 'cut' | 'copy'
  originalIds: string[]
}

interface ClipboardState {
  transitionClipboard: TransitionClipboard | null
  itemsClipboard: ItemsClipboard | null
}

interface ClipboardActions {
  copyTransition: (data: TransitionClipboard) => void
  clearTransitionClipboard: () => void
  hasTransitionClipboard: () => boolean
  copyItems: (items: TimelineItem[], referenceFrame: number, copyType: 'cut' | 'copy') => void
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

  copyItems: (items, referenceFrame, copyType) => {
    if (items.length === 0) return

    const minFrom = Math.min(...items.map((item) => item.from))

    const serializedItems = items.map((item) => {
      // eslint-disable-next-line @typescript-eslint/no-unused-vars
      const { id, ...rest } = item
      return {
        ...rest,
        from: item.from - minFrom,
      }
    })

    set({
      itemsClipboard: {
        items: serializedItems,
        referenceFrame,
        copyType,
        originalIds: items.map((item) => item.id),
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
