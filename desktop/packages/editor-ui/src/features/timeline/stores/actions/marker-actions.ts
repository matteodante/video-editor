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

/**
 * Sets the In as a user mark. A missing Out, or one the new In crosses, is filled
 * with the timeline end and recorded as an automatic mark.
 */
export function setInPoint(frame: number): void {
  execute(
    'SET_IN_POINT',
    () => {
      const { outPoint, autoMark } = useMarkersStore.getState()
      const maxFrame = getActiveInOutMaxFrame()

      const validatedFrame = Math.max(0, Math.min(frame, maxFrame))
      const fillsOut = outPoint === null || validatedFrame >= outPoint

      useMarkersStore
        .getState()
        .setInOutPoints(
          validatedFrame,
          fillsOut ? maxFrame : outPoint,
          fillsOut || autoMark === 'out' ? 'out' : null,
        )
      useTimelineSettingsStore.getState().markDirty()
    },
    { frame },
  )
}

/**
 * Sets the Out as a user mark. A missing In, or one the new Out crosses, is filled
 * with frame 0 and recorded as an automatic mark.
 */
export function setOutPoint(frame: number): void {
  execute(
    'SET_OUT_POINT',
    () => {
      const { inPoint, autoMark } = useMarkersStore.getState()
      const maxFrame = getActiveInOutMaxFrame()

      const validatedFrame = Math.max(1, Math.min(frame, maxFrame))
      const fillsIn = inPoint === null || validatedFrame <= inPoint

      useMarkersStore
        .getState()
        .setInOutPoints(
          fillsIn ? 0 : inPoint,
          validatedFrame,
          fillsIn || autoMark === 'in' ? 'in' : null,
        )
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

/**
 * Sets both marks without a history entry. A range the user drags makes both
 * marks user marks; `keepAutoMark` keeps the automatic flag for a clamp that only
 * pulls the existing marks back inside the timeline.
 */
export function setInOutPointsWithoutHistory(
  inPoint: number | null,
  outPoint: number | null,
  options?: { keepAutoMark?: boolean },
): void {
  const sanitized = sanitizeInOutPoints({
    inPoint,
    outPoint,
    maxFrame: getActiveInOutMaxFrame(),
  })
  const store = useMarkersStore.getState()
  store.setInOutPoints(sanitized.inPoint, sanitized.outPoint, options?.keepAutoMark ? store.autoMark : null)
}
