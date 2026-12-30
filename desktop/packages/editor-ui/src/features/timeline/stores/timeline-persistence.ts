import type { LoadTimelineOptions } from '../types'
import { useSelectionStore } from '@/shared/state/selection'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import type { CompositionEditorKind, ProjectTimeline, Project } from '@/types/project'
import { createLogger } from '@/shared/logging/logger'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { usePlaybackStore } from '@/shared/state/playback'
import { DEFAULT_TRACK_HEIGHT } from '../constants'
import { createDefaultClassicTracks } from '../utils/classic-tracks'
import { loadTrackHeightOverrides } from '../utils/track-heights'
import { useZoomStore } from './zoom-store'
import { useItemsStore } from './items-store'
import { useTransitionsStore } from './transitions-store'
import { useKeyframesStore } from './keyframes-store'
import { useMarkersStore } from './markers-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { getEditorExtensions } from '@/extensions'
import { useTimelineSettingsStore } from './timeline-settings-store'
import {
  getSessionGeneration,
  getSessionMutationEpoch,
  useSessionStore,
} from './session-store'
import { useCompositionsStore, type SubComposition } from './compositions-store'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useSequencesStore } from './sequences-store'
import { getProject, updateProject } from '@/infrastructure/storage'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { importMediaLibraryService } from '@/features/timeline/deps/media-library-service'
import { validateProjectMediaReferences } from '@/features/timeline/utils/media-validation'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useMixerStore } from '@/features/timeline/deps/audio-mixer-store'
import { useSettingsStore } from '@/features/timeline/deps/settings-contract'
import {
  CANONICAL_SCHEMA_VERSION,
  migrateProject,
  requiresLegacyUpgrade,
} from '@/shared/projects/migrations'
import {
  buildCanonicalProjectSnapshot,
  hydrateKeyframesWithSeparated,
  resetRuntimeMediaOverlay,
} from './session-projection'
import { getEffectiveTimelineMaxFrame, sanitizeInOutPoints } from '../utils/in-out-points'
import { reverseConformService } from '../services/reverse-conform-service'
import {
  reconcileSubclipsWithMedia,
  restoreSubclipTimelineFields,
  useSubclipsStore,
} from '@/studio/subclips'
import { useSourcePlayerStore } from '@/shared/state/source-player'
import {
  repairLegacyProjectAvLayouts,
  sanitizeTimelineEphemeralFields,
} from './timeline-persistence-repair'
import {
  getProjectLifecycleGeneration,
  invalidateActiveProjectLoads,
  seedProjectCoverRenderedRevision,
  setLastPersistedProjectRevision,
} from './timeline-persistence-save'

export {
  buildTimelineFromStores,
  clearPersistedProjectRevision,
  getLastPersistedProjectRevision,
  isLocalProjectSaveInFlight,
  registerTimelineProjectSaver,
  saveTimeline,
  saveTimelineOverwritingExternalRevision,
  setLastPersistedProjectRevision,
  subscribeLocalProjectSaveSettled,
  TimelineSaveAbortedError,
} from './timeline-persistence-save'

const logger = createLogger('TimelineStore')

export interface ReloadTimelineFromExternalProjectOptions {
  readonly allowDiscardDirty?: boolean
}

export type ReloadExternalProjectResult =
  | { readonly status: 'reloaded'; readonly revision: number }
  | { readonly status: 'aborted'; readonly reason: 'local-edits' | 'superseded' }

interface PreparedTimelineHydration {
  project: Project
  hasTracks: boolean
  mediaLifecycle: ReturnType<typeof getEditorExtensions>['mediaLifecycle']
  sortedTracks: Array<ProjectTimeline['tracks'][number]>
  sanitizedInOutPoints: { inPoint: number | null; outPoint: number | null }
  hydratedItems: TimelineItem[]
  hydratedCompositions: SubComposition[]
}

