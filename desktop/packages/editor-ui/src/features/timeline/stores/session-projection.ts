import type { TimelineItem, TimelineTrack, ProjectMarker } from '@/types/timeline'
import type { ShadowPendingClean, ShadowPiece, ShadowRemoval } from '@/types/extensions-data'
import type { Transition } from '@/types/transition'
import type { ItemKeyframes } from '@/types/keyframe'
import type { AudioBus, AudioEqSettings } from '@/types/audio'
import type { CompositionEditorKind, ProjectResolution } from '@/types/project'
import { useItemsStore } from './items-store'
import { useTransitionsStore } from './transitions-store'
import { useKeyframesStore } from './keyframes-store'
import { useMarkersStore, type InOutAutoMark } from './markers-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useCompositionsStore, type SubComposition } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useMixerStore } from '@/features/timeline/deps/audio-mixer-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { sanitizeInOutPoints } from '../utils/in-out-points'
import { getActiveInOutMaxFrame } from './in-out-bound'
import {
  canonical21ToUiKeyframes,
  computeMinimalSessionPatch,
  uiKeyframesToCanonical21,
  type SessionPatchOp,
} from './session-patch'

export { canonical21ToUiKeyframes, uiKeyframesToCanonical21 }
export type { SessionPatchOp }

interface ShadowPendingOverlay {
  keptByAttemptId: Map<string, ShadowPendingClean>
  clearedAttemptIds: Set<string>
}

interface ShadowRuntimeState {
  projectId: string | null
  pieceSrcByPath: Map<string, string>
  pendingByItemId: Map<string, ShadowPendingOverlay>
}

const shadowRuntime: ShadowRuntimeState = {
  projectId: null,
  pieceSrcByPath: new Map(),
  pendingByItemId: new Map(),
}

export function resetShadowRuntimeMeta(): void {
  shadowRuntime.projectId = null
  shadowRuntime.pieceSrcByPath.clear()
  shadowRuntime.pendingByItemId.clear()
}

function shadowRuntimeMatchesProject(projectId: string | null): boolean {
  return shadowRuntime.projectId === null || projectId === null || shadowRuntime.projectId === projectId
}

function syncShadowRuntimeProject(): void {
  const currentProjectId = useProjectStore.getState().currentProject?.id ?? null
  if (
    shadowRuntime.projectId !== null &&
    currentProjectId !== null &&
    shadowRuntime.projectId !== currentProjectId
  ) {
    resetShadowRuntimeMeta()
  }
  if (currentProjectId !== null) shadowRuntime.projectId = currentProjectId
}

function pendingOverlayFor(itemId: string): ShadowPendingOverlay {
  let overlay = shadowRuntime.pendingByItemId.get(itemId)
  if (!overlay) {
    overlay = { keptByAttemptId: new Map(), clearedAttemptIds: new Set() }
    shadowRuntime.pendingByItemId.set(itemId, overlay)
  }
  return overlay
}

export function recordShadowPieceSource(path: string, src: string): void {
  if (!path || !src) return
  syncShadowRuntimeProject()
  shadowRuntime.pieceSrcByPath.set(path, src)
}

export function recordShadowPendingKeep(itemId: string, pending: ShadowPendingClean): void {
  syncShadowRuntimeProject()
  const overlay = pendingOverlayFor(itemId)
  overlay.clearedAttemptIds.delete(pending.attemptId)
  overlay.keptByAttemptId.set(pending.attemptId, pending)
}

export function recordShadowPendingDrop(itemId: string, attemptId: string): void {
  syncShadowRuntimeProject()
  const overlay = pendingOverlayFor(itemId)
  overlay.keptByAttemptId.delete(attemptId)
  overlay.clearedAttemptIds.add(attemptId)
}

