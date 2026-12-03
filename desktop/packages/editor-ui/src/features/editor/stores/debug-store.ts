import { create } from 'zustand'

interface DebugState {
  showVideoDebugOverlay: boolean
  setShowVideoDebugOverlay: (show: boolean) => void
  toggleVideoDebugOverlay: () => void
  showPreviewPerfPanel: boolean
  setShowPreviewPerfPanel: (show: boolean) => void
  togglePreviewPerfPanel: () => void
  debugPanelOpen: boolean
  setDebugPanelOpen: (open: boolean) => void
  toggleDebugPanel: () => void
}

export const useDebugStore = create<DebugState>((set) => ({
  showVideoDebugOverlay: false,
  setShowVideoDebugOverlay: (show) => set({ showVideoDebugOverlay: show }),
  toggleVideoDebugOverlay: () =>
    set((s) => ({ showVideoDebugOverlay: !s.showVideoDebugOverlay })),
  showPreviewPerfPanel: false,
  setShowPreviewPerfPanel: (show) => set({ showPreviewPerfPanel: show }),
  togglePreviewPerfPanel: () => set((s) => ({ showPreviewPerfPanel: !s.showPreviewPerfPanel })),
  debugPanelOpen: false,
  setDebugPanelOpen: (open) => set({ debugPanelOpen: open }),
  toggleDebugPanel: () => set((s) => ({ debugPanelOpen: !s.debugPanelOpen })),
}))