async function prepareTimelineHydration(
  project: Project,
  options?: { shouldAbort?: () => boolean },
): Promise<PreparedTimelineHydration | null> {
  const hasTracks = Boolean(project.timeline && project.timeline.tracks?.length > 0)
  const mediaLifecycle = getEditorExtensions().mediaLifecycle
  const withDefaultLabel = (items: TimelineItem[]): TimelineItem[] =>
    items.map((item) => ({
      ...item,
      label: item.label ?? item.id ?? 'Clip',
    }))

  // Phase A: perform all async hydration before mutating any store so an aborted external reload
  // never leaves partial state or wipes an edit or drag that started during hydration.
  let sortedTracks: Array<ProjectTimeline['tracks'][number]> = []
  let sanitizedInOutPoints: { inPoint: number | null; outPoint: number | null } = {
    inPoint: null,
    outPoint: null,
  }
  let hydratedItems: TimelineItem[] = []
  let hydratedCompositions: SubComposition[] = []

  if (hasTracks && project.timeline) {
    const t = project.timeline
    logger.debug('hydrateTimelineStoresFromProject: loading existing timeline', {
      tracksCount: t.tracks?.length ?? 0,
      itemsCount: t.items?.length ?? 0,
      keyframesCount: t.keyframes?.length ?? 0,
      transitionsCount: t.transitions?.length ?? 0,
      schemaVersion: project.schemaVersion ?? 1,
    })

    sortedTracks = [...(t.tracks || [])]
      .map((track, index) => ({ track, originalIndex: index }))
      .sort((a, b) => (a.track.order ?? a.originalIndex) - (b.track.order ?? b.originalIndex))
      .map(({ track }) => ({
        ...track,
        name: track.name ?? track.id,
        height: track.height ?? DEFAULT_TRACK_HEIGHT,
        items: [],
      }))

    const projectFps = project.metadata?.fps || 30
    sanitizedInOutPoints = sanitizeInOutPoints({
      inPoint: t.inPoint ?? null,
      outPoint: t.outPoint ?? null,
      maxFrame: getEffectiveTimelineMaxFrame((t.items || []) as TimelineItem[], projectFps),
    })

    const reverseHydrated = await reverseConformService.hydrateItems(
      withDefaultLabel((t.items || []) as TimelineItem[]),
    )
    if (options?.shouldAbort?.()) return null
    hydratedItems = mediaLifecycle?.hydrateTimelineItems
      ? await mediaLifecycle.hydrateTimelineItems(reverseHydrated)
      : reverseHydrated
    if (options?.shouldAbort?.()) return null

    if (t.compositions && t.compositions.length > 0) {
      hydratedCompositions = await Promise.all(
        t.compositions.map(async (c) => {
          const compWithExtras = c as typeof c & {
            cameras?: unknown[]
            lights?: unknown[]
            scene3d?: Record<string, unknown>
            separatedVectorProperties?: Record<string, string[]>
          }
          const rev = await reverseConformService.hydrateItems(
            withDefaultLabel(c.items as TimelineItem[]),
          )
          const items = mediaLifecycle?.hydrateTimelineItems
            ? await mediaLifecycle.hydrateTimelineItems(rev)
            : rev
          return {
            id: c.id,
            name: c.name ?? c.id,
            editorKind: (c.editorKind === 'composite-2d'
              ? 'composite-2d'
              : 'sequence') as CompositionEditorKind,
            items,
            tracks: c.tracks.map((tr) => ({
              ...tr,
              name: tr.name ?? tr.id,
              height: tr.height ?? DEFAULT_TRACK_HEIGHT,
            })) as TimelineTrack[],
            transitions: (c.transitions ?? []) as Transition[],
            keyframes: hydrateKeyframesWithSeparated(
              c.keyframes ?? [],
              new Set(items.map((item) => item.id)),
              compWithExtras.separatedVectorProperties,
            ),
            fps: c.fps,
            width: c.width,
            height: c.height,
            durationInFrames: c.durationInFrames,
            ...(c.backgroundColor && { backgroundColor: c.backgroundColor }),
            compositionControls: c.compositionControls,
            ...(c.busAudioEq && { busAudioEq: c.busAudioEq }),
            markers: c.markers ?? [],
            inPoint: c.inPoint ?? null,
            outPoint: c.outPoint ?? null,
            ...(Array.isArray(compWithExtras.cameras) && compWithExtras.cameras.length > 0
              ? { cameras: compWithExtras.cameras }
              : {}),
            ...(Array.isArray(compWithExtras.lights) && compWithExtras.lights.length > 0
              ? { lights: compWithExtras.lights }
              : {}),
            ...(compWithExtras.scene3d && typeof compWithExtras.scene3d === 'object'
              ? { scene3d: compWithExtras.scene3d }
              : {}),
          }
        }),
      )
      if (options?.shouldAbort?.()) return null
    }
  }

  if (options?.shouldAbort?.()) return null
  return {
    project,
    hasTracks,
    mediaLifecycle,
    sortedTracks,
    sanitizedInOutPoints,
    hydratedItems,
    hydratedCompositions,
  }
}

