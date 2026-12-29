import { RevisionConflictError } from '@editor/host-bridge'
import {
  cloneVectorKeyframe,
  getDirectPropertyLinks,
  getPropertyExpressions,
} from '@/types/keyframe'
import type { ProjectMarker } from '@/types/timeline'
import type { AudioBus, AudioEqSettings } from '@/types/audio'
import type { ProjectTimeline, Project } from '@/types/project'
import { createLogger, createOperationId } from '@/shared/logging/logger'
import { usePlaybackStore } from '@/shared/state/playback'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import { useZoomStore } from './zoom-store'
import { useMarkersStore } from './markers-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { getEditorExtensions } from '@/extensions'
import { rootScene3dFields, scene3dFields, useTimelineSettingsStore, type Scene3dFields } from './timeline-settings-store'
import {
  getSessionGeneration,
  ROOT_HISTORY_CONTEXT,
  settleTimelineSnapshot,
  useSessionStore,
} from './session-store'
import { captureConflictBackupState, detectNewConflictBackups } from './session-store-helpers'
import { withPersistedTrackHeights } from '../utils/track-heights'
import type { SubComposition } from './compositions-store'
import { getActiveTabId, useCompositionNavigationStore } from './composition-navigation-store'
import { useSequencesStore } from './sequences-store'
import {
  getProject,
  saveProjectThumbnail,
  updateProject,
  updateProjectIndexOnly,
} from '@/infrastructure/storage'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { dataUrlToBlob } from '@/shared/utils/data-url'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useMixerStore } from '@/features/timeline/deps/audio-mixer-store'
import { CANONICAL_SCHEMA_VERSION } from '@/shared/projects/migrations'
import { buildCanonicalProjectSnapshot, uiKeyframesToCanonical21 } from './session-projection'
import { buildSubclipTimelineFields } from '@/studio/subclips'
import {
  getCurrentTimelineSnapshot,
  getEffectiveCompositions,
  getRootTimelineSnapshot,
  type TimelineSnapshotLike,
} from './actions/shared'
import {
  cloneTransitionForProject,
  sanitizeTimelineEphemeralFields,
} from './timeline-persistence-repair'

const logger = createLogger('TimelineStore')

async function scaleCanvasToBlob(
  source: OffscreenCanvas | HTMLCanvasElement | ImageBitmap,
  targetW: number,
  targetH: number,
  quality: number,
): Promise<Blob> {
  let srcW = source.width
  let srcH = source.height
  let current: OffscreenCanvas | HTMLCanvasElement | ImageBitmap = source

  while (srcW > targetW * 2 || srcH > targetH * 2) {
    const nextW = Math.max(Math.ceil(srcW / 2), targetW)
    const nextH = Math.max(Math.ceil(srcH / 2), targetH)
    const step = new OffscreenCanvas(nextW, nextH)
    const ctx = step.getContext('2d')!
    ctx.imageSmoothingQuality = 'high'
    ctx.drawImage(current, 0, 0, nextW, nextH)
    current = step
    srcW = nextW
    srcH = nextH
  }

  const out = new OffscreenCanvas(targetW, targetH)
  const outCtx = out.getContext('2d')!
  outCtx.imageSmoothingQuality = 'high'
  outCtx.drawImage(current, 0, 0, targetW, targetH)
  return out.convertToBlob({ type: 'image/jpeg', quality })
}

interface TimelinePersistenceSnapshot {
  rootTimeline: TimelineSnapshotLike
  compositions: SubComposition[]
  currentFrame: number
  zoomLevel: number
  scrollPosition: number
  busAudioEq?: AudioEqSettings
  masterBusDb: number
  audioBuses: AudioBus[]
  rootScene: Scene3dFields
  markers: ProjectMarker[]
  inPoint: number | null
  outPoint: number | null
  isRootTimelineLive: boolean
}

