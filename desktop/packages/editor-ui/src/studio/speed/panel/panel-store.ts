import { create } from 'zustand'

interface SpeedCurvePanelState {
  readonly itemId: string | null
  open: (itemId: string) => void
  close: () => void
}

export const useSpeedCurvePanelStore = create<SpeedCurvePanelState>((set) => ({
  itemId: null,
  open: (itemId) => set({ itemId }),
  close: () => set({ itemId: null }),
}))