function isFullProjectHydrationReset(
  state: ReturnType<typeof useMixerStore.getState>,
  prev: ReturnType<typeof useMixerStore.getState>,
): boolean {
  return (
    state.automationModes !== prev.automationModes &&
    state.visibleLanes !== prev.visibleLanes &&
    state.probedChannels !== prev.probedChannels
  )
}

useProjectStore.subscribe((state, prev) => {
  if (state.currentProject?.id !== prev.currentProject?.id) {
    resetShadowRuntimeMeta()
  }
})

useMixerStore.subscribe((state, prev) => {
  if (isFullProjectHydrationReset(state, prev)) {
    resetShadowRuntimeMeta()
  }
})

function collectLiveShadowItems(): TimelineItem[] {
  const nav = useCompositionNavigationStore.getState()
  const compositions = useCompositionsStore.getState().compositions
  const activeItems = useItemsStore.getState().items
  const items: TimelineItem[] = []
  for (const comp of compositions) {
    for (const item of comp.items) items.push(item)
  }
  if (nav.activeCompositionId !== null) {
    const activeTabId = nav.breadcrumbs[0]?.compositionId ?? null
    const rootHolder =
      activeTabId !== null
        ? (nav.mainHolder ?? nav.stashStack[0])
        : (nav.stashStack[0] ?? nav.mainHolder)
    for (const item of rootHolder?.items ?? []) items.push(item)
  }
  for (const item of activeItems) items.push(item)
  return items
}

export interface CanonicalTimelineSection {
  tracks: TimelineTrack[]
  items: TimelineItem[]
  transitions?: Transition[]
  keyframes?: ItemKeyframes[]
  compositions?: (SubComposition & {
    tracks?: TimelineTrack[]
    items?: TimelineItem[]
    transitions?: Transition[]
    keyframes?: ItemKeyframes[]
  })[]
  masterBusDb?: number
  busAudioEq?: AudioEqSettings | null
  audioBuses?: AudioBus[]
  [other: string]: unknown
}

export interface CanonicalProjectDoc {
  schemaVersion: '2.1'
  revision?: number
  id?: string
  name?: string
  metadata: ProjectResolution
  media?: Record<string, string>
  timeline: CanonicalTimelineSection
  [other: string]: unknown
}

export interface UiDisplayMeta {
  projectId: string | null
  projectName: string
  projectMetadata: ProjectResolution | null
  tracksById: Record<string, Partial<TimelineTrack>>
  itemsById: Record<string, Partial<TimelineItem>>
  compositionsById: Record<string, Partial<SubComposition>>
  separatedVectorPropertiesByItemId?: Record<string, string[]>
  shadowPieceSrcByPath?: Record<string, string>
  shadowPendingByItemId?: Record<string, ShadowPendingClean[]>
  markers: ProjectMarker[]
  inPoint: number | null
  outPoint: number | null
  /** The timeline mark the editor filled in itself (see `InOutAutoMark`). */
  autoMark?: InOutAutoMark
}

export function buildMinimalSessionPatch(
  before: CanonicalProjectDoc,
  after: CanonicalProjectDoc,
): { ops: SessionPatchOp[] } | null {
  return computeMinimalSessionPatch(
    before as unknown as Parameters<typeof computeMinimalSessionPatch>[0],
    after as unknown as Parameters<typeof computeMinimalSessionPatch>[1],
  )
}

