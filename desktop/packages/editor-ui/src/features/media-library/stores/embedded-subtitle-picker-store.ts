import { create } from 'zustand'

import type { MediaMetadata } from '@/types/storage'

interface EmbeddedSubtitlePickerState {
  media: MediaMetadata | null
  blob: Blob | null
  errorMessage: string | null
  open: (media: MediaMetadata, blob: Blob) => void
  setError: (message: string | null) => void
  close: () => void
}

export const useEmbeddedSubtitlePickerStore = create<EmbeddedSubtitlePickerState>((set) => ({
  media: null,
  blob: null,
  errorMessage: null,
  open: (media, blob) => set({ media, blob, errorMessage: null }),
  setError: (errorMessage) => set({ errorMessage }),
  close: () => set({ media: null, blob: null, errorMessage: null }),
}))