function commitPreparedTimelineHydration(prepared: PreparedTimelineHydration): void {
  const {
    project,
    hasTracks,
    mediaLifecycle,
    sortedTracks,
    sanitizedInOutPoints,
    hydratedItems,
    hydratedCompositions,
  } = prepared

  resetRuntimeMediaOverlay()
  useCompositionNavigationStore.getState().resetToRoot()
  loadTrackHeightOverrides(project.id)
  useMixerStore.getState().resetForProject(project.timeline?.audioBuses ?? [])

  if (hasTracks && project.timeline) {
    const t = project.timeline
    useItemsStore.getState().setTracks(sortedTracks as TimelineTrack[])
    useItemsStore.getState().setItems(hydratedItems)
    mediaLifecycle?.onTimelineHydrated?.(hydratedItems)
    useTransitionsStore.getState().setTransitions((t.transitions || []) as Transition[])
    const rootSeparated = (
      t as ProjectTimeline & { separatedVectorProperties?: Record<string, string[]> }
    ).separatedVectorProperties
    useKeyframesStore
      .getState()
      .setKeyframes(
        hydrateKeyframesWithSeparated(
          t.keyframes || [],
          new Set(hydratedItems.map((item) => item.id)),
          rootSeparated,
        ),
      )
    useMarkersStore.getState().setMarkers(t.markers || [])
    const autoMark = (t as ProjectTimeline & { autoMark?: 'in' | 'out' | null }).autoMark ?? null
    useMarkersStore
      .getState()
      .setInOutPoints(sanitizedInOutPoints.inPoint, sanitizedInOutPoints.outPoint, autoMark)
    useTimelineSettingsStore.getState().setScrollPosition(t.scrollPosition || 0)
    const timelineWith3d = t as ProjectTimeline & {
      cameras?: unknown[]
      lights?: unknown[]
      scene3d?: Record<string, unknown>
    }
    useTimelineSettingsStore
      .getState()
      .setRootCameras(Array.isArray(timelineWith3d.cameras) ? timelineWith3d.cameras : [])
    useTimelineSettingsStore
      .getState()
      .setRootLights(Array.isArray(timelineWith3d.lights) ? timelineWith3d.lights : [])
    useTimelineSettingsStore
      .getState()
      .setRootScene3d(
        timelineWith3d.scene3d && typeof timelineWith3d.scene3d === 'object'
          ? timelineWith3d.scene3d
          : null,
      )
    usePlaybackStore.getState().setBusAudioEq(t.busAudioEq)
    usePlaybackStore.getState().setMasterBusDb(t.masterBusDb ?? 0)
    useCompositionsStore.getState().setCompositions(hydratedCompositions)

    const hydratedSequenceIds = new Set(
      useCompositionsStore
        .getState()
        .compositions.filter((composition) => composition.editorKind === 'sequence')
        .map((c) => c.id),
    )
    useSequencesStore.getState().reset()
    useSequencesStore
      .getState()
      .setTopLevelSequenceIds(
        (t.topLevelSequenceIds ?? []).filter((id) => hydratedSequenceIds.has(id)),
      )

    if (t.zoomLevel !== undefined) {
      useZoomStore.getState().setZoomLevelSynchronized(t.zoomLevel)
    } else {
      useZoomStore.getState().setZoomLevelSynchronized(1)
    }
    if (t.currentFrame !== undefined) {
      usePlaybackStore.getState().setCurrentFrame(t.currentFrame)
    } else {
      usePlaybackStore.getState().setCurrentFrame(0)
    }
  } else {
    logger.debug('hydrateTimelineStoresFromProject: initializing new project with default track')

    useItemsStore.getState().setTracks(createDefaultClassicTracks())
    useItemsStore.getState().setItems([])
    useTransitionsStore.getState().setTransitions([])
    useKeyframesStore.getState().setKeyframes([])
    useMarkersStore.getState().setMarkers([])
    useMarkersStore.getState().setInPoint(null)
    useMarkersStore.getState().setOutPoint(null)
    useCompositionsStore.getState().setCompositions([])
    useSequencesStore.getState().reset()
    useTimelineSettingsStore.getState().setScrollPosition(0)
    useTimelineSettingsStore.getState().setRootCameras([])
    useTimelineSettingsStore.getState().setRootLights([])
    useTimelineSettingsStore.getState().setRootScene3d(null)
    useZoomStore.getState().setZoomLevelSynchronized(1)
    usePlaybackStore.getState().setCurrentFrame(0)
    usePlaybackStore.getState().setBusAudioEq(undefined)
  }

  restoreSubclipTimelineFields(project.timeline ?? undefined)

  useTimelineSettingsStore.getState().setFps(project.metadata?.fps || 30)
  useTimelineSettingsStore.getState().setSnapEnabled(useSettingsStore.getState().snapEnabled)
  useTimelineSettingsStore.getState().markClean()

  // The editor mounts the project without its stored revision. The session opens at the snapshot's revision, and the
  // engine checks the first save against it, so it must be the file's own.
  useProjectStore.setState((state) =>
    state.currentProject?.id === project.id
      ? { currentProject: { ...state.currentProject, revision: project.revision } }
      : state,
  )

  useSessionStore.getState().clearHistory()
}