/** Build the canonical `2.1` project snapshot from the current UI projection stores. */
export function buildCanonicalProjectSnapshot(): CanonicalProjectDoc | null {
  const project = useProjectStore.getState().currentProject
  if (!project) return null

  const nav = useCompositionNavigationStore.getState()
  const compositionsState = useCompositionsStore.getState()
  const itemsState = useItemsStore.getState()
  const transitionsState = useTransitionsStore.getState()
  const keyframesState = useKeyframesStore.getState()
  const playback = usePlaybackStore.getState()
  const mediaState = useMediaLibraryStore.getState()

  const activeCompId = nav.activeCompositionId
  const currentScope = {
    tracks: itemsState.tracks.map((t) => ({ ...t, items: [] })),
    items: itemsState.items,
    transitions: transitionsState.transitions,
    keyframes: uiKeyframesToCanonical21(keyframesState.keyframes) as unknown as ItemKeyframes[],
  }

  let rootTimeline: CanonicalTimelineSection
  if (activeCompId === null) {
    rootTimeline = {
      ...currentScope,
      masterBusDb: playback.masterBusDb,
      busAudioEq: playback.busAudioEq ?? null,
    }
  } else {
    const activeTabId = nav.breadcrumbs[0]?.compositionId ?? null
    const rootHolder =
      activeTabId !== null
        ? (nav.mainHolder ?? nav.stashStack[0])
        : (nav.stashStack[0] ?? nav.mainHolder)
    rootTimeline = {
      tracks: (rootHolder?.tracks ?? []).map((t) => ({ ...t, items: [] })),
      items: rootHolder?.items ?? [],
      transitions: rootHolder?.transitions ?? [],
      keyframes: uiKeyframesToCanonical21(rootHolder?.keyframes ?? []) as unknown as ItemKeyframes[],
      masterBusDb: playback.masterBusDb,
      busAudioEq: rootHolder?.busAudioEq ?? null,
    }
  }

  // Buses belong to the root timeline and change only through mixer commands; the snapshot carries them
  // as the engine does (absent when empty) so a rollback to it keeps them.
  const audioBuses = useMixerStore.getState().buses
  if (audioBuses.length > 0) rootTimeline.audioBuses = audioBuses
  const timelineSettings = useTimelineSettingsStore.getState()
  if (timelineSettings.rootCameras.length > 0) rootTimeline.cameras = timelineSettings.rootCameras
  if (timelineSettings.rootLights.length > 0) rootTimeline.lights = timelineSettings.rootLights

  const compositions = compositionsState.compositions.map((comp) => {
    if (comp.id !== activeCompId) {
      return {
        ...comp,
        ...(comp.keyframes?.length
          ? { keyframes: uiKeyframesToCanonical21(comp.keyframes) as unknown as ItemKeyframes[] }
          : {}),
      }
    }
    const contentEnd = currentScope.items.reduce(
      (maximum, item) => Math.max(maximum, item.from + item.durationInFrames),
      0,
    )
    const durationInFrames =
      comp.editorKind === 'composite-2d' ? Math.max(1, comp.durationInFrames) : contentEnd
    return {
      ...comp,
      durationInFrames,
      busAudioEq: (playback.busAudioEq ?? null) as AudioEqSettings | undefined,
      tracks: currentScope.tracks,
      items: currentScope.items,
      transitions: currentScope.transitions,
      keyframes: currentScope.keyframes,
    }
  })

  const allItems: unknown[] = [
    ...rootTimeline.items,
    ...compositions.flatMap((c) => c.items ?? []),
  ]
  const projectMedia = (project as { media?: Record<string, string> }).media
  const media = buildProjectMediaMap(
    mediaState.mediaItems,
    getWorkspaceRoot(),
    projectMedia,
    allItems,
  )

  return {
    schemaVersion: '2.1',
    revision: project.revision ?? 1,
    id: project.id,
    name: project.name,
    metadata: {
      width: project.metadata.width,
      height: project.metadata.height,
      fps: project.metadata.fps,
      ...(project.metadata.backgroundColor
        ? { backgroundColor: project.metadata.backgroundColor }
        : {}),
      // Engine-owned: patches keep the engine's copy, but a session opened from this snapshot takes them from here.
      ...(project.metadata.workingFormat ? { workingFormat: project.metadata.workingFormat } : {}),
      ...(project.metadata.colorManagement
        ? { colorManagement: project.metadata.colorManagement }
        : {}),
    },
    ...(Object.keys(media).length > 0 ? { media } : {}),
    timeline: {
      ...rootTimeline,
      ...(compositions.length > 0 ? { compositions } : {}),
    },
  }
}

