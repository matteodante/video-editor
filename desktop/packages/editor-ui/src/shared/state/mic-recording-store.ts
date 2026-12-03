import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import type { AudioInputDevice } from '@/_legacy/infrastructure/audio/mic-recorder'

export type MicRecordingStatus = 'idle' | 'requesting' | 'recording' | 'paused' | 'finalizing'

interface MicRecordingState {
  status: MicRecordingStatus
  elapsedMs: number
  level: number
  devices: AudioInputDevice[]
  selectedDeviceId: string | null
  recordStartFrame: number
  error: string | null

  noiseSuppression: boolean
  autoGainControl: boolean
  muteWhileRecording: boolean
  syncOffsetMs: number

  setStatus: (status: MicRecordingStatus) => void
  setElapsedMs: (elapsedMs: number) => void
  setLevel: (level: number) => void
  setDevices: (devices: AudioInputDevice[]) => void
  setSelectedDeviceId: (deviceId: string | null) => void
  setRecordStartFrame: (frame: number) => void
  setError: (error: string | null) => void
  setNoiseSuppression: (value: boolean) => void
  setAutoGainControl: (value: boolean) => void
  setMuteWhileRecording: (value: boolean) => void
  setSyncOffsetMs: (value: number) => void
  reset: () => void
}

export const useMicRecordingStore = create<MicRecordingState>()(
  persist(
    (set) => ({
      status: 'idle',
      elapsedMs: 0,
      level: 0,
      devices: [],
      selectedDeviceId: null,
      recordStartFrame: 0,
      error: null,
      noiseSuppression: true,
      autoGainControl: true,
      muteWhileRecording: true,
      syncOffsetMs: 0,

      setStatus: (status) => set({ status }),
      setElapsedMs: (elapsedMs) => set({ elapsedMs }),
      setLevel: (level) => set({ level }),
      setDevices: (devices) => set({ devices }),
      setSelectedDeviceId: (selectedDeviceId) => set({ selectedDeviceId }),
      setRecordStartFrame: (recordStartFrame) => set({ recordStartFrame }),
      setError: (error) => set({ error }),
      setNoiseSuppression: (noiseSuppression) => set({ noiseSuppression }),
      setAutoGainControl: (autoGainControl) => set({ autoGainControl }),
      setMuteWhileRecording: (muteWhileRecording) => set({ muteWhileRecording }),
      setSyncOffsetMs: (syncOffsetMs) =>
        set({ syncOffsetMs: Math.max(-1000, Math.min(1000, Math.round(syncOffsetMs))) }),
      reset: () =>
        set({ status: 'idle', elapsedMs: 0, level: 0, recordStartFrame: 0, error: null }),
    }),
    {
      name: 'freecut-mic-recording',
      partialize: (state) => ({
        selectedDeviceId: state.selectedDeviceId,
        noiseSuppression: state.noiseSuppression,
        autoGainControl: state.autoGainControl,
        muteWhileRecording: state.muteWhileRecording,
        syncOffsetMs: state.syncOffsetMs,
      }),
    },
  ),
)

export function isMicRecordingActive(status: MicRecordingStatus): boolean {
  return status === 'recording' || status === 'paused'
}