function captureTimelinePersistenceSnapshot(): TimelinePersistenceSnapshot {
  const currentTimeline = getCurrentTimelineSnapshot()
  const rootTimeline = getRootTimelineSnapshot(currentTimeline)
  const navigation = useCompositionNavigationStore.getState()
  const activeTabId = getActiveTabId(navigation.breadcrumbs)
  const heldRoot =
    activeTabId !== null
      ? navigation.mainHolder
      : navigation.activeCompositionId !== null
        ? navigation.stashStack[0]
        : null
  if ((activeTabId !== null || navigation.activeCompositionId !== null) && !heldRoot) {
    throw new Error('Cannot save while the Main timeline snapshot is unavailable')
  }
  const playback = usePlaybackStore.getState()
  const markers = useMarkersStore.getState()
  const settings = useTimelineSettingsStore.getState()
  const zoom = useZoomStore.getState()
  const rootView =
    activeTabId !== null
      ? useSequencesStore.getState().getSequenceView(ROOT_HISTORY_CONTEXT)
      : undefined
  const activeCompositionId = navigation.activeCompositionId
  const compositions = getEffectiveCompositions(currentTimeline).map((composition) => {
    if (composition.id !== activeCompositionId) return composition

    const contentEnd = currentTimeline.items.reduce(
      (maximum, item) => Math.max(maximum, item.from + item.durationInFrames),
      0,
    )
    const durationInFrames =
      composition.editorKind === 'composite-2d'
        ? Math.max(1, composition.durationInFrames)
        : contentEnd

    return {
      ...composition,
      durationInFrames,
      busAudioEq: playback.busAudioEq,
      markers: markers.markers,
      inPoint: markers.inPoint,
      outPoint: markers.outPoint,
    }
  })

  return {
    rootTimeline,
    compositions,
    currentFrame: heldRoot ? heldRoot.currentFrame : playback.currentFrame,
    zoomLevel: heldRoot?.zoomLevel ?? rootView?.zoomLevel ?? zoom.level,
    scrollPosition: heldRoot?.scrollPosition ?? rootView?.scrollPosition ?? settings.scrollPosition,
    busAudioEq: heldRoot ? heldRoot.busAudioEq : playback.busAudioEq,
    masterBusDb: playback.masterBusDb,
    audioBuses: useMixerStore.getState().buses,
    rootScene: rootScene3dFields(settings),
    markers: heldRoot ? heldRoot.markers : markers.markers,
    inPoint: heldRoot ? heldRoot.inPoint : markers.inPoint,
    outPoint: heldRoot ? heldRoot.outPoint : markers.outPoint,
    isRootTimelineLive: activeTabId === null && navigation.activeCompositionId === null,
  }
}