export function captureUiDisplayMeta(): UiDisplayMeta {
  const project = useProjectStore.getState().currentProject
  const itemsState = useItemsStore.getState()
  const compositionsState = useCompositionsStore.getState()
  const markersState = useMarkersStore.getState()
  const currentProjectId = project?.id ?? null
  const liveShadowItems = collectLiveShadowItems()

  const tracksById: Record<string, Partial<TimelineTrack>> = {}
  const recordTrack = (t: TimelineTrack) => {
    const partial: Partial<TimelineTrack> = {
      name: t.name,
      kind: t.kind,
      height: t.height,
    }
    if (t.color !== undefined) partial.color = t.color
    if (t.isGroup !== undefined) partial.isGroup = t.isGroup
    if (t.isCollapsed !== undefined) partial.isCollapsed = t.isCollapsed
    if (t.parentTrackId !== undefined) partial.parentTrackId = t.parentTrackId
    tracksById[t.id] = partial
  }
  for (const t of itemsState.tracks) recordTrack(t)
  for (const c of compositionsState.compositions) {
    for (const t of c.tracks) recordTrack(t)
  }

  const REVERSE_CONFORM_KEYS = [
    'reverseConformSrc',
    'reverseConformPath',
    'reverseConformKey',
    'reverseConformPreviewSrc',
    'reverseConformPreviewPath',
    'reverseConformPreviewKey',
    'reverseConformPreviewUsesProxy',
    'reverseConformPreviewIsSourceLevel',
    'reverseConformPreviewSourceDuration',
    'reverseConformPreviewFps',
    'reverseConformStatus',
    'reverseConformLocalStart',
  ] as const

  const itemsById: Record<string, Partial<TimelineItem>> = {}
  const recordItem = (item: TimelineItem) => {
    const partial: Record<string, unknown> = { label: item.label }
    if ('src' in item && item.src) partial.src = item.src
    if ('audioSrc' in item && item.audioSrc) partial.audioSrc = item.audioSrc
    if ('thumbnailUrl' in item && item.thumbnailUrl) partial.thumbnailUrl = item.thumbnailUrl
    if ('transcriptCaptions' in item && item.transcriptCaptions) {
      partial.transcriptCaptions = item.transcriptCaptions
    }
    const rawItem = item as unknown as Record<string, unknown>
    for (const key of REVERSE_CONFORM_KEYS) {
      if (rawItem[key] !== undefined) partial[key] = rawItem[key]
    }
    // The session does not model an audio item's media length; edits write new audio items and
    // right halves without it.
    if (item.type === 'audio' && item.sourceDuration !== undefined) partial.sourceDuration = item.sourceDuration
    itemsById[item.id] = partial as Partial<TimelineItem>
  }
  for (const item of itemsState.items) recordItem(item)
  for (const c of compositionsState.compositions) {
    for (const item of c.items) recordItem(item)
  }

  const compositionsById: Record<string, Partial<SubComposition>> = {}
  for (const c of compositionsState.compositions) {
    compositionsById[c.id] = {
      name: c.name,
      editorKind: c.editorKind,
      markers: c.markers,
      inPoint: c.inPoint,
      outPoint: c.outPoint,
    }
  }

  const separatedVectorPropertiesByItemId: Record<string, string[]> = {}
  for (const ik of useKeyframesStore.getState().keyframes) {
    if (ik.separatedVectorProperties?.length) {
      separatedVectorPropertiesByItemId[ik.itemId] = [...ik.separatedVectorProperties]
    }
  }
  for (const c of compositionsState.compositions) {
    for (const ik of c.keyframes ?? []) {
      if (ik.separatedVectorProperties?.length) {
        separatedVectorPropertiesByItemId[ik.itemId] = [...ik.separatedVectorProperties]
      }
    }
  }

  const shadowPieceSrcByPath: Record<string, string> = {}
  const runtimeMatchesProject = shadowRuntimeMatchesProject(currentProjectId)
  if (runtimeMatchesProject) {
    for (const [path, src] of shadowRuntime.pieceSrcByPath) {
      shadowPieceSrcByPath[path] = src
    }
  }
  const shadowPendingByItemId: Record<string, ShadowPendingClean[]> = {}
  for (const item of liveShadowItems) {
    if (item.type !== 'video' || !item.shadowRemoval) continue
    for (const piece of item.shadowRemoval.pieces ?? []) {
      if (piece.path && piece.src) shadowPieceSrcByPath[piece.path] = piece.src
    }
    const pending = item.shadowRemoval.pending
    if (pending && pending.length > 0) {
      const cleared = runtimeMatchesProject
        ? shadowRuntime.pendingByItemId.get(item.id)?.clearedAttemptIds
        : undefined
      const active = cleared
        ? pending.filter((entry) => !cleared.has(entry.attemptId))
        : [...pending]
      if (active.length > 0) shadowPendingByItemId[item.id] = active
    }
  }
  if (runtimeMatchesProject) {
    for (const [itemId, overlay] of shadowRuntime.pendingByItemId) {
      if (overlay.keptByAttemptId.size === 0) continue
      const merged = new Map<string, ShadowPendingClean>()
      for (const entry of shadowPendingByItemId[itemId] ?? []) {
        if (!overlay.clearedAttemptIds.has(entry.attemptId)) merged.set(entry.attemptId, entry)
      }
      for (const entry of overlay.keptByAttemptId.values()) {
        if (!overlay.clearedAttemptIds.has(entry.attemptId)) merged.set(entry.attemptId, entry)
      }
      if (merged.size > 0) shadowPendingByItemId[itemId] = Array.from(merged.values())
    }
  }

  return {
    projectId: currentProjectId,
    projectName: project?.name ?? 'Untitled',
    projectMetadata: project ? { ...project.metadata } : null,
    tracksById,
    itemsById,
    compositionsById,
    separatedVectorPropertiesByItemId,
    ...(Object.keys(shadowPieceSrcByPath).length > 0 ? { shadowPieceSrcByPath } : {}),
    ...(Object.keys(shadowPendingByItemId).length > 0 ? { shadowPendingByItemId } : {}),
    markers: markersState.markers,
    inPoint: markersState.inPoint,
    outPoint: markersState.outPoint,
    autoMark: markersState.autoMark,
  }
}