export async function hydrateTimelineStoresFromProject(
  project: Project,
  options?: { shouldAbort?: () => boolean },
): Promise<boolean> {
  const prepared = await prepareTimelineHydration(project, options)
  if (!prepared || options?.shouldAbort?.()) return false
  commitPreparedTimelineHydration(prepared)
  return true
}

const inFlightTimelineLoads = new Map<string, Promise<void>>()
let timelineLoadQueueTail: Promise<void> | null = null
let activeExternalReloadCount = 0

function getTimelineLoadKey(projectId: string, options: LoadTimelineOptions): string {
  return JSON.stringify([projectId, options.allowProjectUpgrade === true])
}

export function loadTimeline(projectId: string, options: LoadTimelineOptions = {}): Promise<void> {
  const loadKey = getTimelineLoadKey(projectId, options)
  const inFlightLoad = inFlightTimelineLoads.get(loadKey)
  if (inFlightLoad) return inFlightLoad

  invalidateActiveProjectLoads()
  useTimelineSettingsStore.getState().setTimelineLoading(true)
  const queueStart = timelineLoadQueueTail
    ? timelineLoadQueueTail.catch(() => undefined)
    : Promise.resolve()

  let pendingLoad: Promise<void>
  pendingLoad = queueStart
    .then(() => loadTimelineOnce(projectId, options))
    .finally(() => {
      if (inFlightTimelineLoads.get(loadKey) === pendingLoad) {
        inFlightTimelineLoads.delete(loadKey)
      }
      if (timelineLoadQueueTail === pendingLoad) {
        timelineLoadQueueTail = null
        if (activeExternalReloadCount === 0) {
          useTimelineSettingsStore.getState().setTimelineLoading(false)
        }
      }
    })
  inFlightTimelineLoads.set(loadKey, pendingLoad)
  timelineLoadQueueTail = pendingLoad
  return pendingLoad
}