function buildTimelineFromPersistenceSnapshot(
  snapshot: TimelinePersistenceSnapshot,
): ProjectTimeline {
  const rootTimeline = snapshot.rootTimeline
  const timeline: ProjectTimeline = {
    tracks: withPersistedTrackHeights(rootTimeline.tracks) as ProjectTimeline['tracks'],
    items: rootTimeline.items as ProjectTimeline['items'],
    ...(snapshot.busAudioEq && { busAudioEq: snapshot.busAudioEq }),
    masterBusDb: snapshot.masterBusDb,
    ...(snapshot.audioBuses.length > 0 && { audioBuses: snapshot.audioBuses }),
    ...snapshot.rootScene,
    currentFrame: snapshot.currentFrame,
    zoomLevel: snapshot.zoomLevel,
    scrollPosition: snapshot.scrollPosition,
    ...(snapshot.inPoint !== null && { inPoint: snapshot.inPoint }),
    ...(snapshot.outPoint !== null && { outPoint: snapshot.outPoint }),
    ...buildSubclipTimelineFields(),
    ...(snapshot.markers.length > 0 && {
      markers: snapshot.markers.map((m) => ({
        id: m.id,
        frame: m.frame,
        color: m.color,
        ...(m.label && { label: m.label }),
      })),
    }),
    ...(rootTimeline.transitions.length > 0 && {
      transitions: rootTimeline.transitions.map(cloneTransitionForProject),
    }),
    ...(rootTimeline.keyframes.length > 0 && {
      keyframes: rootTimeline.keyframes.map((ik) => ({
        itemId: ik.itemId,
        ...(ik.animationVersion && { animationVersion: ik.animationVersion }),
        ...(getDirectPropertyLinks(ik).length > 0 && {
          propertyLinks: getDirectPropertyLinks(ik).map((link) => ({ ...link })),
        }),
        ...(getPropertyExpressions(ik).length > 0 && {
          expressions: getPropertyExpressions(ik).map((expression) => ({ ...expression })),
        }),
        properties: ik.properties.map((pk) => ({
          property: pk.property,
          keyframes: pk.keyframes.map((k) => ({
            id: k.id,
            frame: k.frame,
            value: k.value,
            easing: k.easing,
            ...(k.easingConfig && { easingConfig: k.easingConfig }),
          })),
        })),
        ...(ik.vectorProperties?.length && {
          vectorProperties: ik.vectorProperties.map((property) => ({
            property: property.property,
            keyframes: property.keyframes.map((keyframe) => cloneVectorKeyframe(keyframe)),
          })),
        }),
        ...(ik.separatedVectorProperties?.length && {
          separatedVectorProperties: [...ik.separatedVectorProperties],
        }),
        ...(ik.controls?.length && { controls: ik.controls.map((control) => ({ ...control })) }),
      })),
    }),
    ...(() => {
      const comps = snapshot.compositions
      if (comps.length === 0) return {}
      return {
        compositions: comps.map((c) => ({
          id: c.id,
          name: c.name,
          editorKind: c.editorKind ?? 'sequence',
          items: c.items as ProjectTimeline['items'],
          tracks: withPersistedTrackHeights(c.tracks) as ProjectTimeline['tracks'],
          ...(c.transitions?.length && {
            transitions: c.transitions.map(
              cloneTransitionForProject,
            ) as ProjectTimeline['transitions'],
          }),
          ...(c.keyframes?.length && { keyframes: c.keyframes as ProjectTimeline['keyframes'] }),
          fps: c.fps,
          width: c.width,
          height: c.height,
          durationInFrames: c.durationInFrames,
          ...(c.backgroundColor && { backgroundColor: c.backgroundColor }),
          compositionControls: c.compositionControls,
          ...(c.busAudioEq && { busAudioEq: c.busAudioEq }),
          ...(c.markers?.length && { markers: c.markers as ProjectTimeline['markers'] }),
          ...(c.inPoint != null && { inPoint: c.inPoint }),
          ...(c.outPoint != null && { outPoint: c.outPoint }),
          ...scene3dFields(c),
        })),
      }
    })(),
    ...(() => {
      const sequenceIds = new Set(
        snapshot.compositions
          .filter((composition) => composition.editorKind !== 'composite-2d')
          .map((composition) => composition.id),
      )
      const topLevelSequenceIds = useSequencesStore
        .getState()
        .topLevelSequenceIds.filter((id) => sequenceIds.has(id))
      return topLevelSequenceIds.length > 0 ? { topLevelSequenceIds } : {}
    })(),
  }

  return sanitizeTimelineEphemeralFields(timeline).timeline
}

export function registerTimelineProjectSaver(): void {
  getEditorExtensions().mediaLifecycle?.registerProjectSaver?.(async () => {
    const projectId = useProjectStore.getState().currentProject?.id
    if (!projectId) throw new Error('No project is open.')
    await saveTimeline(projectId)
  })
}
registerTimelineProjectSaver()

export function buildTimelineFromStores(): ProjectTimeline {
  return buildTimelineFromPersistenceSnapshot(captureTimelinePersistenceSnapshot())
}

export interface SaveTimelineOptions {
  readonly expectedBaseRevision?: number
  readonly forceRevision?: number
}

interface PendingOverwriteConflictBackups {
  readonly lifecycleGen: number
  readonly sessionGen: number
  readonly paths: Set<string>
}

const lastPersistedRevisionByProject = new Map<string, number>()
const lastRenderedCoverKeyByProject = new Map<string, string>()
const pendingOverwriteConflictBackupsByProject = new Map<
  string,
  PendingOverwriteConflictBackups
>()
const inFlightSavesByProject = new Map<string, number>()
const localSaveSettledListeners = new Set<(projectId: string) => void>()

let projectLifecycleGeneration = 0

export function getProjectLifecycleGeneration(): number {
  return projectLifecycleGeneration
}

export function invalidateActiveProjectLoads(): number {
  projectLifecycleGeneration += 1
  return projectLifecycleGeneration
}

useProjectStore.subscribe((state, prev) => {
  if (state.currentProject?.id !== prev.currentProject?.id) {
    projectLifecycleGeneration += 1
  }
})

export class TimelineSaveAbortedError extends Error {
  readonly projectId: string