/**
 * The session models an audio item by `sourceStart`, `durationInFrames` and `speed` and carries
 * `sourceEnd` only as an opaque passthrough: an edit that cuts or retimes the item keeps a stale
 * value on the left half and none on new items or right halves. `sourceEnd` follows from the
 * modelled fields, so the projection always derives it.
 */
export function withDerivedAudioSourceEnd(item: TimelineItem, timelineFps: number): TimelineItem {
  if (item.type !== 'audio' || typeof item.sourceStart !== 'number') return item
  const safeFps = timelineFps > 0 && Number.isFinite(timelineFps) ? timelineFps : 30
  const sourceFps =
    typeof item.sourceFps === 'number' && item.sourceFps > 0 && Number.isFinite(item.sourceFps)
      ? item.sourceFps
      : safeFps
  const speed = typeof item.speed === 'number' && item.speed > 0 && Number.isFinite(item.speed) ? item.speed : 1
  const sourceFrames = (item.durationInFrames * speed * sourceFps) / safeFps
  const sourceEnd = item.sourceStart + sourceFrames
  return item.sourceEnd === sourceEnd ? item : { ...item, sourceEnd }
}

/**
 * Hydrate all timeline/composition UI projection stores from Rust `Session.to_json()` (`2.1`).
 * Preserves non-engine display metadata (track names/heights, clip labels, blob URLs) via `displayMeta`.
 */
