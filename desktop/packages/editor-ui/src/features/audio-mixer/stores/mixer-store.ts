import { create } from 'zustand'
import type { AudioBus } from '@/types/audio'
import type { AutomationMode } from '../model/mixer-model'

/**
 * The mixer's view state. `buses` is a projection of the project's `timeline.audioBuses`, written by
 * project load and session hydration; the rest is UI state that never reaches the project.
 */
interface MixerState {
  buses: AudioBus[]
  panelOpen: boolean
  automationModes: Record<string, AutomationMode>
  /** Root tracks whose automation lanes the timeline draws. */
  visibleLanes: Record<string, boolean>
  /** The clip the channel-mapping dialog is open for. */
  channelMapItemId: string | null
  /** Source channel counts probed for media imported before counts were stored (0 = no audio). */
  probedChannels: Record<string, number>
  /** The strip order of the last telemetry: root tracks, then buses in signal order. */
  signalOrder: string[]
}

interface MixerActions {
  setBuses: (buses: AudioBus[]) => void
  /** A project opened: its buses, and none of the previous project's per-strip view state. */
  resetForProject: (buses: AudioBus[]) => void
  setPanelOpen: (open: boolean) => void
  setAutomationMode: (stripId: string, mode: AutomationMode) => void
  toggleLane: (trackId: string) => void
  openChannelMap: (itemId: string) => void
  closeChannelMap: () => void
  setProbedChannels: (mediaId: string, channels: number) => void
  setSignalOrder: (order: string[]) => void
}

export const useMixerStore = create<MixerState & MixerActions>()((set) => ({
  buses: [],
  panelOpen: false,
  automationModes: {},
  visibleLanes: {},
  channelMapItemId: null,
  probedChannels: {},
  signalOrder: [],
  setBuses: (buses) => set({ buses }),
  resetForProject: (buses) =>
    set({
      buses,
      automationModes: {},
      visibleLanes: {},
      channelMapItemId: null,
      probedChannels: {},
      signalOrder: [],
    }),
  setPanelOpen: (panelOpen) => set({ panelOpen }),
  setAutomationMode: (stripId, mode) =>
    set((state) => ({ automationModes: { ...state.automationModes, [stripId]: mode } })),
  toggleLane: (trackId) =>
    set((state) => ({ visibleLanes: { ...state.visibleLanes, [trackId]: !state.visibleLanes[trackId] } })),
  openChannelMap: (channelMapItemId) => set({ channelMapItemId }),
  closeChannelMap: () => set({ channelMapItemId: null }),
  setProbedChannels: (mediaId, channels) =>
    set((state) => ({ probedChannels: { ...state.probedChannels, [mediaId]: channels } })),
  setSignalOrder: (signalOrder) =>
    set((state) =>
      state.signalOrder.length === signalOrder.length &&
      state.signalOrder.every((id, i) => id === signalOrder[i])
        ? state
        : { signalOrder },
    ),
}))