  constructor(projectId: string) {
    super(`Save aborted for project ${projectId}: active project or session changed`)
    this.name = 'TimelineSaveAbortedError'
    this.projectId = projectId
  }
}

export function getLastPersistedProjectRevision(projectId: string): number | null {
  return lastPersistedRevisionByProject.get(projectId) ?? null
}

export function setLastPersistedProjectRevision(projectId: string, revision: number): void {
  if (Number.isFinite(revision) && revision >= 0) {
    lastPersistedRevisionByProject.set(projectId, Math.floor(revision))
  }
}

export function seedProjectCoverRenderedRevision(projectId: string, revision: number): void {
  if (Number.isFinite(revision) && revision >= 0) {
    lastRenderedCoverKeyByProject.set(projectId, `${getSessionGeneration()}:${Math.floor(revision)}`)
  }
}

export function clearPersistedProjectRevision(projectId: string): void {
  lastPersistedRevisionByProject.delete(projectId)
  lastRenderedCoverKeyByProject.delete(projectId)
  pendingOverwriteConflictBackupsByProject.delete(projectId)
}

function recordPendingOverwriteConflictBackups(
  projectId: string,
  createdPaths: readonly string[],
  lifecycleGen: number,
  prevSessionGen: number,
  nextSessionGen: number,
): void {
  const existing = pendingOverwriteConflictBackupsByProject.get(projectId)
  const paths = new Set<string>()
  if (
    existing &&
    existing.lifecycleGen === lifecycleGen &&
    existing.sessionGen === prevSessionGen
  ) {
    for (const p of existing.paths) paths.add(p)
  }
  for (const p of createdPaths) paths.add(p)
  if (paths.size === 0) {
    pendingOverwriteConflictBackupsByProject.delete(projectId)
    return
  }
  pendingOverwriteConflictBackupsByProject.set(projectId, {
    lifecycleGen,
    sessionGen: nextSessionGen,
    paths,
  })
}

async function discardPendingOverwriteConflictBackups(
  projectId: string,
  lifecycleGen: number,
  sessionGen: number,
): Promise<void> {
  const entry = pendingOverwriteConflictBackupsByProject.get(projectId)
  if (!entry) return
  pendingOverwriteConflictBackupsByProject.delete(projectId)
  if (entry.lifecycleGen !== lifecycleGen || entry.sessionGen !== sessionGen) {
    return
  }
  const sessionBridge = window.editorHost?.session
  if (!sessionBridge) return
  for (const backupPath of entry.paths) {
    try {
      await sessionBridge.discardJournal(backupPath)
    } catch {}
  }
}

export function isLocalProjectSaveInFlight(projectId: string): boolean {
  return (inFlightSavesByProject.get(projectId) ?? 0) > 0
}

export function subscribeLocalProjectSaveSettled(
  listener: (projectId: string) => void,
): () => void {
  localSaveSettledListeners.add(listener)
  return () => {
    localSaveSettledListeners.delete(listener)
  }
}

function beginLocalProjectSave(projectId: string): void {
  inFlightSavesByProject.set(projectId, (inFlightSavesByProject.get(projectId) ?? 0) + 1)
}

function endLocalProjectSave(projectId: string): void {
  const remaining = Math.max(0, (inFlightSavesByProject.get(projectId) ?? 1) - 1)
  if (remaining === 0) {
    inFlightSavesByProject.delete(projectId)
    for (const listener of [...localSaveSettledListeners]) {
      listener(projectId)
    }
  } else {
    inFlightSavesByProject.set(projectId, remaining)
  }
}

interface CapturedSaveState {
  readonly capturedRevision: number | null
  readonly capturedDirtyVersion: number
  readonly persistenceSnapshot: TimelinePersistenceSnapshot
  readonly sanitizedTimeline: ProjectTimeline
  readonly canonicalDoc: ReturnType<typeof buildCanonicalProjectSnapshot>
}

function captureRevisionLockedSaveSnapshot(): CapturedSaveState {
  const sessionState = useSessionStore.getState()
  const capturedRevision = sessionState.sessionOpen ? sessionState.revision : null
  const capturedDirtyVersion = useTimelineSettingsStore.getState().dirtyVersion
  const persistenceSnapshot = captureTimelinePersistenceSnapshot()
  const sanitizedTimeline = buildTimelineFromPersistenceSnapshot(persistenceSnapshot)
  const canonicalDoc = buildCanonicalProjectSnapshot()
  return {
    capturedRevision,
    capturedDirtyVersion,
    persistenceSnapshot,
    sanitizedTimeline,
    canonicalDoc,
  }
}

