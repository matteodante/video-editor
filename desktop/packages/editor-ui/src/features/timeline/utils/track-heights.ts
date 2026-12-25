import { useEditorStore } from '@/shared/state/editor'
import { TRACK_SIZE_PRESET_HEIGHTS } from '../constants'
import { clampTrackHeight } from './track-resize'

const OVERRIDES_KEY_PREFIX = 'editor:trackHeights:'
const PERSIST_DEBOUNCE_MS = 250

let activeProjectId: string | null = null
let overrides = new Map<string, number>()
let persistTimer: ReturnType<typeof setTimeout> | null = null
let autoFitPaneHeights: { video: number; audio: number } | null = null

export interface TrackAutoFitContext {
  readonly kind: 'video' | 'audio'
  readonly sectionTrackCount: number
}

function storageKey(projectId: string): string {
  return `${OVERRIDES_KEY_PREFIX}${projectId}`
}

function writeOverrides(): void {
  if (!activeProjectId) return
  try {
    if (overrides.size === 0) {
      localStorage.removeItem(storageKey(activeProjectId))
      return
    }
    localStorage.setItem(storageKey(activeProjectId), JSON.stringify(Object.fromEntries(overrides)))
  } catch {
    /* noop */
  }
}

function schedulePersist(): void {
  if (persistTimer !== null) return
  persistTimer = setTimeout(() => {
    persistTimer = null
    writeOverrides()
  }, PERSIST_DEBOUNCE_MS)
}

export function flushTrackHeightOverrides(): void {
  if (persistTimer !== null) {
    clearTimeout(persistTimer)
    persistTimer = null
  }
  writeOverrides()
}

function getPresetTrackHeight(): number {
  return TRACK_SIZE_PRESET_HEIGHTS[useEditorStore.getState().trackSizePreset]
}

export function setAutoFitPaneHeights(videoPaneHeight: number, audioPaneHeight: number): boolean {
  const nextVideo = Math.max(0, Math.round(videoPaneHeight))
  const nextAudio = Math.max(0, Math.round(audioPaneHeight))
  if (
    autoFitPaneHeights !== null &&
    autoFitPaneHeights.video === nextVideo &&
    autoFitPaneHeights.audio === nextAudio
  ) {
    return false
  }
  autoFitPaneHeights = nextVideo > 0 || nextAudio > 0 ? { video: nextVideo, audio: nextAudio } : null
  return true
}

export function clearAutoFitPaneHeights(): void {
  autoFitPaneHeights = null
}

export function hasTrackHeightOverride(trackId: string): boolean {
  return overrides.has(trackId)
}

export function resolveTrackHeight(trackId: string, context?: TrackAutoFitContext): number {
  const manual = overrides.get(trackId)
  if (manual !== undefined) return manual

  const presetHeight = getPresetTrackHeight()
  if (useEditorStore.getState().hasExplicitTrackSizePreset) {
    return presetHeight
  }

  if (context && autoFitPaneHeights && context.sectionTrackCount > 0) {
    const paneHeight =
      context.kind === 'video' ? autoFitPaneHeights.video : autoFitPaneHeights.audio
    if (paneHeight > 0) {
      return clampTrackHeight(Math.min(presetHeight, Math.floor(paneHeight / context.sectionTrackCount)))
    }
  }

  return presetHeight
}

/**
 * Strips transient viewport auto-fit heights before saving project.json so a
 * project's persisted track heights only reflect manual overrides or presets.
 */
export function withPersistedTrackHeights<T extends { id: string; height?: number }>(
  tracks: readonly T[],
): T[] {
  return tracks.map((track) => {
    const persisted = resolveTrackHeight(track.id)
    return track.height === persisted ? track : { ...track, height: persisted }
  })
}

export function loadTrackHeightOverrides(projectId: string): void {
  flushTrackHeightOverrides()
  activeProjectId = projectId
  overrides = new Map()

  try {
    const raw = localStorage.getItem(storageKey(projectId))
    if (!raw) return

    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object') return

    for (const [trackId, height] of Object.entries(parsed as Record<string, unknown>)) {
      if (typeof height === 'number' && Number.isFinite(height)) {
        overrides.set(trackId, clampTrackHeight(height))
      }
    }
  } catch {
    /* noop */
  }
}

export function setTrackHeightOverride(trackId: string, height: number): void {
  overrides.set(trackId, clampTrackHeight(height))
  schedulePersist()
}

export function clearTrackHeightOverride(trackId: string): void {
  if (!overrides.delete(trackId)) return
  schedulePersist()
}

export function clearAllTrackHeightOverrides(): void {
  if (overrides.size === 0) return
  overrides.clear()
  schedulePersist()
}
