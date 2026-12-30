import type { TimelineItem, TimelineTrack, ProjectMarker } from '@/types/timeline'
import type { ShadowPendingClean } from '@/types/extensions-data'
import type { Transition } from '@/types/transition'
import type { ItemKeyframes } from '@/types/keyframe'
import type { AudioBus, AudioEqSettings } from '@/types/audio'
import type { CompositionEditorKind, ProjectResolution } from '@/types/project'
import { useItemsStore } from './items-store'
import { withItemIndexes } from './items-store-indexes'
import { normalizeFrameFields, normalizeTrack } from './items-store-normalize'
import { rescaleFrameForFpsChange, sameJsonValue, sameRefArray } from './session-store-types'
import { useTransitionsStore } from './transitions-store'
import { useKeyframesStore } from './keyframes-store'
import { useMarkersStore, type InOutAutoMark } from './markers-store'
import { rootScene3dFields, useTimelineSettingsStore } from './timeline-settings-store'
import { useCompositionsStore, type SubComposition } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { isInOpenScene } from './scene-cameras'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useMixerStore } from '@/features/timeline/deps/audio-mixer-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { getDefaultActiveTrackId } from '../utils/default-active-track'
import { normalizeClassicTrackNames } from '../utils/classic-tracks'
import { withPersistedTrackHeights } from '../utils/track-heights'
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
import {
  applyItemExtensionOverlayToStore,
  applyShadowPieceSource,
  captureShadowMediaOverlay,
  createShadowOverlayProjector,
  recordShadowPendingDrop,
  recordShadowPendingKeep,
  recordShadowPieceSource,
  resetRuntimeMediaOverlay,
} from './runtime-media-overlay'

export {
  applyItemExtensionOverlayToStore,
  applyShadowPieceSource,
  recordShadowPendingDrop,
  recordShadowPendingKeep,
  recordShadowPieceSource,
  rescaleFrameForFpsChange,
  resetRuntimeMediaOverlay,
  uiKeyframesToCanonical21,
}
export type { SessionPatchOp }

