import { create } from 'zustand'

export interface IoDragReadout {
  label: string
  x: number
  y: number
}

interface IoRangeReadoutState {
  readout: IoDragReadout | null
  setReadout: (readout: IoDragReadout | null) => void
}

export const useIoRangeReadoutStore = create<IoRangeReadoutState>((set) => ({
  readout: null,
  setReadout: (readout) => set({ readout }),
}))
