import type { ProjectMarker } from '@/types/timeline'
import { useMarkersStore, type InOutAutoMark } from '../markers-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveInOutMaxFrame } from '../in-out-bound'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { recordUi, submitTyped } from './shared'
import { sanitizeInOutPoints } from '../../utils/in-out-points'

function toCommandMarkers(markers: readonly ProjectMarker[]) {
  return markers.map((m) => ({
    id: m.id,
    frame: m.frame,
    color: m.color,
    ...(m.label ? { label: m.label } : {}),
  }))
}

function sortMarkers(markers: readonly ProjectMarker[]): ProjectMarker[] {
  return [...markers].sort((a, b) => a.frame - b.frame || a.id.localeCompare(b.id))
}

function commitMarkers(
  commandType: string,
  nextMarkers: ProjectMarker[],
  payload?: Record<string, unknown>,
): void {
  const sorted = sortMarkers(nextMarkers)
  if (!useSessionStore.getState().sessionOpen) {
    recordUi(
      commandType,
      () => {
        useMarkersStore.getState().setMarkers(sorted)
        useTimelineSettingsStore.getState().markDirty()
      },
      payload,
    )
    return
  }
  submitTyped(
    commandType,
    {
      op: 'setMarkers',
      composition_id: getActiveSessionCompositionId(),
      markers: toCommandMarkers(sorted),
    },
    {
      payload,
      optimisticApply: () => {
        useMarkersStore.getState().setMarkers(sorted)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

function commitInOut(
  commandType: string,
  inPoint: number | null,
  outPoint: number | null,
  autoMark: InOutAutoMark,
  payload?: Record<string, unknown>,
): void {
  if (!useSessionStore.getState().sessionOpen) {
    recordUi(
      commandType,
      () => {
        useMarkersStore.getState().setInOutPoints(inPoint, outPoint, autoMark)
        useTimelineSettingsStore.getState().markDirty()
      },
      payload,
    )
    return
  }
  submitTyped(
    commandType,
    {
      op: 'setTimelineInOut',
      composition_id: getActiveSessionCompositionId(),
      in_point: inPoint,
      out_point: outPoint,
      auto_mark: autoMark,
    },
    {
      payload,
      optimisticApply: () => {
        useMarkersStore.getState().setInOutPoints(inPoint, outPoint, autoMark)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function addMarker(frame: number, color = '#3B82F6', label = ''): string {
  const id = crypto.randomUUID()
  const current = useMarkersStore.getState().markers
  const next: ProjectMarker[] = [
    ...current,
    {
      id,
      frame,
      color,
      label,
    },
  ]
  commitMarkers('ADD_MARKER', next, { frame, color, label })
  return id
}

export function addMarkers(added: readonly ProjectMarker[]): void {
  const next = [...useMarkersStore.getState().markers, ...added]
  commitMarkers('ADD_MARKERS', next, { count: added.length })
}

export function updateMarker(id: string, updates: Partial<Omit<ProjectMarker, 'id'>>): void {
  const current = useMarkersStore.getState().markers
  const next = current.map((m) => (m.id === id ? { ...m, ...updates } : m))
  commitMarkers('UPDATE_MARKER', next, { id, updates })
}

export function removeMarker(id: string): void {
  const current = useMarkersStore.getState().markers
  const next = current.filter((m) => m.id !== id)
  commitMarkers('REMOVE_MARKER', next, { id })
}

export function clearAllMarkers(): void {
  commitMarkers('CLEAR_MARKERS', [])
}

export function setInPoint(frame: number): void {
  const { outPoint, autoMark } = useMarkersStore.getState()
  const maxFrame = getActiveInOutMaxFrame()
  const rounded = Math.round(frame)
  const validatedFrame = Math.max(0, Math.min(rounded, Math.max(0, maxFrame - 1)))
  const fillsOut = outPoint === null || validatedFrame >= outPoint
  const nextOut = fillsOut ? maxFrame : outPoint
  const nextAuto: InOutAutoMark = fillsOut || autoMark === 'out' ? 'out' : null
  commitInOut('SET_IN_POINT', validatedFrame, nextOut, nextAuto, { frame })
}

export function setOutPoint(frame: number): void {
  const { inPoint, autoMark } = useMarkersStore.getState()
  const maxFrame = getActiveInOutMaxFrame()
  const validatedFrame = Math.max(1, Math.min(Math.round(frame), maxFrame))
  const fillsIn = inPoint === null || validatedFrame <= inPoint
  const nextIn = fillsIn ? 0 : inPoint
  const nextAuto: InOutAutoMark = fillsIn || autoMark === 'in' ? 'in' : null
  commitInOut('SET_OUT_POINT', nextIn, validatedFrame, nextAuto, { frame })
}

export function clearInPoint(): void {
  const { outPoint, autoMark } = useMarkersStore.getState()
  commitInOut('SET_IN_POINT', null, outPoint, autoMark === 'in' ? null : autoMark, { frame: null })
}

export function clearOutPoint(): void {
  const { inPoint, autoMark } = useMarkersStore.getState()
  commitInOut('SET_OUT_POINT', inPoint, null, autoMark === 'out' ? null : autoMark, { frame: null })
}

export function setInOutPoints(
  inPoint: number | null,
  outPoint: number | null,
  options?: { keepAutoMark?: boolean },
): void {
  const sanitized = sanitizeInOutPoints({
    inPoint,
    outPoint,
    maxFrame: getActiveInOutMaxFrame(),
  })
  const nextAuto: InOutAutoMark = options?.keepAutoMark ? useMarkersStore.getState().autoMark : null
  commitInOut('SET_IN_OUT_POINTS', sanitized.inPoint, sanitized.outPoint, nextAuto, {
    inPoint: sanitized.inPoint,
    outPoint: sanitized.outPoint,
  })
}

export function clearInOutPoints(): void {
  commitInOut('CLEAR_IN_OUT_POINTS', null, null, null)
}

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
  store.setInOutPoints(
    sanitized.inPoint,
    sanitized.outPoint,
    options?.keepAutoMark ? store.autoMark : null,
  )
}
