import { create, type StoreApi, type UseBoundStore } from 'zustand'
import type { PaletteEntry } from '../deps/analysis'

export type SceneBrowserSortMode = 'relevance' | 'time' | 'name'
export type SceneBrowserViewMode = 'list' | 'grid'

interface SceneBrowserReference {
  sceneId: string
  label: string
  palette: PaletteEntry[]
}

interface SceneBrowserState {
  open: boolean
  query: string
  scope: string | null
  sortMode: SceneBrowserSortMode
  focusNonce: number
  reference: SceneBrowserReference | null
  colorMode: boolean
  viewMode: SceneBrowserViewMode
}

interface SceneBrowserActions {
  openBrowser: (options?: { mediaId?: string | null; focus?: boolean }) => void
  closeBrowser: () => void
  toggleBrowser: () => void
  setQuery: (query: string) => void
  setScope: (scope: string | null) => void
  setSortMode: (mode: SceneBrowserSortMode) => void
  requestFocus: () => void
  setReference: (reference: SceneBrowserReference | null) => void
  setColorMode: (colorMode: boolean) => void
  setViewMode: (viewMode: SceneBrowserViewMode) => void
  reset: () => void
}

const INITIAL_STATE: SceneBrowserState = {
  open: false,
  query: '',
  scope: null,
  sortMode: 'relevance',
  focusNonce: 0,
  reference: null,
  colorMode: false,
  viewMode: 'list',
}

type SceneBrowserStoreApi = UseBoundStore<StoreApi<SceneBrowserState & SceneBrowserActions>>

declare global {
  var __FREECUT_SCENE_BROWSER_STORE__: SceneBrowserStoreApi | undefined
}

const hotStore = import.meta.env.DEV ? globalThis.__FREECUT_SCENE_BROWSER_STORE__ : undefined

const sceneBrowserStore: SceneBrowserStoreApi =
  hotStore ??
  create<SceneBrowserState & SceneBrowserActions>((set) => ({
    ...INITIAL_STATE,

    openBrowser: (options) =>
      set((state) => ({
        open: true,
        scope: options?.mediaId !== undefined ? options.mediaId : state.scope,
        focusNonce: options?.focus === false ? state.focusNonce : state.focusNonce + 1,
      })),

    closeBrowser: () => set({ open: false }),

    toggleBrowser: () =>
      set((state) => ({
        open: !state.open,
        focusNonce: !state.open ? state.focusNonce + 1 : state.focusNonce,
      })),

    setQuery: (query) => set({ query }),

    setScope: (scope) => set({ scope }),

    setSortMode: (sortMode) => set({ sortMode }),

    requestFocus: () => set((state) => ({ focusNonce: state.focusNonce + 1 })),

    setReference: (reference) => set({ reference }),

    setViewMode: (viewMode) => set({ viewMode }),

    setColorMode: (colorMode) =>
      set((state) => ({
        colorMode,
        reference: colorMode ? state.reference : null,
        query: colorMode ? '' : state.query,
      })),

    reset: () => set(INITIAL_STATE),
  }))

if (import.meta.env.DEV) {
  globalThis.__FREECUT_SCENE_BROWSER_STORE__ = sceneBrowserStore
}

export const useSceneBrowserStore = sceneBrowserStore