function hasCommittedRevisionAdvanced(captured: CapturedSaveState): boolean {
  const sessionState = useSessionStore.getState()
  if (captured.capturedRevision !== null) {
    return !sessionState.sessionOpen || sessionState.revision !== captured.capturedRevision
  }
  return useTimelineSettingsStore.getState().dirtyVersion !== captured.capturedDirtyVersion
}

function hasSaveStateAdvanced(captured: CapturedSaveState): boolean {
  if (hasCommittedRevisionAdvanced(captured)) {
    return true
  }
  const sessionState = useSessionStore.getState()
  if (captured.capturedRevision !== null && sessionState.hasPendingBridgeTasks) {
    return true
  }
  return useTimelineSettingsStore.getState().dirtyVersion !== captured.capturedDirtyVersion
}

export async function saveTimeline(
  projectId: string,
  options?: SaveTimelineOptions,
): Promise<void> {
  const opId = createOperationId()
  const event = logger.startEvent('saveTimeline', opId)
  event.set('projectId', projectId)
  const startLifecycleGen = projectLifecycleGeneration
  const startSessionGen = getSessionGeneration()
  const isSaveSuperseded = (): boolean =>
    projectLifecycleGeneration !== startLifecycleGen ||
    getSessionGeneration() !== startSessionGen ||
    useProjectStore.getState().currentProject?.id !== projectId
  if (isSaveSuperseded()) {
    throw new TimelineSaveAbortedError(projectId)
  }
  beginLocalProjectSave(projectId)

  try {
    await settleTimelineSnapshot()
    if (isSaveSuperseded()) {
      throw new TimelineSaveAbortedError(projectId)
    }

    let saveState = captureRevisionLockedSaveSnapshot()
    const rootTimeline = saveState.persistenceSnapshot.rootTimeline
    const itemsState = { items: rootTimeline.items, tracks: rootTimeline.tracks }
    const transitionsState = { transitions: rootTimeline.transitions }
    const keyframesState = { keyframes: rootTimeline.keyframes }
    const currentFrame = saveState.persistenceSnapshot.currentFrame
    event.merge({
      itemCount: itemsState.items.length,
      trackCount: itemsState.tracks.length,
      transitionCount: transitionsState.transitions.length,
      keyframeCount: keyframesState.keyframes.length,
      currentFrame,
    })
    const liveProject = useProjectStore.getState().currentProject
    const project = await getProject(projectId)
    if (isSaveSuperseded()) throw new TimelineSaveAbortedError(projectId)
    if (!project) throw new Error(`Project not found: ${projectId}`)
    let effectiveMetadata =
      (saveState.canonicalDoc?.id === projectId ? saveState.canonicalDoc.metadata : undefined) ??
      (liveProject?.id === projectId ? liveProject.metadata : undefined) ??
      project.metadata
    event.merge({
      fps: effectiveMetadata?.fps,
      width: effectiveMetadata?.width,
      height: effectiveMetadata?.height,
    })

    let thumbnailId: string | undefined
    const coverContentKey = `${startSessionGen}:${saveState.capturedRevision ?? saveState.capturedDirtyVersion}`
    const contentChanged = lastRenderedCoverKeyByProject.get(projectId) !== coverContentKey
    const shouldRenderCover =
      itemsState.items.length > 0 && (!project.thumbnailId || contentChanged)
    if (shouldRenderCover) {
      try {
        const width = effectiveMetadata?.width || DEFAULT_PROJECT_WIDTH
        const height = effectiveMetadata?.height || DEFAULT_PROJECT_HEIGHT

        const maxThumbWidth = 320
        const maxThumbHeight = 180
        const projectAspectRatio = width / height
        const targetAspectRatio = maxThumbWidth / maxThumbHeight

        let thumbWidth: number
        let thumbHeight: number
        if (projectAspectRatio > targetAspectRatio) {
          thumbWidth = maxThumbWidth
          thumbHeight = Math.round(maxThumbWidth / projectAspectRatio)
        } else {
          thumbHeight = maxThumbHeight
          thumbWidth = Math.round(maxThumbHeight * projectAspectRatio)
        }

        const rootDurationFrames = itemsState.items.reduce(
          (max, item) => Math.max(max, item.from + item.durationInFrames),
          0,
        )
        const coverFrame =
          rootDurationFrames > 1
            ? Math.min(rootDurationFrames - 1, Math.floor(rootDurationFrames / 3))
            : 0

        let thumbnailBlob: Blob | null = null
        if (!isSaveSuperseded()) {
          const renderProjectFrame =
            typeof window !== 'undefined' ? window.editorHost?.media?.renderProjectFrame : undefined
          const snapshot = renderProjectFrame ? buildCanonicalProjectSnapshot() : null
          if (renderProjectFrame && snapshot) {
            const mediaFiles = (snapshot as { media?: Record<string, string> }).media ?? {}
            const dataUrl = await renderProjectFrame(
              JSON.stringify(snapshot),
              coverFrame,
              mediaFiles,
              { width: Math.max(2, thumbWidth), height: Math.max(2, thumbHeight) },
            )
            if (isSaveSuperseded()) {
              throw new TimelineSaveAbortedError(projectId)
            }
            const rawBlob = dataUrlToBlob(dataUrl)
            if (rawBlob && typeof createImageBitmap === 'function') {
              const bitmap = await createImageBitmap(rawBlob)
              try {
                thumbnailBlob = await scaleCanvasToBlob(bitmap, thumbWidth, thumbHeight, 0.85)
              } finally {
                bitmap.close()
              }
            } else {
              thumbnailBlob = rawBlob
            }
          }
        }

        if (isSaveSuperseded()) {
          throw new TimelineSaveAbortedError(projectId)
        }
        if (thumbnailBlob) {
          thumbnailId = `project:${projectId}:cover`
          await saveProjectThumbnail(projectId, thumbnailBlob)
          lastRenderedCoverKeyByProject.set(projectId, coverContentKey)
        }
      } catch (thumbError) {
        if (thumbError instanceof TimelineSaveAbortedError) {
          throw thumbError
        }
        event.set(
          'thumbnailError',
          thumbError instanceof Error ? thumbError.message : String(thumbError),
        )
      }
    }

    if (isSaveSuperseded()) {
      throw new TimelineSaveAbortedError(projectId)
    }

    if (hasSaveStateAdvanced(saveState)) {
      if (useSessionStore.getState().transactionDepth > 0) {
        throw new TimelineSaveAbortedError(projectId)
      }
      await settleTimelineSnapshot()
      if (isSaveSuperseded()) {
        throw new TimelineSaveAbortedError(projectId)
      }
      saveState = captureRevisionLockedSaveSnapshot()
      const freshLiveProject = useProjectStore.getState().currentProject
      effectiveMetadata =
        (saveState.canonicalDoc?.id === projectId ? saveState.canonicalDoc.metadata : undefined) ??
        (freshLiveProject?.id === projectId ? freshLiveProject.metadata : undefined) ??
        project.metadata
    }

    const { sanitizedTimeline, capturedDirtyVersion } = saveState
    const updatedAt = Date.now()
    const allItems: unknown[] = [
      ...(sanitizedTimeline.items ?? []),
      ...(sanitizedTimeline.compositions?.flatMap((c) => c.items ?? []) ?? []),
    ]
    const embeddedMedia = buildProjectMediaMap(
      useMediaLibraryStore.getState().mediaItems,
      getWorkspaceRoot(),
      project.media,
      allItems,
    )
    const canonicalTimeline: ProjectTimeline = {
      ...sanitizedTimeline,
      keyframes: uiKeyframesToCanonical21(
        sanitizedTimeline.keyframes ?? [],
      ) as unknown as ProjectTimeline['keyframes'],
      ...(sanitizedTimeline.compositions
        ? {
            compositions: sanitizedTimeline.compositions.map((c) => ({
              ...c,
              ...(c.keyframes
                ? {
                    keyframes: uiKeyframesToCanonical21(
                      c.keyframes,
                    ) as unknown as ProjectTimeline['keyframes'],
                  }
                : {}),
            })),
          }
        : {}),
    }

    const sessionStore = useSessionStore.getState()
    const savedRevision = sessionStore.sessionOpen ? sessionStore.revision : (project.revision ?? 1)
    if (window.editorHost?.session && window.editorHost.workspace && sessionStore.sessionOpen) {
      const projectDest = await window.editorHost.workspace.resolvePath(
        `projects/${projectId}/project.json`,
      )
      if (isSaveSuperseded() || hasCommittedRevisionAdvanced(saveState)) {
        throw new TimelineSaveAbortedError(projectId)
      }
      const uiMetadataPayload = {
        id: project.id,
        name: project.name,
        ...(project.description !== undefined ? { description: project.description } : {}),
        createdAt: project.createdAt,
        updatedAt,
        duration: project.duration,
        ...(thumbnailId ? { thumbnailId, thumbnail: null } : {}),
        timeline: {
          currentFrame: canonicalTimeline.currentFrame,
          zoomLevel: canonicalTimeline.zoomLevel,
          scrollPosition: canonicalTimeline.scrollPosition,
          ...(canonicalTimeline.subclips ? { subclips: canonicalTimeline.subclips } : {}),
          ...(canonicalTimeline.sourceMarks ? { sourceMarks: canonicalTimeline.sourceMarks } : {}),
          ...(canonicalTimeline.topLevelSequenceIds
            ? { topLevelSequenceIds: canonicalTimeline.topLevelSequenceIds }
            : {}),
        },
      }
      const expectedBase =
        options?.expectedBaseRevision ?? getLastPersistedProjectRevision(projectId) ?? undefined
      const savedRev = await sessionStore.saveSession(
        projectDest,
        JSON.stringify(uiMetadataPayload),
        expectedBase,
      )
      if (savedRev === null) {
        throw new TimelineSaveAbortedError(projectId)
      }
      await discardPendingOverwriteConflictBackups(projectId, startLifecycleGen, startSessionGen)
      const nextRev = savedRev
      if (isSaveSuperseded()) {
        return
      }
      setLastPersistedProjectRevision(projectId, nextRev)
      if (thumbnailId) {
        const latestKey = hasCommittedRevisionAdvanced(saveState)
          ? coverContentKey
          : `${startSessionGen}:${nextRev}`
        lastRenderedCoverKeyByProject.set(projectId, latestKey)
      } else if (!contentChanged && !hasCommittedRevisionAdvanced(saveState)) {
        lastRenderedCoverKeyByProject.set(projectId, `${startSessionGen}:${nextRev}`)
      }
      await updateProjectIndexOnly(projectId, project.name, updatedAt)
      if (isSaveSuperseded()) {
        return
      }
      const nextProject: Project = {
        ...project,
        metadata: effectiveMetadata,
        schemaVersion: CANONICAL_SCHEMA_VERSION,
        revision: nextRev,
        timeline: canonicalTimeline,
        ...(Object.keys(embeddedMedia).length > 0 ? { media: embeddedMedia } : {}),
        ...(thumbnailId ? { thumbnailId, thumbnail: undefined } : {}),
        updatedAt,
      }
      useProjectStore.setState((state) => ({
        currentProject:
          state.currentProject?.id === projectId ? nextProject : state.currentProject,
        projects: state.projects.map((p) => (p.id === projectId ? nextProject : p)),
      }))
    } else {
      if (isSaveSuperseded() || hasCommittedRevisionAdvanced(saveState)) {
        throw new TimelineSaveAbortedError(projectId)
      }
      const expectedBase =
        options?.expectedBaseRevision ?? getLastPersistedProjectRevision(projectId) ?? undefined
      const diskRevision = project.revision ?? 1
      if (expectedBase !== undefined && diskRevision !== expectedBase) {
        throw new RevisionConflictError(
          `revision conflict: expected ${expectedBase}, found ${diskRevision}`,
          { expected: expectedBase, actual: diskRevision },
        )
      }
      const nextRevision = options?.forceRevision ?? savedRevision
      await updateProject(
        projectId,
        {
          metadata: effectiveMetadata,
          schemaVersion: CANONICAL_SCHEMA_VERSION,
          revision: nextRevision,
          timeline: canonicalTimeline,
          ...(Object.keys(embeddedMedia).length > 0 ? { media: embeddedMedia } : {}),
          ...(thumbnailId && { thumbnailId, thumbnail: undefined }),
          updatedAt,
        },
        expectedBase !== undefined ? { expectedBaseRevision: expectedBase } : undefined,
      )
      if (isSaveSuperseded()) {
        return
      }
      setLastPersistedProjectRevision(projectId, nextRevision)
      if (thumbnailId || !contentChanged) {
        lastRenderedCoverKeyByProject.set(projectId, `${startSessionGen}:${capturedDirtyVersion}`)
      }
    }

    if (!isSaveSuperseded()) {
      useTimelineSettingsStore.getState().markClean(capturedDirtyVersion)
    }

    event.success({ updatedAt, thumbnailId })
  } catch (error) {
    event.failure(error)
    throw error
  } finally {
    endLocalProjectSave(projectId)
  }
}