export function projectSessionJsonToStores(
  jsonStr: string,
  displayMeta?: UiDisplayMeta | null,
): CanonicalProjectDoc {
  const raw = JSON.parse(jsonStr) as CanonicalProjectDoc
  const activeCompId = useCompositionNavigationStore.getState().activeCompositionId
  const targetProjectId =
    raw.id ?? displayMeta?.projectId ?? useProjectStore.getState().currentProject?.id ?? null
  if (
    shadowRuntime.projectId !== null &&
    targetProjectId !== null &&
    shadowRuntime.projectId !== targetProjectId
  ) {
    resetShadowRuntimeMeta()
  }
  const runtimeMatchesProject = shadowRuntimeMatchesProject(targetProjectId)
  const liveShadowItems = collectLiveShadowItems()
  const pieceSrcByPath = new Map<string, string>()
  if (displayMeta?.shadowPieceSrcByPath) {
    for (const [path, src] of Object.entries(displayMeta.shadowPieceSrcByPath)) {
      if (path && src) pieceSrcByPath.set(path, src)
    }
  }
  for (const liveItem of liveShadowItems) {
    if (liveItem.type !== 'video' || !liveItem.shadowRemoval) continue
    for (const piece of liveItem.shadowRemoval.pieces ?? []) {
      if (piece.path && piece.src) pieceSrcByPath.set(piece.path, piece.src)
    }
  }
  if (runtimeMatchesProject) {
    for (const [path, src] of shadowRuntime.pieceSrcByPath) {
      pieceSrcByPath.set(path, src)
    }
  }
  const livePendingByItemId = new Map<string, ShadowPendingClean[]>()
  if (displayMeta?.shadowPendingByItemId) {
    for (const [itemId, entries] of Object.entries(displayMeta.shadowPendingByItemId)) {
      if (entries.length > 0) livePendingByItemId.set(itemId, entries)
    }
  }
  for (const liveItem of liveShadowItems) {
    if (liveItem.type !== 'video') continue
    const pending = liveItem.shadowRemoval?.pending
    if (pending && pending.length > 0) livePendingByItemId.set(liveItem.id, pending)
    else livePendingByItemId.delete(liveItem.id)
  }

  const mergeShadowRemoval = (item: TimelineItem): TimelineItem => {
    if (item.type !== 'video' || !item.shadowRemoval) return item
    const sr = item.shadowRemoval
    const overlay = runtimeMatchesProject ? shadowRuntime.pendingByItemId.get(item.id) : undefined

    let piecesChanged = false
    const rustPieces = Array.isArray(sr.pieces) ? sr.pieces : []
    const mergedPieces: ShadowPiece[] = rustPieces.map((piece) => {
      const runtimeSrc = piece.path ? pieceSrcByPath.get(piece.path) : undefined
      if (runtimeSrc && piece.src !== runtimeSrc) {
        piecesChanged = true
        return { ...piece, src: runtimeSrc }
      }
      return piece
    })

    const settledJobIds = new Set<string>()
    for (const piece of mergedPieces) {
      if (piece.jobId) settledJobIds.add(piece.jobId)
    }

    const isCleared = (entry: ShadowPendingClean): boolean =>
      Boolean(overlay?.clearedAttemptIds.has(entry.attemptId)) ||
      (entry.jobId !== undefined && settledJobIds.has(entry.jobId))

    const pendingByAttempt = new Map<string, ShadowPendingClean>()
    const rustPending = Array.isArray(sr.pending) ? sr.pending : []
    for (const entry of rustPending) {
      if (!isCleared(entry)) pendingByAttempt.set(entry.attemptId, entry)
    }
    for (const entry of livePendingByItemId.get(item.id) ?? []) {
      if (!isCleared(entry)) pendingByAttempt.set(entry.attemptId, entry)
    }
    if (overlay) {
      for (const entry of overlay.keptByAttemptId.values()) {
        if (!isCleared(entry)) pendingByAttempt.set(entry.attemptId, entry)
      }
    }

    const mergedPending = Array.from(pendingByAttempt.values())
    const pendingChanged =
      mergedPending.length !== rustPending.length ||
      mergedPending.some((entry, idx) => entry !== rustPending[idx])

    if (!piecesChanged && !pendingChanged) return item

    const nextSr: ShadowRemoval = { ...sr, pieces: mergedPieces }
    if (mergedPending.length > 0) nextSr.pending = mergedPending
    else delete nextSr.pending
    return { ...item, shadowRemoval: nextSr }
  }

  const mergeTrack = (track: TimelineTrack): TimelineTrack => {
    const meta = displayMeta?.tracksById[track.id]
    return {
      ...track,
      name: meta?.name ?? track.name ?? track.id,
      kind: meta?.kind ?? track.kind ?? 'video',
      height: meta?.height ?? track.height ?? 72,
      ...(meta?.color !== undefined ? { color: meta.color } : {}),
      ...(meta?.isGroup !== undefined ? { isGroup: meta.isGroup } : {}),
      ...(meta?.isCollapsed !== undefined ? { isCollapsed: meta.isCollapsed } : {}),
      ...(meta?.parentTrackId !== undefined ? { parentTrackId: meta.parentTrackId } : {}),
      locked: track.locked ?? false,
      syncLock: track.syncLock ?? true,
      items: [],
    }
  }

  const mergeItemAt = (fps: number) => (item: TimelineItem): TimelineItem => {
    const meta = displayMeta?.itemsById[item.id]
    const merged = meta ? ({ ...meta, ...item } as TimelineItem) : item
    return mergeShadowRemoval(
      withDerivedAudioSourceEnd(
        {
          ...merged,
          label: merged.label ?? (merged as { id?: string }).id ?? 'Clip',
        } as TimelineItem,
        fps,
      ),
    )
  }

  const mergeKeyframesWithMeta = (
    rawList: readonly unknown[],
    scopeItemIds: Set<string>,
  ): ItemKeyframes[] => {
    const converted = canonical21ToUiKeyframes(rawList) as unknown as ItemKeyframes[]
    const sepMap = displayMeta?.separatedVectorPropertiesByItemId
    if (!sepMap) return converted
    const byId = new Map(converted.map((entry) => [entry.itemId, entry]))
    for (const entry of converted) {
      const extra = sepMap[entry.itemId]
      if (!extra?.length) continue
      const vectorNames = new Set((entry.vectorProperties ?? []).map((vp) => vp.property as string))
      const merged = new Set([
        ...(entry.separatedVectorProperties ?? []),
        ...extra.filter((p) => !vectorNames.has(p)),
      ])
      if (merged.size > 0) {
        entry.separatedVectorProperties = [...merged] as ItemKeyframes['separatedVectorProperties']
      }
    }
    for (const [itemId, extra] of Object.entries(sepMap)) {
      if (extra.length > 0 && scopeItemIds.has(itemId) && !byId.has(itemId)) {
        converted.push({
          itemId,
          animationVersion: 2,
          properties: [],
          separatedVectorProperties: [...extra] as ItemKeyframes['separatedVectorProperties'],
        })
      }
    }
    return converted
  }

  const rootFps = raw.metadata?.fps ?? useTimelineSettingsStore.getState().fps
  const rawComps = (raw.timeline?.compositions ?? []) as SubComposition[]
  const hydratedComps: SubComposition[] = rawComps.map((c) => {
    const meta = displayMeta?.compositionsById[c.id]
    const compItems = (c.items ?? []).map(mergeItemAt(c.fps ?? rootFps))
    const compItemIds = new Set(compItems.map((item) => item.id))
    return {
      ...c,
      name: meta?.name ?? c.name ?? c.id,
      editorKind: (meta?.editorKind ?? c.editorKind ?? 'sequence') as CompositionEditorKind,
      tracks: (c.tracks ?? []).map(mergeTrack),
      items: compItems,
      transitions: (c.transitions ?? []) as Transition[],
      keyframes: mergeKeyframesWithMeta(c.keyframes ?? [], compItemIds),
      ...(meta?.markers ? { markers: meta.markers } : {}),
      ...(meta?.inPoint !== undefined ? { inPoint: meta.inPoint } : {}),
      ...(meta?.outPoint !== undefined ? { outPoint: meta.outPoint } : {}),
    }
  })

  useCompositionsStore.getState().setCompositions(hydratedComps)

  const activeComp = activeCompId
    ? hydratedComps.find((c) => c.id === activeCompId)
    : undefined

  const activeTracks = activeComp
    ? activeComp.tracks
    : (raw.timeline?.tracks ?? []).map(mergeTrack)
  const activeItems = activeComp
    ? activeComp.items
    : (raw.timeline?.items ?? []).map(mergeItemAt(rootFps))
  const activeItemIds = new Set(activeItems.map((item) => item.id))
  const activeTransitions = activeComp
    ? activeComp.transitions
    : ((raw.timeline?.transitions ?? []) as Transition[])
  const activeKeyframes = activeComp
    ? activeComp.keyframes
    : mergeKeyframesWithMeta(raw.timeline?.keyframes ?? [], activeItemIds)

  useItemsStore.getState().setTracks(activeTracks)
  useItemsStore.getState().setItems(activeItems)
  useTransitionsStore.getState().setTransitions(activeTransitions)
  useKeyframesStore.getState().setKeyframes(activeKeyframes)

  const fps = activeComp?.fps ?? raw.metadata?.fps ?? useTimelineSettingsStore.getState().fps
  useTimelineSettingsStore.getState().setFps(fps)

  if (displayMeta) {
    useMarkersStore.getState().setMarkers(displayMeta.markers)
    const sanitized = sanitizeInOutPoints({
      inPoint: displayMeta.inPoint,
      outPoint: displayMeta.outPoint,
      maxFrame: getActiveInOutMaxFrame(activeItems, fps),
    })
    useMarkersStore
      .getState()
      .setInOutPoints(sanitized.inPoint, sanitized.outPoint, displayMeta.autoMark ?? null)
  }

  usePlaybackStore.getState().setMasterBusDb(raw.timeline?.masterBusDb ?? 0)
  useMixerStore.getState().setBuses(raw.timeline?.audioBuses ?? [])
  useTimelineSettingsStore
    .getState()
    .setRootCameras(Array.isArray(raw.timeline?.cameras) ? raw.timeline.cameras : [])
  useTimelineSettingsStore
    .getState()
    .setRootLights(Array.isArray(raw.timeline?.lights) ? raw.timeline.lights : [])
  usePlaybackStore
    .getState()
    .setBusAudioEq((activeComp ? activeComp.busAudioEq : raw.timeline?.busAudioEq) ?? undefined)

  const projectStore = useProjectStore.getState()
  if (raw.metadata && projectStore.currentProject) {
    const nextMeta: ProjectResolution = {
      width: raw.metadata.width,
      height: raw.metadata.height,
      fps: raw.metadata.fps,
      backgroundColor: raw.metadata.backgroundColor ?? projectStore.currentProject.metadata.backgroundColor,
      ...(raw.metadata.workingFormat ? { workingFormat: raw.metadata.workingFormat } : {}),
      ...(raw.metadata.colorManagement ? { colorManagement: raw.metadata.colorManagement } : {}),
    }
    const updatedProject = {
      ...projectStore.currentProject,
      metadata: nextMeta,
      updatedAt: Date.now(),
    }
    useProjectStore.setState((state) => ({
      currentProject: updatedProject,
      projects: state.projects.map((p) => (p.id === updatedProject.id ? updatedProject : p)),
    }))
  }

  return buildCanonicalProjectSnapshot() ?? raw
}
