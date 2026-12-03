import type { ProjectMarker } from '@/types/timeline'
import { useMarkersStore } from '../markers-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveInOutMaxFrame } from '../in-out-bound'
import { execute } from './shared'
import { sanitizeInOutPoints } from '../../utils/in-out-points'

export function addMarker(frame: number, color?: string, label?: string): void {
  execute(
    'ADD_MARKER',
    () => {
      useMarkersStore.getState().addMarker(frame, color, label)
      useTimelineSettingsStore.getState().markDirty()
    },
    { frame, color, label },
  )
}

export function updateMarker(id: string, updates: Partial<Omit<ProjectMarker, 'id'>>): void {
  execute(
    'UPDATE_MARKER',
    () => {
      useMarkersStore.getState().updateMarker(id, updates)
      useTimelineSettingsStore.getState().markDirty()
    },
    { id, updates },
  )
}

export function removeMarker(id: string): void {
  execute(
    'REMOVE_MARKER',
    () => {
      useMarkersStore.getState().removeMarker(id)
      useTimelineSettingsStore.getState().markDirty()
    },
    { id },
  )
}

export function clearAllMarkers(): void {
  execute('CLEAR_MARKERS', () => {
    useMarkersStore.getState().clearAllMarkers()
    useTimelineSettingsStore.getState().markDirty()
  })
}

export function setInPoint(frame: number): void {
  execute(
    'SET_IN_POINT',
    () => {
      const outPoint = useMarkersStore.getState().outPoint
      const maxFrame = getActiveInOutMaxFrame()

      const validatedFrame = Math.max(0, Math.min(frame, maxFrame))

      if (outPoint === null) {
        useMarkersStore.getState().setOutPoint(maxFrame)
      }

      if (outPoint !== null && validatedFrame >= outPoint) {
        useMarkersStore.getState().setOutPoint(maxFrame)
      }

      useMarkersStore.getState().setInPoint(validatedFrame)
      useTimelineSettingsStore.getState().markDirty()
    },
    { frame },
  )
}

export function setOutPoint(frame: number): void {
  execute(
    'SET_OUT_POINT',
    () => {
      const inPoint = useMarkersStore.getState().inPoint
      const maxFrame = getActiveInOutMaxFrame()

      const validatedFrame = Math.max(1, Math.min(frame, maxFrame))

      if (inPoint === null) {
        useMarkersStore.getState().setInPoint(0)
      }

      if (inPoint !== null && validatedFrame <= inPoint) {
        useMarkersStore.getState().setInPoint(0)
      }

      useMarkersStore.getState().setOutPoint(validatedFrame)
      useTimelineSettingsStore.getState().markDirty()
    },
    { frame },
  )
}

export function clearInOutPoints(): void {
  execute('CLEAR_IN_OUT_POINTS', () => {
    useMarkersStore.getState().clearInOutPoints()
    useTimelineSettingsStore.getState().markDirty()
  })
}

export function setInOutPointsWithoutHistory(
  inPoint: number | null,
  outPoint: number | null,
): void {
  const sanitized = sanitizeInOutPoints({
    inPoint,
    outPoint,
    maxFrame: getActiveInOutMaxFrame(),
  })
  useMarkersStore.getState().setInOutPoints(sanitized.inPoint, sanitized.outPoint)
}