export async function saveTimelineOverwritingExternalRevision(
  projectId: string,
  diskRevision: number,
): Promise<boolean> {
  const startLifecycleGen = projectLifecycleGeneration
  const isSuperseded = (expectedSessionGen?: number): boolean => {
    if (projectLifecycleGeneration !== startLifecycleGen) return true
    if (expectedSessionGen !== undefined && getSessionGeneration() !== expectedSessionGen) {
      return true
    }
    return useProjectStore.getState().currentProject?.id !== projectId
  }
  if (isSuperseded()) {
    return false
  }

  await settleTimelineSnapshot()
  if (isSuperseded()) {
    return false
  }

  const startSessionGen = getSessionGeneration()
  const sessionStore = useSessionStore.getState()
  try {
    if (window.editorHost?.session && window.editorHost.workspace && sessionStore.sessionOpen) {
      if (sessionStore.revision > diskRevision) {
        await saveTimeline(projectId, { expectedBaseRevision: diskRevision })
        return !isSuperseded(startSessionGen)
      }
      const currentDisk = await getProject(projectId)
      if (isSuperseded(startSessionGen)) {
        return false
      }
      const currentDiskRevision = currentDisk?.revision ?? 1
      if (currentDisk && currentDiskRevision !== diskRevision) {
        throw new RevisionConflictError(
          `revision conflict: expected ${diskRevision}, found ${currentDiskRevision}`,
          { expected: diskRevision, actual: currentDiskRevision },
        )
      }
      const nextRevision = diskRevision + 1
      if (getLastPersistedProjectRevision(projectId) === null) {
        setLastPersistedProjectRevision(projectId, Math.min(sessionStore.revision, diskRevision))
      }
      const journalPath = await window.editorHost.workspace.resolvePath(
        `projects/${projectId}/session.journal.ndjson`,
      )
      if (isSuperseded(startSessionGen)) {
        return false
      }
      const beforeConflictState = await captureConflictBackupState(projectId, journalPath)
      if (isSuperseded(startSessionGen)) {
        return false
      }
      await settleTimelineSnapshot()
      if (isSuperseded(startSessionGen)) {
        return false
      }
      const canonicalDoc = buildCanonicalProjectSnapshot()
      if (!canonicalDoc || canonicalDoc.id !== projectId) {
        return false
      }
      const expectedOpenGen = startSessionGen + 1
      await sessionStore.openSessionForProject(
        projectId,
        { ...canonicalDoc, revision: nextRevision },
        journalPath,
        canonicalDoc.media,
        { skipJournalRecovery: true },
      )
      if (isSuperseded(expectedOpenGen)) {
        return false
      }
      const createdBackups = await detectNewConflictBackups(
        projectId,
        journalPath,
        beforeConflictState,
      )
      if (isSuperseded(expectedOpenGen)) {
        return false
      }
      recordPendingOverwriteConflictBackups(
        projectId,
        createdBackups,
        startLifecycleGen,
        startSessionGen,
        expectedOpenGen,
      )
      useSessionStore.getState().clearHistory()
      await saveTimeline(projectId, { expectedBaseRevision: diskRevision })
      return !isSuperseded(expectedOpenGen)
    }
    if (isSuperseded(startSessionGen)) {
      return false
    }
    const nextRevision = Math.max(sessionStore.revision, diskRevision) + 1
    await saveTimeline(projectId, {
      expectedBaseRevision: diskRevision,
      forceRevision: nextRevision,
    })
    return !isSuperseded(startSessionGen)
  } catch (error) {
    if (error instanceof TimelineSaveAbortedError) {
      return false
    }
    throw error
  }
}