async function reconcileSubclipsWithProjectMedia(projectId: string): Promise<void> {
  if (
    useSubclipsStore.getState().subclips.length === 0 &&
    Object.keys(useSourcePlayerStore.getState().marksByKey).length === 0
  ) {
    return
  }
  const { mediaLibraryService } = await importMediaLibraryService()
  reconcileSubclipsWithMedia(await mediaLibraryService.getMediaForProject(projectId))
}

async function loadTimelineOnce(
  projectId: string,
  options: LoadTimelineOptions = {},
): Promise<void> {
  try {
    const rawProject = await getProject(projectId)
    if (!rawProject) {
      throw new Error(`Project not found: ${projectId}`)
    }

    const storedSchemaVersion = rawProject.schemaVersion ?? 1
    const requiresUpgrade = requiresLegacyUpgrade(rawProject.schemaVersion)
    if (requiresUpgrade && !options.allowProjectUpgrade) {
      throw new Error(
        `Project schema v${storedSchemaVersion} requires confirmation before upgrading to v${CANONICAL_SCHEMA_VERSION}`,
      )
    }

    const migrationResult = migrateProject(rawProject)
    const repairedLegacyLayouts = await repairLegacyProjectAvLayouts(migrationResult.project)
    const sanitizedTimeline = repairedLegacyLayouts.project.timeline
      ? sanitizeTimelineEphemeralFields(repairedLegacyLayouts.project.timeline)
      : { timeline: repairedLegacyLayouts.project.timeline, cleaned: false }
    const project = sanitizedTimeline.cleaned
      ? {
          ...repairedLegacyLayouts.project,
          timeline: sanitizedTimeline.timeline,
        }
      : repairedLegacyLayouts.project

    if (migrationResult.migrated || repairedLegacyLayouts.repaired || sanitizedTimeline.cleaned) {
      if (migrationResult.appliedMigrations.length > 0) {
        logger.info(
          `Migrated project from v${migrationResult.fromVersion} to v${migrationResult.toVersion}`,
          { migrations: migrationResult.appliedMigrations },
        )
      } else if (sanitizedTimeline.cleaned) {
        logger.info('Removed ephemeral thumbnail URLs from stored timeline items', { projectId })
      } else if (repairedLegacyLayouts.repaired) {
        logger.info('Repaired legacy A/V track layout for project', { projectId })
      } else {
        logger.debug('Project normalized with current defaults')
      }

      await updateProject(projectId, {
        ...project,
        schemaVersion: CANONICAL_SCHEMA_VERSION,
        revision: project.revision ?? 1,
      })
      logger.debug('Saved migrated project to storage')
    }

    await hydrateTimelineStoresFromProject(project)

    if (window.editorHost?.session && window.editorHost.workspace) {
      try {
        const journalPath = await window.editorHost.workspace.resolvePath(
          `projects/${projectId}/session.journal.ndjson`,
        )
        const canonicalDoc = buildCanonicalProjectSnapshot()
        const projectTimeline = project.timeline as
          | { items?: unknown[]; compositions?: Array<{ items?: unknown[] }> }
          | undefined
        const allItems: unknown[] = [
          ...(projectTimeline?.items ?? []),
          ...(projectTimeline?.compositions?.flatMap((c) => c.items ?? []) ?? []),
        ]
        const mediaMap = buildProjectMediaMap(
          useMediaLibraryStore.getState().mediaItems,
          getWorkspaceRoot(),
          (project as { media?: Record<string, string> }).media,
          allItems,
        )
        if (canonicalDoc) {
          await useSessionStore
            .getState()
            .openSessionForProject(projectId, canonicalDoc, journalPath, mediaMap)
        }
      } catch (sessionError) {
        logger.warn('Failed to open engine session:', sessionError)
      }
    }

    const sessionState = useSessionStore.getState()
    const loadedRevision = sessionState.sessionOpen
      ? sessionState.revision
      : sessionState.pendingRecovery && sessionState.pendingRecovery.status.baseRevision > 0
        ? Math.min(project.revision ?? 1, sessionState.pendingRecovery.status.baseRevision)
        : (project.revision ?? 1)
    setLastPersistedProjectRevision(projectId, loadedRevision)
    if (project.thumbnailId) {
      seedProjectCoverRenderedRevision(projectId, loadedRevision)
    }

    await reconcileSubclipsWithProjectMedia(projectId)

    const loadedItems = useItemsStore.getState().items
    const orphans = await validateProjectMediaReferences({
      rootItems: loadedItems,
      compositions: useCompositionsStore.getState().compositions,
      projectId,
    })
    if (orphans.length > 0) {
      logger.warn(`Found ${orphans.length} orphaned clip(s) referencing deleted media`)
      useMediaLibraryStore.getState().setOrphanedClips(orphans)
      useMediaLibraryStore.getState().openOrphanedClipsDialog()
    } else {
      useMediaLibraryStore.getState().closeOrphanedClipsDialog()
      useMediaLibraryStore.getState().setOrphanedClips([])
    }
  } catch (error) {
    logger.error('Failed to load timeline:', error)
    throw error
  }
}