const EPHEMERAL_ITEM_KEYS = [
  'src',
  'audioSrc',
  'thumbnailUrl',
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

function collectSeparatedVectorProperties(
  keyframes: readonly ItemKeyframes[],
): Record<string, string[]> | undefined {
  const out: Record<string, string[]> = {}
  for (const ik of keyframes) {
    if (ik.separatedVectorProperties?.length) {
      out[ik.itemId] = [...ik.separatedVectorProperties]
    }
  }
  return Object.keys(out).length > 0 ? out : undefined
}

interface CanonicalTimelineSection {
  tracks: TimelineTrack[]
  items: TimelineItem[]
  transitions?: Transition[]
  keyframes?: ItemKeyframes[]
  markers?: ProjectMarker[]
  inPoint?: number | null
  outPoint?: number | null
  autoMark?: InOutAutoMark
  separatedVectorProperties?: Record<string, string[]>
  compositions?: (SubComposition & {
    tracks?: TimelineTrack[]
    items?: TimelineItem[]
    transitions?: Transition[]
    keyframes?: ItemKeyframes[]
    autoMark?: InOutAutoMark
    separatedVectorProperties?: Record<string, string[]>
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
  description?: string
  createdAt?: number | string
  updatedAt?: number | string
  duration?: number
  thumbnailId?: string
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

export function buildCanonicalProjectSnapshot(): CanonicalProjectDoc | null {
  const project = useProjectStore.getState().currentProject
  if (!project) return null

  const nav = useCompositionNavigationStore.getState()
  const compositionsState = useCompositionsStore.getState()
  const itemsState = useItemsStore.getState()
  const transitionsState = useTransitionsStore.getState()
  const keyframesState = useKeyframesStore.getState()
  const markersState = useMarkersStore.getState()
  const playback = usePlaybackStore.getState()
  const mediaState = useMediaLibraryStore.getState()
  const activeCompId = nav.activeCompositionId
  const currentSeparated = collectSeparatedVectorProperties(keyframesState.keyframes)
  const currentScope = {
    tracks: withPersistedTrackHeights(itemsState.tracks).map((t) => ({ ...t, items: [] })),
    items: itemsState.items,
    transitions: transitionsState.transitions,
    keyframes: uiKeyframesToCanonical21(keyframesState.keyframes) as unknown as ItemKeyframes[],
    ...(currentSeparated ? { separatedVectorProperties: currentSeparated } : {}),
  }

  let rootTimeline: CanonicalTimelineSection
  if (activeCompId === null) {
    rootTimeline = {
      ...currentScope,
      ...(markersState.markers.length > 0 ? { markers: markersState.markers } : {}),
      ...(markersState.inPoint !== null ? { inPoint: markersState.inPoint } : {}),
      ...(markersState.outPoint !== null ? { outPoint: markersState.outPoint } : {}),
      ...(markersState.autoMark ? { autoMark: markersState.autoMark } : {}),
      masterBusDb: playback.masterBusDb,
      busAudioEq: playback.busAudioEq ?? null,
    }
  } else {
    const activeTabId = nav.breadcrumbs[0]?.compositionId ?? null
    const rootHolder =
      activeTabId !== null
        ? (nav.mainHolder ?? nav.stashStack[0])
        : (nav.stashStack[0] ?? nav.mainHolder)
    const rootSep = collectSeparatedVectorProperties(rootHolder?.keyframes ?? [])
    rootTimeline = {
      tracks: withPersistedTrackHeights(rootHolder?.tracks ?? []).map((t) => ({ ...t, items: [] })),
      items: rootHolder?.items ?? [],
      transitions: rootHolder?.transitions ?? [],
      keyframes: uiKeyframesToCanonical21(rootHolder?.keyframes ?? []) as unknown as ItemKeyframes[],
      ...(rootSep ? { separatedVectorProperties: rootSep } : {}),
      ...(rootHolder?.markers?.length ? { markers: rootHolder.markers } : {}),
      ...(rootHolder?.inPoint != null ? { inPoint: rootHolder.inPoint } : {}),
      ...(rootHolder?.outPoint != null ? { outPoint: rootHolder.outPoint } : {}),
      masterBusDb: playback.masterBusDb,
      busAudioEq: rootHolder?.busAudioEq ?? null,
    }
  }

  const audioBuses = useMixerStore.getState().buses
  if (audioBuses.length > 0) rootTimeline.audioBuses = audioBuses
  Object.assign(rootTimeline, rootScene3dFields(useTimelineSettingsStore.getState()))

  const compositions = compositionsState.compositions.map((comp) => {
    if (comp.id !== activeCompId) {
      const compSep = collectSeparatedVectorProperties(comp.keyframes ?? [])
      return {
        ...comp,
        tracks: withPersistedTrackHeights(comp.tracks),
        ...(comp.keyframes?.length
          ? { keyframes: uiKeyframesToCanonical21(comp.keyframes) as unknown as ItemKeyframes[] }
          : {}),
        ...(compSep ? { separatedVectorProperties: compSep } : {}),
      }
    }
    const contentEnd = currentScope.items.reduce(
      (max, item) => Math.max(max, item.from + item.durationInFrames),
      0,
    )
    return {
      ...comp,
      durationInFrames: comp.editorKind === 'composite-2d' ? Math.max(1, comp.durationInFrames) : contentEnd,
      busAudioEq: (playback.busAudioEq ?? null) as AudioEqSettings | undefined,
      ...currentScope,
      markers: markersState.markers,
      inPoint: markersState.inPoint,
      outPoint: markersState.outPoint,
      ...(markersState.autoMark ? { autoMark: markersState.autoMark } : {}),
    }
  })

  const allItems: unknown[] = [
    ...rootTimeline.items,
    ...compositions.flatMap((c) => c.items ?? []),
  ]
  const media = buildProjectMediaMap(
    mediaState.mediaItems,
    getWorkspaceRoot(),
    (project as { media?: Record<string, string> }).media,
    allItems,
  )

  return {
    schemaVersion: '2.1',
    revision: project.revision ?? 1,
    id: project.id,
    name: project.name,
    ...(project.description !== undefined ? { description: project.description } : {}),
    ...(project.createdAt !== undefined ? { createdAt: project.createdAt } : {}),
    ...(project.updatedAt !== undefined ? { updatedAt: project.updatedAt } : {}),
    ...(project.duration !== undefined ? { duration: project.duration } : {}),
    ...(project.thumbnailId ? { thumbnailId: project.thumbnailId } : {}),
    metadata: {
      width: project.metadata.width,
      height: project.metadata.height,
      fps: project.metadata.fps,
      ...(project.metadata.backgroundColor ? { backgroundColor: project.metadata.backgroundColor } : {}),
      ...(project.metadata.workingFormat ? { workingFormat: project.metadata.workingFormat } : {}),
      ...(project.metadata.colorManagement ? { colorManagement: project.metadata.colorManagement } : {}),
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

  const tracksById: Record<string, Partial<TimelineTrack>> = {}
  const recordTrack = (t: TimelineTrack) => {
    tracksById[t.id] = {
      name: t.name,
      kind: t.kind,
      height: t.height,
      ...(t.color !== undefined ? { color: t.color } : {}),
      ...(t.isGroup !== undefined ? { isGroup: t.isGroup } : {}),
      ...(t.isCollapsed !== undefined ? { isCollapsed: t.isCollapsed } : {}),
      ...(t.parentTrackId !== undefined ? { parentTrackId: t.parentTrackId } : {}),
    }
  }
  for (const t of itemsState.tracks) recordTrack(t)
  for (const c of compositionsState.compositions) {
    for (const t of c.tracks) recordTrack(t)
  }

  const itemsById: Record<string, Partial<TimelineItem>> = {}
  const recordItem = (item: TimelineItem) => {
    const partial: Record<string, unknown> = { label: item.label }
    const rawItem = item as unknown as Record<string, unknown>
    for (const key of EPHEMERAL_ITEM_KEYS) {
      if (rawItem[key]) partial[key] = rawItem[key]
    }
    if ('transcriptCaptions' in item && item.transcriptCaptions) {
      partial.transcriptCaptions = item.transcriptCaptions
    }
    if (item.type === 'audio' && item.sourceDuration !== undefined) {
      partial.sourceDuration = item.sourceDuration
    }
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

  const separatedVectorPropertiesByItemId: Record<string, string[]> = {
    ...(collectSeparatedVectorProperties(useKeyframesStore.getState().keyframes) ?? {}),
  }
  for (const c of compositionsState.compositions) {
    Object.assign(
      separatedVectorPropertiesByItemId,
      collectSeparatedVectorProperties(c.keyframes ?? []) ?? {},
    )
  }

  return {
    projectId: currentProjectId,
    projectName: project?.name ?? 'Untitled',
    projectMetadata: project ? { ...project.metadata } : null,
    tracksById,
    itemsById,
    compositionsById,
    separatedVectorPropertiesByItemId,
    ...captureShadowMediaOverlay(currentProjectId),
    markers: markersState.markers,
    inPoint: markersState.inPoint,
    outPoint: markersState.outPoint,
    autoMark: markersState.autoMark,
  }
}

function withDerivedAudioSourceEnd(item: TimelineItem, timelineFps: number): TimelineItem {
  if (item.type !== 'audio' || typeof item.sourceStart !== 'number') return item
  const safeFps = timelineFps > 0 && Number.isFinite(timelineFps) ? timelineFps : 30
  const sourceFps =
    typeof item.sourceFps === 'number' && item.sourceFps > 0 && Number.isFinite(item.sourceFps)
      ? item.sourceFps
      : safeFps
  const speed =
    typeof item.speed === 'number' && item.speed > 0 && Number.isFinite(item.speed) ? item.speed : 1
  const sourceEnd = item.sourceStart + (item.durationInFrames * speed * sourceFps) / safeFps
  return item.sourceEnd === sourceEnd ? item : { ...item, sourceEnd }
}

export function hydrateKeyframesWithSeparated(
  rawList: readonly unknown[],
  scopeItemIds: ReadonlySet<string>,
  separatedByItemId?: Record<string, string[]>,
): ItemKeyframes[] {
  const converted = canonical21ToUiKeyframes(rawList) as unknown as ItemKeyframes[]
  if (!separatedByItemId || Object.keys(separatedByItemId).length === 0) return converted
  const byId = new Map(converted.map((entry) => [entry.itemId, entry]))
  for (const entry of converted) {
    const extra = separatedByItemId[entry.itemId]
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
  for (const [itemId, extra] of Object.entries(separatedByItemId)) {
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

// The keyframe selection store dispatches commands. Let it register its cleanup
// without importing the command layer here or firing during an in-flight drag.
type ReconcileKeys = (items: Record<string, TimelineItem>) => void
let reconcileSelectedKeyframes: ReconcileKeys | undefined
export function registerKeyframeSelectionReconciler(reconcile: ReconcileKeys) {
  reconcileSelectedKeyframes = reconcile
}

// History, command rejection and external edits can all remove selection targets.
// Reconcile only after all stores reflect the same snapshot. Selecting a fallback
// through setActiveTrack would also clear valid clip or transition selections.
export function reconcileTimelineSelection(): void {
  const { tracks, itemById } = useItemsStore.getState()
  reconcileSelectedKeyframes?.(itemById)
  const state = useSelectionStore.getState()
  const trackIds = new Set(tracks.map(track => track.id))
  const selectedTrackIds = state.selectedTrackIds.filter(id => trackIds.has(id))
  const selectedItemIds = state.selectedItemIds.filter(id => Object.hasOwn(itemById, id))
  const lostActive = state.activeTrackId !== null && !trackIds.has(state.activeTrackId)
  const lostTransition = state.selectedTransitionId !== null &&
    !useTransitionsStore.getState().transitions.some(t => t.id === state.selectedTransitionId)
  const lostMarker = state.selectedMarkerId !== null &&
    !useMarkersStore.getState().markers.some(m => m.id === state.selectedMarkerId)
  const lostItems = selectedItemIds.length !== state.selectedItemIds.length
  const lostTracks = selectedTrackIds.length !== state.selectedTrackIds.length
  const expandedKeyframeLanes = new Set([...state.expandedKeyframeLanes].filter(id => Object.hasOwn(itemById, id)))
  const lostLanes = expandedKeyframeLanes.size !== state.expandedKeyframeLanes.size
  const lostSceneObject = state.selectedSceneObject !== null && !isInOpenScene(state.selectedSceneObject)
  if (!lostActive && !lostTransition && !lostMarker && !lostItems && !lostTracks && !lostLanes && !lostSceneObject) return

  const activeTrackId = lostActive
    ? selectedTrackIds[0] ?? getDefaultActiveTrackId(tracks)
    : state.activeTrackId
  if (lostActive && activeTrackId && selectedTrackIds.length === 0) selectedTrackIds.push(activeTrackId)
  const lostSelection = lostTransition || lostMarker ||
    (state.selectionType === 'item' && !selectedItemIds.length) ||
    (state.selectionType === 'track' && !selectedTrackIds.length)
  useSelectionStore.setState({
    ...(lostActive && { activeTrackId }),
    ...((lostActive || lostTracks) && { selectedTrackId: activeTrackId ?? selectedTrackIds[0] ?? null, selectedTrackIds }),
    ...(lostLanes && { expandedKeyframeLanes }),
    ...(lostItems && {
      selectedItemIds,
      selectedItemIdSet: new Set(selectedItemIds),
    }),
    ...(lostTransition && { selectedTransitionId: null }),
    ...(lostMarker && { selectedMarkerId: null }),
    ...(lostSceneObject && { selectedSceneObject: null }),
    ...(lostSelection && { selectionType: null }),
  })
}

export function hydrateProjectedItem(
  item: TimelineItem,
  fps: number,
  displayMeta: UiDisplayMeta | null | undefined,
  mergeShadowRemoval: (item: TimelineItem) => TimelineItem,
): TimelineItem {
  const meta = displayMeta?.itemsById[item.id]
  const merged = meta ? ({ ...meta, ...item } as TimelineItem) : item
  return normalizeFrameFields(
    mergeShadowRemoval(
      withDerivedAudioSourceEnd(
        { ...merged, label: item.label ?? meta?.label ?? (merged as { id?: string }).id ?? 'Clip' } as TimelineItem,
        fps,
      ),
    ),
  )
}

function reuseIfEqual<T>(prev: T | undefined, candidate: T): T {
  return prev !== undefined && sameJsonValue(prev, candidate) ? prev : candidate
}

export function projectSessionJsonToStores(
  jsonStr: string,
  displayMeta?: UiDisplayMeta | null,
): CanonicalProjectDoc {
  const raw = JSON.parse(jsonStr) as CanonicalProjectDoc
  const prevProjectId = useProjectStore.getState().currentProject?.id ?? null
  const prevFps = useTimelineSettingsStore.getState().fps
  const activeCompId = useCompositionNavigationStore.getState().activeCompositionId
  const targetProjectId = raw.id ?? displayMeta?.projectId ?? prevProjectId
  const mergeShadowRemoval = createShadowOverlayProjector(
    targetProjectId,
    displayMeta?.shadowPieceSrcByPath,
  )

  const prevItemsState = useItemsStore.getState()
  const prevTransitions = useTransitionsStore.getState().transitions
  const prevKeyframesState = useKeyframesStore.getState()
  const prevComps = useCompositionsStore.getState().compositions
  const prevCompsById = new Map(prevComps.map((c) => [c.id, c]))
  const prevActiveTracksById = new Map(prevItemsState.tracks.map((t) => [t.id, t]))
  const prevActiveTransitionsById = new Map(prevTransitions.map((t) => [t.id, t]))

  const mergeTracks = (
    rawTracks: TimelineTrack[],
    prevById?: ReadonlyMap<string, TimelineTrack>,
  ): TimelineTrack[] => {
    const normalized = normalizeClassicTrackNames(
      rawTracks
        .map((track) => {
          const prev = prevById?.get(track.id)
          const meta = displayMeta?.tracksById[track.id]
          const hasRustMeta = track.name !== undefined
          const pick = <K extends 'color' | 'isGroup' | 'isCollapsed' | 'parentTrackId'>(k: K) =>
            hasRustMeta ? track[k] : (track[k] ?? meta?.[k])
          const color = pick('color')
          const isGroup = pick('isGroup')
          const isCollapsed = pick('isCollapsed')
          const parentTrackId = pick('parentTrackId')
          return normalizeTrack({
            ...track,
            name: track.name ?? meta?.name ?? track.id,
            kind: hasRustMeta ? (track.kind ?? meta?.kind ?? 'video') : (meta?.kind ?? track.kind ?? 'video'),
            height: prev ? prev.height : (track.height ?? meta?.height ?? 72),
            ...(color !== undefined ? { color } : {}),
            ...(isGroup !== undefined ? { isGroup } : {}),
            ...(isCollapsed !== undefined ? { isCollapsed } : {}),
            ...(parentTrackId !== undefined ? { parentTrackId } : {}),
            locked: track.locked ?? false,
            syncLock: track.syncLock ?? true,
            items: [],
          })
        })
        .sort((a, b) => (a.order ?? 0) - (b.order ?? 0)),
    )
    return prevById ? normalized.map((t) => reuseIfEqual(prevById.get(t.id), t)) : normalized
  }

  const mergeItemAt =
    (fps: number, prevById?: Readonly<Record<string, TimelineItem>>) =>
    (item: TimelineItem): TimelineItem => {
      const candidate = hydrateProjectedItem(item, fps, displayMeta, mergeShadowRemoval)
      return reuseIfEqual(prevById?.[candidate.id], candidate)
    }

  const reconcileTransitions = (list: Transition[], prevById?: ReadonlyMap<string, Transition>): Transition[] =>
    prevById?.size ? list.map((t) => reuseIfEqual(prevById.get(t.id), t)) : list

  const mergeKeyframes = (
    rawList: readonly unknown[],
    scopeItemIds: Set<string>,
    rustSeparated?: Record<string, string[]>,
    prevByItemId?: Readonly<Record<string, ItemKeyframes>>,
  ): ItemKeyframes[] => {
    const hydrated = hydrateKeyframesWithSeparated(rawList, scopeItemIds, rustSeparated)
    return prevByItemId ? hydrated.map((kf) => reuseIfEqual(prevByItemId[kf.itemId], kf)) : hydrated
  }

  const rootFps = raw.metadata?.fps ?? prevFps
  const rawComps = (raw.timeline?.compositions ?? []) as Array<
    SubComposition & { autoMark?: InOutAutoMark; separatedVectorProperties?: Record<string, string[]> }
  >
  const hydratedComps: SubComposition[] = rawComps.map((c) => {
    const meta = displayMeta?.compositionsById[c.id]
    const prevComp = prevCompsById.get(c.id)
    const isActive = c.id === activeCompId
    const pItems = isActive
      ? prevItemsState.itemById
      : prevComp && Object.fromEntries(prevComp.items.map((it) => [it.id, it]))
    const pTracks = isActive ? prevActiveTracksById : prevComp && new Map(prevComp.tracks.map((t) => [t.id, t]))
    const pTr = isActive ? prevActiveTransitionsById : prevComp && new Map(prevComp.transitions.map((t) => [t.id, t]))
    const pKf = isActive
      ? prevKeyframesState.keyframesByItemId
      : prevComp && Object.fromEntries(prevComp.keyframes.map((k) => [k.itemId, k]))
    const compItems = (c.items ?? []).map(mergeItemAt(c.fps ?? rootFps, pItems))
    return reuseIfEqual(prevComp, {
      ...c,
      name: c.name && c.name !== c.id ? c.name : (meta?.name ?? c.name ?? c.id),
      editorKind: (c.editorKind ?? meta?.editorKind ?? 'sequence') as CompositionEditorKind,
      tracks: mergeTracks(c.tracks ?? [], pTracks),
      items: compItems,
      transitions: reconcileTransitions((c.transitions ?? []) as Transition[], pTr),
      keyframes: mergeKeyframes(c.keyframes ?? [], new Set(compItems.map((i) => i.id)), c.separatedVectorProperties, pKf),
      markers: Array.isArray(c.markers) ? c.markers : [],
      inPoint: typeof c.inPoint === 'number' ? c.inPoint : null,
      outPoint: typeof c.outPoint === 'number' ? c.outPoint : null,
    })
  })

  if (!sameRefArray(prevComps, hydratedComps)) useCompositionsStore.getState().setCompositions(hydratedComps)
  const compNameById = new Map(hydratedComps.map((c) => [c.id, c.name]))
  const navState = useCompositionNavigationStore.getState()
  if (
    navState.breadcrumbs.some(
      (b) => b.compositionId !== null && compNameById.has(b.compositionId) && compNameById.get(b.compositionId) !== b.label,
    )
  ) {
    useCompositionNavigationStore.setState({
      breadcrumbs: navState.breadcrumbs.map((b) =>
        b.compositionId !== null && compNameById.has(b.compositionId)
          ? { ...b, label: compNameById.get(b.compositionId)! }
          : b,
      ),
    })
  }

  const activeCompRaw = activeCompId ? rawComps.find((c) => c.id === activeCompId) : undefined
  const activeComp = activeCompId ? hydratedComps.find((c) => c.id === activeCompId) : undefined
  const didResetToRoot = activeCompId !== null && !activeComp
  if (didResetToRoot) useCompositionNavigationStore.getState().resetToRoot()
  const isRootActive = activeCompId === null
  const rootTracks = mergeTracks(raw.timeline?.tracks ?? [], isRootActive ? prevActiveTracksById : undefined)
  const rootItems = (raw.timeline?.items ?? []).map(
    mergeItemAt(rootFps, isRootActive ? prevItemsState.itemById : undefined),
  )
  const rootTransitions = reconcileTransitions(
    (raw.timeline?.transitions ?? []) as Transition[],
    isRootActive ? prevActiveTransitionsById : undefined,
  )
  const rootKeyframes = mergeKeyframes(
    raw.timeline?.keyframes ?? [],
    new Set(rootItems.map((item) => item.id)),
    raw.timeline?.separatedVectorProperties,
    isRootActive ? prevKeyframesState.keyframesByItemId : undefined,
  )
  const rootMarkers = Array.isArray(raw.timeline?.markers) ? raw.timeline.markers : []
  const rootSanitized = sanitizeInOutPoints({
    inPoint: typeof raw.timeline?.inPoint === 'number' ? raw.timeline.inPoint : null,
    outPoint: typeof raw.timeline?.outPoint === 'number' ? raw.timeline.outPoint : null,
    maxFrame: getActiveInOutMaxFrame(rootItems, rootFps),
  })
  const rootAutoMark: InOutAutoMark =
    raw.timeline?.autoMark === 'in' || raw.timeline?.autoMark === 'out'
      ? raw.timeline.autoMark
      : null

  const latestNav = useCompositionNavigationStore.getState()
  if (latestNav.mainHolder !== null || latestNav.stashStack.length > 0) {
    const hydratedCompById = new Map(hydratedComps.map((c) => [c.id, c]))
    const rawCompById = new Map(rawComps.map((c) => [c.id, c]))
    const syncStashedTimeline = <T extends NonNullable<typeof latestNav.mainHolder>>(stash: T): T => {
      if (stash.compositionId === null) {
        const nextAutoMark =
          rootAutoMark ??
          (stash.inPoint === rootSanitized.inPoint && stash.outPoint === rootSanitized.outPoint
            ? stash.autoMark
            : null)
        return {
          ...stash,
          fps: rootFps,
          currentFrame: rescaleFrameForFpsChange(stash.currentFrame, stash.fps, rootFps),
          items: rootItems,
          tracks: rootTracks,
          transitions: rootTransitions,
          keyframes: rootKeyframes,
          busAudioEq: raw.timeline?.busAudioEq ?? undefined,
          markers: rootMarkers,
          inPoint: rootSanitized.inPoint,
          outPoint: rootSanitized.outPoint,
          autoMark: nextAutoMark,
        }
      }
      const comp = hydratedCompById.get(stash.compositionId)
      if (!comp) return stash
      const rawComp = rawCompById.get(stash.compositionId)
      const compAutoMark: InOutAutoMark =
        rawComp?.autoMark === 'in' || rawComp?.autoMark === 'out'
          ? rawComp.autoMark
          : stash.inPoint === (comp.inPoint ?? null) && stash.outPoint === (comp.outPoint ?? null)
            ? stash.autoMark
            : null
      return {
        ...stash,
        fps: comp.fps,
        currentFrame: rescaleFrameForFpsChange(stash.currentFrame, stash.fps, comp.fps),
        items: comp.items,
        tracks: comp.tracks,
        transitions: comp.transitions,
        keyframes: comp.keyframes,
        busAudioEq: comp.busAudioEq,
        markers: comp.markers ?? [],
        inPoint: comp.inPoint ?? null,
        outPoint: comp.outPoint ?? null,
        autoMark: compAutoMark,
      }
    }
    useCompositionNavigationStore.setState({
      ...(latestNav.mainHolder !== null
        ? { mainHolder: syncStashedTimeline(latestNav.mainHolder) }
        : {}),
      ...(latestNav.stashStack.length > 0
        ? { stashStack: latestNav.stashStack.map(syncStashedTimeline) }
        : {}),
    })
  }

  const activeTracks = activeComp ? activeComp.tracks : rootTracks
  const activeItems = activeComp ? activeComp.items : rootItems
  const activeTransitions = activeComp ? activeComp.transitions : rootTransitions
  const activeKeyframes = activeComp ? activeComp.keyframes : rootKeyframes

  if (!sameRefArray(prevItemsState.tracks, activeTracks)) {
    useItemsStore.getState().setTracks(activeTracks)
  }
  if (!sameRefArray(prevItemsState.items, activeItems)) {
    useItemsStore.setState((state) => withItemIndexes(activeItems, state))
  }
  if (!sameRefArray(prevTransitions, activeTransitions)) {
    useTransitionsStore.getState().setTransitions(activeTransitions)
  }
  if (!sameRefArray(prevKeyframesState.keyframes, activeKeyframes)) {
    useKeyframesStore.getState().setKeyframes(activeKeyframes)
  }

  const fps = activeComp?.fps ?? raw.metadata?.fps ?? prevFps
  if (fps !== useTimelineSettingsStore.getState().fps) useTimelineSettingsStore.getState().setFps(fps)

  const sameProject = !prevProjectId || !raw.id || prevProjectId === raw.id
  if (sameProject && !didResetToRoot && prevFps > 0 && fps > 0 && Math.abs(fps - prevFps) > 1e-6) {
    const playback = usePlaybackStore.getState()
    const maxPlayheadFrame =
      activeComp && activeComp.durationInFrames > 0
        ? activeComp.durationInFrames
        : getActiveInOutMaxFrame(activeItems, fps)
    const nextCurrent = rescaleFrameForFpsChange(playback.currentFrame, prevFps, fps, maxPlayheadFrame)
    if (nextCurrent !== playback.currentFrame) playback.setCurrentFrame(nextCurrent)
    if (playback.previewFrame !== null) {
      const nextPreview = rescaleFrameForFpsChange(playback.previewFrame, prevFps, fps, maxPlayheadFrame)
      if (nextPreview !== playback.previewFrame) playback.setPreviewFrame(nextPreview, playback.previewItemId)
    }
  }

  const rawScope = activeCompRaw ?? raw.timeline
  const sanitized = sanitizeInOutPoints({
    inPoint: typeof rawScope?.inPoint === 'number' ? rawScope.inPoint : null,
    outPoint: typeof rawScope?.outPoint === 'number' ? rawScope.outPoint : null,
    maxFrame: getActiveInOutMaxFrame(activeItems, fps),
  })
  const rawAutoMark: InOutAutoMark =
    rawScope?.autoMark === 'in' || rawScope?.autoMark === 'out' ? rawScope.autoMark : null
  const nextMarkers = Array.isArray(rawScope?.markers) ? rawScope.markers : []
  const prevMarkersState = useMarkersStore.getState()
  if (!sameJsonValue(prevMarkersState.markers, nextMarkers)) {
    prevMarkersState.setMarkers(nextMarkers)
  }
  if (
    prevMarkersState.inPoint !== sanitized.inPoint ||
    prevMarkersState.outPoint !== sanitized.outPoint ||
    prevMarkersState.autoMark !== rawAutoMark
  ) {
    prevMarkersState.setInOutPoints(sanitized.inPoint, sanitized.outPoint, rawAutoMark)
  }
  const tlSettings = useTimelineSettingsStore.getState()
  const nextCameras = Array.isArray(raw.timeline?.cameras) ? raw.timeline.cameras : []
  if (!sameJsonValue(tlSettings.rootCameras, nextCameras)) tlSettings.setRootCameras(nextCameras)
  const nextLights = Array.isArray(raw.timeline?.lights) ? raw.timeline.lights : []
  if (!sameJsonValue(tlSettings.rootLights, nextLights)) tlSettings.setRootLights(nextLights)
  const rawScene3d = raw.timeline?.scene3d
  const nextScene3d =
    rawScene3d && typeof rawScene3d === 'object' && !Array.isArray(rawScene3d)
      ? (rawScene3d as Record<string, unknown>)
      : null
  if (!sameJsonValue(tlSettings.rootScene3d, nextScene3d)) tlSettings.setRootScene3d(nextScene3d)
  reconcileTimelineSelection()

  const nextMasterBusDb = raw.timeline?.masterBusDb ?? 0
  const pbState = usePlaybackStore.getState()
  if (pbState.masterBusDb !== nextMasterBusDb) pbState.setMasterBusDb(nextMasterBusDb)
  const nextBuses = raw.timeline?.audioBuses ?? []
  const mixerState = useMixerStore.getState()
  if (!sameJsonValue(mixerState.buses, nextBuses)) mixerState.setBuses(nextBuses)
  const nextBusEq = (activeComp ? activeComp.busAudioEq : raw.timeline?.busAudioEq) ?? undefined
  if (!sameJsonValue(pbState.busAudioEq, nextBusEq)) pbState.setBusAudioEq(nextBusEq)

  const projectStore = useProjectStore.getState()
  if (raw.metadata && projectStore.currentProject) {
    const nextMeta: ProjectResolution = {
      width: raw.metadata.width,
      height: raw.metadata.height,
      fps: raw.metadata.fps,
      backgroundColor:
        raw.metadata.backgroundColor ?? projectStore.currentProject.metadata.backgroundColor,
      ...(raw.metadata.workingFormat ? { workingFormat: raw.metadata.workingFormat } : {}),
      ...(raw.metadata.colorManagement ? { colorManagement: raw.metadata.colorManagement } : {}),
    }
    if (!sameJsonValue(projectStore.currentProject.metadata, nextMeta)) {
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
  }

  return buildCanonicalProjectSnapshot() ?? raw
}
