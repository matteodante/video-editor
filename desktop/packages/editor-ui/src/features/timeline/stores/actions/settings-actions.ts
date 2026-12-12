import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useMarkersStore } from '../markers-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { submitTyped } from './shared'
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

export function clearTimeline(): void {
  submitTyped(
    'CLEAR_TIMELINE',
    {
      op: 'setTracks',
      composition_id: getActiveSessionCompositionId(),
      tracks_json: '[]',
      prune_orphans: true,
    },
    {
      optimisticApply: () => {
        useItemsStore.getState().setItems([])
        useItemsStore.getState().setTracks([])
        useTransitionsStore.getState().setTransitions([])
        useKeyframesStore.getState().setKeyframes([])
        useMarkersStore.getState().setMarkers([])
        useMarkersStore.getState().clearInOutPoints()
        useTimelineSettingsStore.getState().markClean()
      },
    },
  )

  useSessionStore.getState().clearHistory()
}

export function markDirty(): void {
  useTimelineSettingsStore.getState().markDirty()
}

export function markClean(): void {
  useTimelineSettingsStore.getState().markClean()
}
