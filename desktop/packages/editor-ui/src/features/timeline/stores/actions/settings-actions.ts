import { useTimelineSettingsStore } from '../timeline-settings-store'
import { emitUiSound } from '@/shared/ui/ui-sound'

export function toggleSnap(): void {
  useTimelineSettingsStore.getState().toggleSnap()
  emitUiSound(useTimelineSettingsStore.getState().snapEnabled ? 'toggleOn' : 'toggleOff')
}

export function toggleAudioSkimming(): void {
  useTimelineSettingsStore.getState().toggleAudioSkimming()
  emitUiSound(useTimelineSettingsStore.getState().audioSkimmingEnabled ? 'toggleOn' : 'toggleOff')
}

export function setScrollPosition(position: number): void {
  useTimelineSettingsStore.getState().setScrollPosition(position)
}

export function markDirty(): void {
  useTimelineSettingsStore.getState().markDirty()
}

