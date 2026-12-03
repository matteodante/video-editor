import { create } from 'zustand'
import { createLogger } from '@/shared/logging/logger'
import {
  buildLottieAttribution,
  fetchLottieAnimations,
  offsetToCursor,
  type LottieBrowseCategory,
  type LottieFilesAnimation,
} from '../services/lottiefiles-api'
import { useMediaLibraryStore } from '../deps/media-library'

const logger = createLogger('LottieBrowserStore')

export const LOTTIE_PAGE_SIZE = 24

let inFlightController: AbortController | null = null

type LottieBrowserStatus = 'idle' | 'loading' | 'error'

interface LottieBrowserState {
  category: LottieBrowseCategory
  query: string
  page: number
  items: LottieFilesAnimation[]
  status: LottieBrowserStatus
  error: string | null
  hasFetched: boolean
  hasStarted: boolean
  totalCount: number
  importingIds: Set<string>
  importedIds: Set<string>
  failedIds: Set<string>
  requestId: number

  setCategory: (category: LottieBrowseCategory) => void
  setQuery: (query: string) => void
  startBrowsing: () => void
  goToPage: (page: number) => Promise<void>
  refresh: () => Promise<void>
  importAnimation: (animation: LottieFilesAnimation) => Promise<void>
}

function withoutId(set: Set<string>, id: string): Set<string> {
  const next = new Set(set)
  next.delete(id)
  return next
}

export const useLottieBrowserStore = create<LottieBrowserState>()((set, get) => ({
  category: 'featured',
  query: '',
  page: 0,
  items: [],
  status: 'idle',
  error: null,
  hasFetched: false,
  hasStarted: false,
  totalCount: 0,
  importingIds: new Set(),
  importedIds: new Set(),
  failedIds: new Set(),
  requestId: 0,

  setCategory: (category) => {
    if (category === get().category) return
    set({ category })
  },

  setQuery: (query) => {
    if (query === get().query) return
    set({ query })
  },

  startBrowsing: () => {
    if (get().hasStarted) return
    set({ hasStarted: true })
  },

  refresh: async () => {
    await get().goToPage(0)
  },

  goToPage: async (page) => {
    const target = Math.max(0, page)

    inFlightController?.abort()
    const controller = new AbortController()
    inFlightController = controller

    const requestId = get().requestId + 1
    set({ requestId, status: 'loading', error: null })

    const { category, query } = get()
    try {
      const after = target === 0 ? null : offsetToCursor(target * LOTTIE_PAGE_SIZE - 1)
      const result = await fetchLottieAnimations({
        category,
        query,
        after,
        first: LOTTIE_PAGE_SIZE,
        signal: controller.signal,
      })
      if (get().requestId !== requestId) return
      set({
        items: result.items,
        totalCount: result.totalCount,
        page: target,
        status: 'idle',
        hasFetched: true,
      })
    } catch (error) {
      if (controller.signal.aborted) return
      if (get().requestId !== requestId) return
      logger.warn('Failed to load animations', error)
      set({
        status: 'error',
        error: error instanceof Error ? error.message : 'Failed to load animations',
        hasFetched: true,
      })
    }
  },

  importAnimation: async (animation) => {
    const state = get()
    if (state.importingIds.has(animation.id) || state.importedIds.has(animation.id)) return

    set({
      importingIds: new Set(state.importingIds).add(animation.id),
      failedIds: withoutId(state.failedIds, animation.id),
    })

    const markFailed = () =>
      set((current) => ({
        importingIds: withoutId(current.importingIds, animation.id),
        failedIds: new Set(current.failedIds).add(animation.id),
      }))

    try {
      const result = await useMediaLibraryStore.getState().importRemoteLottie({
        url: animation.lottieUrl,
        fileName: animation.name,
        attribution: buildLottieAttribution(animation),
      })
      if (!result) {
        logger.warn('Import returned no media for animation', animation.id)
        markFailed()
        return
      }
      set((current) => ({
        importingIds: withoutId(current.importingIds, animation.id),
        importedIds: new Set(current.importedIds).add(animation.id),
      }))
    } catch (error) {
      logger.warn('Failed to import animation', error)
      markFailed()
    }
  },
}))