export async function reloadTimelineFromExternalProject(
  projectId: string,
  rawProject: Project,
  options?: ReloadTimelineFromExternalProjectOptions,
): Promise<ReloadExternalProjectResult> {
  if (requiresLegacyUpgrade(rawProject.schemaVersion)) {
    throw new Error(
      `Project schema v${rawProject.schemaVersion ?? 1} requires upgrade before reloading`,
    )
  }

  if (useProjectStore.getState().currentProject?.id !== projectId) {
    return { status: 'aborted', reason: 'superseded' }
  }

  const reloadGen = invalidateActiveProjectLoads()
  const startSessionGen = getSessionGeneration()
  const startDirtyVersion = useTimelineSettingsStore.getState().dirtyVersion
  const startSessionRevision = useSessionStore.getState().revision
  const startMutationEpoch = getSessionMutationEpoch()
  const isSupersededBeforeCommit = (): boolean =>
    reloadGen !== getProjectLifecycleGeneration() ||
    getSessionGeneration() !== startSessionGen ||
    useProjectStore.getState().currentProject?.id !== projectId
  const isSupersededAfterOpen = (expectedSessionGen: number): boolean =>
    reloadGen !== getProjectLifecycleGeneration() ||
    getSessionGeneration() !== expectedSessionGen ||
    useProjectStore.getState().currentProject?.id !== projectId
  const hasLocalEdit = (): boolean => {
    if (options?.allowDiscardDirty) return false
    const curSettings = useTimelineSettingsStore.getState()
    const curSession = useSessionStore.getState()
    return (
      getSessionMutationEpoch() !== startMutationEpoch ||
      curSettings.isDirty ||
      curSettings.dirtyVersion !== startDirtyVersion ||
      curSession.revision !== startSessionRevision ||
      curSession.hasPendingBridgeTasks ||
      curSession.transactionDepth > 0 ||
      curSession.pendingRecovery !== null ||
      Boolean(useSelectionStore.getState().dragState?.isDragging)
    )
  }

  const migrationResult = migrateProject(rawProject)
  const sanitizedTimeline = migrationResult.project.timeline
    ? sanitizeTimelineEphemeralFields(migrationResult.project.timeline)
    : { timeline: migrationResult.project.timeline, cleaned: false }
  const project: Project = sanitizedTimeline.cleaned
    ? {
        ...migrationResult.project,
        id: projectId,
        timeline: sanitizedTimeline.timeline,
      }
    : {
        ...migrationResult.project,
        id: projectId,
      }

  activeExternalReloadCount += 1
  useTimelineSettingsStore.getState().setTimelineLoading(true)
  try {
    if (!options?.allowDiscardDirty) {
      const curSettings = useTimelineSettingsStore.getState()
      const curSession = useSessionStore.getState()
      if (
        curSettings.isDirty ||
        curSession.transactionDepth > 0 ||
        curSession.pendingRecovery !== null ||
        Boolean(useSelectionStore.getState().dragState?.isDragging)
      ) {
        return { status: 'aborted', reason: 'local-edits' }
      }
    }

    await useSessionStore.getState().flush()
    if (isSupersededBeforeCommit()) {
      return { status: 'aborted', reason: 'superseded' }
    }
    if (hasLocalEdit()) {
      return { status: 'aborted', reason: 'local-edits' }
    }

    const journalPath =
      window.editorHost?.session && window.editorHost.workspace
        ? await window.editorHost.workspace.resolvePath(
            `projects/${projectId}/session.journal.ndjson`,
          )
        : null

    if (isSupersededBeforeCommit()) {
      return { status: 'aborted', reason: 'superseded' }
    }
    if (hasLocalEdit()) {
      return { status: 'aborted', reason: 'local-edits' }
    }

    const prepared = await prepareTimelineHydration(project, {
      shouldAbort: () => isSupersededBeforeCommit() || hasLocalEdit(),
    })
    if (isSupersededBeforeCommit()) {
      return { status: 'aborted', reason: 'superseded' }
    }
    if (!prepared || hasLocalEdit()) {
      return { status: 'aborted', reason: 'local-edits' }
    }

    // Phase B: synchronous cutover from detaching the old session through invoking
    // `openSessionForProject` (which bumps `sessionGeneration` before its first await) with zero
    // microtask gaps so store subscriptions (e.g. masterBusDb) cannot dispatch against the old
    // session.
    const playbackBefore = usePlaybackStore.getState()
    const wasPlaying = playbackBefore.isPlaying
    const prevFrame = playbackBefore.currentFrame
    const prevZoom = useZoomStore.getState().level
    const prevScroll = useTimelineSettingsStore.getState().scrollPosition
    const prevBreadcrumbs = [...useCompositionNavigationStore.getState().breadcrumbs]
    const prevSelectedItemIds = [...useSelectionStore.getState().selectedItemIds]

    useSessionStore.getState().resetSession()
    const detachedSessionGen = getSessionGeneration()

    commitPreparedTimelineHydration(prepared)

    if (wasPlaying) {
      usePlaybackStore.getState().pause()
      if (!usePreviewBridgeStore.getState().requestRedraw) {
        window.editorHost?.playback?.stop()
      }
    }
    usePlaybackStore.getState().setPreviewFrame(null)

    useProjectStore.setState((state) => ({
      currentProject: state.currentProject?.id === projectId ? project : state.currentProject,
      projects: state.projects.map((p) => (p.id === projectId ? project : p)),
    }))

    const navStore = useCompositionNavigationStore.getState()
    const compositionsStore = useCompositionsStore.getState()
    if (prevBreadcrumbs.length > 0) {
      const firstCrumb = prevBreadcrumbs[0]
      const rootValid =
        !firstCrumb?.compositionId ||
        Boolean(compositionsStore.getComposition(firstCrumb.compositionId))
      if (rootValid) {
        if (firstCrumb?.compositionId) {
          navStore.switchToSequence(firstCrumb.compositionId)
        }
        for (const crumb of prevBreadcrumbs.slice(1)) {
          if (!crumb.compositionId) continue
          const comp = useCompositionsStore.getState().getComposition(crumb.compositionId)
          if (!comp) break
          useCompositionNavigationStore
            .getState()
            .enterComposition(crumb.compositionId, comp.name, crumb.entryItemId)
        }
      }
    }

    useZoomStore.getState().setZoomLevelSynchronized(prevZoom)
    useTimelineSettingsStore.getState().setScrollPosition(prevScroll)

    const activeCompId = useCompositionNavigationStore.getState().activeCompositionId
    const activeComp = activeCompId
      ? useCompositionsStore.getState().getComposition(activeCompId)
      : undefined
    const maxItemEndFrame = useItemsStore.getState().maxItemEndFrame
    const totalFrames =
      activeComp?.editorKind === 'composite-2d'
        ? Math.max(1, activeComp.durationInFrames)
        : Math.max(1, maxItemEndFrame)
    const clampedFrame =
      maxItemEndFrame > 0 || activeComp?.editorKind === 'composite-2d'
        ? Math.max(0, Math.min(prevFrame, totalFrames - 1))
        : 0
    usePlaybackStore.getState().setCurrentFrame(clampedFrame)

    const itemById = useItemsStore.getState().itemById
    const survivingSelection = prevSelectedItemIds.filter((id) => id in itemById)
    if (survivingSelection.length > 0) {
      useSelectionStore.getState().selectItems(survivingSelection)
    } else {
      useSelectionStore.getState().clearSelection()
    }

    useTimelineSettingsStore.getState().markClean()
    setLastPersistedProjectRevision(projectId, project.revision ?? 1)

    let expectedSessionGen = detachedSessionGen
    if (journalPath !== null) {
      const canonicalDoc = buildCanonicalProjectSnapshot()
      const projectTimeline = project.timeline as
        | { items?: unknown[]; compositions?: Array<{ items?: unknown[] }> }
        | undefined
      const allItems: unknown[] = [
        ...(projectTimeline?.items ?? []),
        ...(projectTimeline?.compositions?.flatMap((c) => c.items ?? []) ?? []),
      ]
      const mediaMap = buildProjectMediaMap(
        useMediaLibraryStore.getState().mediaItems,
        getWorkspaceRoot(),
        (project as { media?: Record<string, string> }).media,
        allItems,
      )
      if (canonicalDoc && canonicalDoc.id === projectId) {
        expectedSessionGen = detachedSessionGen + 1
        await useSessionStore
          .getState()
          .openSessionForProject(projectId, canonicalDoc, journalPath, mediaMap, {
            skipJournalRecovery: true,
          })
        if (isSupersededAfterOpen(expectedSessionGen)) {
          return { status: 'aborted', reason: 'superseded' }
        }
      }
    } else {
      useSessionStore.setState({ revision: project.revision ?? 1 })
    }

    if (isSupersededAfterOpen(expectedSessionGen)) {
      return { status: 'aborted', reason: 'superseded' }
    }

    const nextRevision = useSessionStore.getState().sessionOpen
      ? useSessionStore.getState().revision
      : (project.revision ?? 1)
    setLastPersistedProjectRevision(projectId, nextRevision)

    const requestRedraw = usePreviewBridgeStore.getState().requestRedraw
    if (requestRedraw) {
      requestRedraw()
    } else {
      window.editorHost?.playback?.seek(clampedFrame)
    }

    return { status: 'reloaded', revision: nextRevision }
  } finally {
    activeExternalReloadCount = Math.max(0, activeExternalReloadCount - 1)
    if (activeExternalReloadCount === 0 && timelineLoadQueueTail === null) {
      useTimelineSettingsStore.getState().setTimelineLoading(false)
    }
  }
}
