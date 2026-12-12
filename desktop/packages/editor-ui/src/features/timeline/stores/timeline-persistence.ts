import type { LoadTimelineOptions } from '../types'
import { RevisionConflictError } from '@editor/host-bridge'
import { useSelectionStore } from '@/shared/state/selection'
import {
  cloneVectorKeyframe,
  getDirectPropertyLinks,
  getPropertyExpressions,
  type ItemKeyframes,
} from '@/types/keyframe'
import type {
  AudioItem,
  CompositionItem,
  ProjectMarker,
  TimelineItem,
  TimelineTrack,
} from '@/types/timeline'
import type { AudioBus, AudioEqSettings } from '@/types/audio'
import type { Transition } from '@/types/transition'
import type { CompositionEditorKind, ProjectTimeline, Project } from '@/types/project'

import { createLogger, createOperationId } from '@/shared/logging/logger'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { usePlaybackStore } from '@/shared/state/playback'
import { DEFAULT_TRACK_HEIGHT } from '../constants'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import {
  createClassicTrack,
  createDefaultClassicTracks,
  findNearestTrackByKind,
  getAdjacentTrackOrder,
  getTrackKind,
} from '../utils/classic-tracks'
import { loadTrackHeightOverrides } from '../utils/track-heights'
import { timelineToSourceFrames } from '../utils/source-calculations'
import { useZoomStore } from './zoom-store'
import { useItemsStore } from './items-store'
import { useTransitionsStore } from './transitions-store'
import { useKeyframesStore } from './keyframes-store'
import { useMarkersStore } from './markers-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { getEditorExtensions } from '@/extensions'
import { useTimelineSettingsStore } from './timeline-settings-store'
import {
  ROOT_HISTORY_CONTEXT,
  getSessionMutationEpoch,
  settleTimelineSnapshot,
  useSessionStore,
} from './session-store'
import { useCompositionsStore, type SubComposition } from './compositions-store'
import { getActiveTabId, useCompositionNavigationStore } from './composition-navigation-store'
import { useSequencesStore } from './sequences-store'
import { getProject, saveProjectThumbnail, updateProject, updateProjectIndexOnly } from '@/infrastructure/storage'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import {
  importCanvasRenderOrchestrator,
  convertTimelineToComposition,
} from '@/features/timeline/deps/export-contract'
import { resolveMediaUrls } from '@/features/timeline/deps/media-library-resolver'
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
  canonical21ToUiKeyframes,
  uiKeyframesToCanonical21,
} from './session-projection'
import {
  needsLegacyAvTrackLayoutRepair,
  repairLegacyAvTrackLayout,
} from '@/features/timeline/utils/legacy-av-track-repair'
import { splitUnpairedVideoAudio } from '@/features/timeline/utils/embedded-audio-split'
import { getCompositionOwnedAudioSources } from '@/features/timeline/utils/composition-clip-summary'
import {
  getLinkedCompositionAudioCompanion,
  isCompositionAudioItem,
} from '@/shared/utils/linked-media'
import { getEffectiveTimelineMaxFrame, sanitizeInOutPoints } from '../utils/in-out-points'
import { reverseConformService } from '../services/reverse-conform-service'
import {
  buildSubclipTimelineFields,
  reconcileSubclipsWithMedia,
  restoreSubclipTimelineFields,
  useSubclipsStore,
} from '@/studio/subclips'
import { useSourcePlayerStore } from '@/shared/state/source-player'
import {
  getCurrentTimelineSnapshot,
  getEffectiveCompositions,
  getRootTimelineSnapshot,
  type TimelineSnapshotLike,
} from './actions/shared'

const logger = createLogger('TimelineStore')

async function scaleCanvasToBlob(
  source: OffscreenCanvas | HTMLCanvasElement,
  targetW: number,
  targetH: number,
  quality: number,
): Promise<Blob> {
  let srcW = source.width
  let srcH = source.height
  let current: OffscreenCanvas | HTMLCanvasElement = source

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

function collectVideoMediaIds(project: Project): string[] {
  const mediaIds = new Set<string>()
  const timeline = project.timeline
  if (!timeline) return []

  for (const item of timeline.items ?? []) {
    if (item.type === 'video' && item.mediaId) {
      mediaIds.add(item.mediaId)
    }
  }

  for (const composition of timeline.compositions ?? []) {
    for (const item of composition.items ?? []) {
      if (item.type === 'video' && item.mediaId) {
        mediaIds.add(item.mediaId)
      }
    }
  }

  return [...mediaIds]
}

function cloneTransitionForProject(transition: Transition): Transition {
  return {
    ...transition,
    ...(transition.bezierPoints && { bezierPoints: { ...transition.bezierPoints } }),
    ...(transition.properties && { properties: { ...transition.properties } }),
  }
}

function stripTimelineItemEphemeralFields<
  T extends { thumbnailUrl?: string; mediaId?: string; src?: string; audioSrc?: string },
>(item: T): T {
  let next = item

  if (next.thumbnailUrl !== undefined) {
    const rest = { ...next }
    delete rest.thumbnailUrl
    next = rest as T
  }

  if (next.mediaId && typeof next.src === 'string' && next.src.startsWith('blob:')) {
    next = { ...next, src: '' }
  }

  if (next.mediaId && typeof next.audioSrc === 'string' && next.audioSrc.startsWith('blob:')) {
    next = { ...next, audioSrc: '' }
  }

  return next
}

function sanitizeTimelineEphemeralFields(timeline: ProjectTimeline): {
  timeline: ProjectTimeline
  cleaned: boolean
} {
  let cleaned = false

  const items = (timeline.items ?? []).map((item) => {
    const stripped = stripTimelineItemEphemeralFields(item)
    if (stripped !== item) {
      cleaned = true
    }
    return stripped
  }) as ProjectTimeline['items']

  const compositions = timeline.compositions?.map((composition) => {
    let compositionCleaned = false

    const nextItems = (composition.items ?? []).map((item) => {
      const stripped = stripTimelineItemEphemeralFields(item)
      if (stripped !== item) {
        cleaned = true
        compositionCleaned = true
      }
      return stripped
    }) as ProjectTimeline['items']

    if (!compositionCleaned) {
      return composition
    }

    return {
      ...composition,
      items: nextItems,
    }
  }) as ProjectTimeline['compositions']

  if (!cleaned) {
    return { timeline, cleaned: false }
  }

  return {
    timeline: {
      ...timeline,
      items,
      ...(compositions && { compositions }),
    },
    cleaned: true,
  }
}

async function buildVideoHasAudioMap(
  mediaIds: string[],
): Promise<Record<string, boolean | undefined>> {
  const mediaById = useMediaLibraryStore.getState().mediaById
  const missingMediaIds = mediaIds.filter((mediaId) => !mediaById[mediaId])
  const mediaLibraryModule = missingMediaIds.length > 0 ? await importMediaLibraryService() : null
  const entries = await Promise.all(
    mediaIds.map(async (mediaId) => {
      const cachedMedia = mediaById[mediaId]
      if (cachedMedia) {
        return [mediaId, !!cachedMedia.audioCodec] as const
      }

      const media = await mediaLibraryModule?.mediaLibraryService.getMedia(mediaId)
      return [mediaId, !!media?.audioCodec] as const
    }),
  )

  return Object.fromEntries(entries)
}

function normalizeCompoundWrapperSourceFields(params: {
  item: CompositionItem | (AudioItem & { compositionId: string })
  compositionFps: number
  timelineFps: number
  fallbackDurationInFrames: number
}) {
  const { item, compositionFps, timelineFps, fallbackDurationInFrames } = params
  const sourceFps = item.sourceFps ?? compositionFps
  const speed = item.speed ?? 1
  const sourceStart = item.sourceStart ?? 0
  const inferredSourceDuration = timelineToSourceFrames(
    item.durationInFrames || fallbackDurationInFrames,
    speed,
    timelineFps,
    sourceFps,
  )

  return {
    sourceStart,
    sourceEnd: item.sourceEnd ?? sourceStart + inferredSourceDuration,
    sourceDuration: item.sourceDuration ?? inferredSourceDuration,
    sourceFps,
    speed,
  }
}

function hasCompositionVisualItems(items: TimelineItem[]): boolean {
  return items.some((item) => item.type !== 'audio')
}

function cleanupRedundantEmptyClassicAudioTracks(project: Project): {
  project: Project
  cleaned: boolean
} {
  if (!project.timeline?.tracks?.length) {
    return { project, cleaned: false }
  }

  const itemsByTrackId = new Map<string, number>()
  for (const item of project.timeline.items ?? []) {
    itemsByTrackId.set(item.trackId, (itemsByTrackId.get(item.trackId) ?? 0) + 1)
  }

  const classicAudioTracks = (project.timeline.tracks as TimelineTrack[])
    .map((track) => {
      const match = (track.name ?? '').match(/^A(\d+)$/i)
      return match ? { track, number: Number.parseInt(match[1]!, 10) } : null
    })
    .filter((entry): entry is { track: TimelineTrack; number: number } => !!entry)
    .filter(({ track, number }) => getTrackKind(track) === 'audio' && Number.isFinite(number))

  const highestOccupiedClassicAudioNumber = classicAudioTracks.reduce(
    (highest, { track, number }) => {
      return (itemsByTrackId.get(track.id) ?? 0) > 0 ? Math.max(highest, number) : highest
    },
    0,
  )

  if (highestOccupiedClassicAudioNumber <= 0) {
    return { project, cleaned: false }
  }

  const removableTrackIds = new Set(
    classicAudioTracks
      .filter(
        ({ track, number }) =>
          number > highestOccupiedClassicAudioNumber && (itemsByTrackId.get(track.id) ?? 0) === 0,
      )
      .map(({ track }) => track.id),
  )

  if (removableTrackIds.size === 0) {
    return { project, cleaned: false }
  }

  return {
    cleaned: true,
    project: {
      ...project,
      timeline: {
        ...project.timeline,
        tracks: project.timeline.tracks.filter((track) => !removableTrackIds.has(track.id)),
      },
    },
  }
}

function repairCompoundClipWrappers(project: Project): { project: Project; repaired: boolean } {
  if (
    !project.timeline?.tracks ||
    !project.timeline.items ||
    !project.timeline.compositions?.length
  ) {
    return { project, repaired: false }
  }

  let tracks = project.timeline.tracks.map((track) => ({ ...track })) as TimelineTrack[]
  const items = project.timeline.items.map((item) => ({ ...item })) as TimelineItem[]
  const compositionsById = new Map(
    (project.timeline.compositions ?? []).map((composition) => [composition.id, composition]),
  )
  const timelineFps = project.metadata?.fps ?? 30
  let changed = false

  const ensureTrackOfKindNear = (
    baseTrackId: string,
    kind: 'video' | 'audio',
    direction: 'above' | 'below',
  ): string => {
    const baseTrack = tracks.find((track) => track.id === baseTrackId) ?? null
    if (!baseTrack) return baseTrackId

    const nearestTrack = findNearestTrackByKind({
      tracks,
      targetTrack: baseTrack,
      kind,
      direction,
    })
    if (nearestTrack) return nearestTrack.id

    const createdTrack = createClassicTrack({
      tracks,
      kind,
      order: getAdjacentTrackOrder(tracks, baseTrack, direction),
      height: baseTrack.height ?? DEFAULT_TRACK_HEIGHT,
    })
    tracks = [...tracks, createdTrack]
    changed = true
    return createdTrack.id
  }

  const compositionWrappers = items.filter(
    (item): item is CompositionItem => item.type === 'composition',
  )
  for (const wrapper of compositionWrappers) {
    const composition = compositionsById.get(wrapper.compositionId)
    if (!composition) continue

    const wrapperIndex = items.findIndex((item) => item.id === wrapper.id)
    if (wrapperIndex === -1) continue

    const hasVisualWrapper = hasCompositionVisualItems(composition.items as TimelineItem[])
    const hasOwnedAudio =
      getCompositionOwnedAudioSources({
        items: composition.items as TimelineItem[],
        tracks: composition.tracks as TimelineTrack[],
        fps: composition.fps,
      }).length > 0
    const wrapperTrack = tracks.find((track) => track.id === wrapper.trackId) ?? null
    const wrapperTrackKind = wrapperTrack ? getTrackKind(wrapperTrack) : null
    const existingAudioCompanion =
      getLinkedCompositionAudioCompanion(items, wrapper) ??
      items.find(
        (item): item is AudioItem & { compositionId: string } =>
          item.id !== wrapper.id &&
          isCompositionAudioItem(item) &&
          item.compositionId === wrapper.compositionId,
      ) ??
      null
    const sourceFields = normalizeCompoundWrapperSourceFields({
      item: wrapper,
      compositionFps: composition.fps,
      timelineFps,
      fallbackDurationInFrames: composition.durationInFrames,
    })

    if (!hasVisualWrapper && hasOwnedAudio) {
      const audioTrackId =
        wrapperTrackKind === 'audio'
          ? wrapper.trackId
          : existingAudioCompanion?.trackId
            ? existingAudioCompanion.trackId
            : ensureTrackOfKindNear(wrapper.trackId, 'audio', 'below')
      items[wrapperIndex] = {
        ...wrapper,
        type: 'audio',
        trackId: audioTrackId,
        src: '',
        ...sourceFields,
      } as AudioItem
      if (existingAudioCompanion) {
        const companionIndex = items.findIndex((i) => i.id === existingAudioCompanion.id)
        if (companionIndex !== -1) {
          items.splice(companionIndex, 1)
        }
      }
      changed = true
      continue
    }

    const visualTrackId =
      hasVisualWrapper && wrapperTrackKind === 'audio'
        ? ensureTrackOfKindNear(wrapper.trackId, 'video', 'above')
        : wrapper.trackId
    const audioTrackId = hasOwnedAudio
      ? (existingAudioCompanion?.trackId ??
        (wrapperTrackKind === 'audio'
          ? wrapper.trackId
          : ensureTrackOfKindNear(visualTrackId, 'audio', 'below')))
      : null
    const linkedGroupId = hasOwnedAudio
      ? (existingAudioCompanion?.linkedGroupId ?? wrapper.linkedGroupId ?? crypto.randomUUID())
      : wrapper.linkedGroupId

    const nextWrapper: CompositionItem = {
      ...wrapper,
      trackId: visualTrackId,
      linkedGroupId,
      ...sourceFields,
    }
    items[wrapperIndex] = nextWrapper
    if (
      nextWrapper.trackId !== wrapper.trackId ||
      nextWrapper.linkedGroupId !== wrapper.linkedGroupId ||
      nextWrapper.sourceStart !== wrapper.sourceStart ||
      nextWrapper.sourceEnd !== wrapper.sourceEnd ||
      nextWrapper.sourceDuration !== wrapper.sourceDuration ||
      nextWrapper.sourceFps !== wrapper.sourceFps ||
      nextWrapper.speed !== wrapper.speed
    ) {
      changed = true
    }

    const companionIndex = items.findIndex(
      (item) =>
        item.id !== nextWrapper.id &&
        isCompositionAudioItem(item) &&
        item.compositionId === nextWrapper.compositionId &&
        (!linkedGroupId ||
          item.linkedGroupId === linkedGroupId ||
          item.linkedGroupId === existingAudioCompanion?.linkedGroupId),
    )

    if (!hasOwnedAudio) {
      if (companionIndex !== -1) {
        items.splice(companionIndex, 1)
        changed = true
      }
      continue
    }

    if (!audioTrackId) continue

    if (companionIndex === -1) {
      items.push({
        id: crypto.randomUUID(),
        type: 'audio',
        trackId: audioTrackId,
        from: nextWrapper.from,
        durationInFrames: nextWrapper.durationInFrames,
        label: nextWrapper.label,
        linkedGroupId,
        compositionId: nextWrapper.compositionId,
        src: '',
        ...sourceFields,
      } satisfies AudioItem)
      changed = true
      continue
    }

    const existingCompanion = items[companionIndex] as AudioItem & { compositionId: string }
    const companionSourceFields = normalizeCompoundWrapperSourceFields({
      item: existingCompanion,
      compositionFps: composition.fps,
      timelineFps,
      fallbackDurationInFrames: composition.durationInFrames,
    })
    const normalizedCompanion: AudioItem & { compositionId: string } = {
      ...existingCompanion,
      trackId: audioTrackId,
      from: nextWrapper.from,
      durationInFrames: nextWrapper.durationInFrames,
      label: nextWrapper.label,
      linkedGroupId,
      compositionId: nextWrapper.compositionId,
      src: existingCompanion.src || '',
      ...companionSourceFields,
    }
    items[companionIndex] = normalizedCompanion
    if (
      normalizedCompanion.trackId !== existingCompanion.trackId ||
      normalizedCompanion.from !== existingCompanion.from ||
      normalizedCompanion.durationInFrames !== existingCompanion.durationInFrames ||
      normalizedCompanion.label !== existingCompanion.label ||
      normalizedCompanion.linkedGroupId !== existingCompanion.linkedGroupId ||
      normalizedCompanion.sourceStart !== existingCompanion.sourceStart ||
      normalizedCompanion.sourceEnd !== existingCompanion.sourceEnd ||
      normalizedCompanion.sourceDuration !== existingCompanion.sourceDuration ||
      normalizedCompanion.sourceFps !== existingCompanion.sourceFps ||
      normalizedCompanion.speed !== existingCompanion.speed ||
      normalizedCompanion.src !== existingCompanion.src
    ) {
      changed = true
    }
  }

  if (!changed) {
    return { project, repaired: false }
  }

  return {
    repaired: true,
    project: {
      ...project,
      timeline: {
        ...project.timeline,
        tracks: tracks as typeof project.timeline.tracks,
        items: items as typeof project.timeline.items,
      },
    },
  }
}

function backfillUnpairedVideoAudio(
  project: Project,
  videoHasAudioByMediaId: Record<string, boolean | undefined>,
): { project: Project; changed: boolean } {
  if (!project.timeline) {
    return { project, changed: false }
  }

  const rootResult = splitUnpairedVideoAudio({
    tracks: (project.timeline.tracks ?? []) as TimelineTrack[],
    items: (project.timeline.items ?? []) as TimelineItem[],
    keyframes: (project.timeline.keyframes ?? []) as ItemKeyframes[],
    videoHasAudioByMediaId,
  })

  let changed = rootResult.changed
  const repairedCompositions = (project.timeline.compositions ?? []).map((composition) => {
    const result = splitUnpairedVideoAudio({
      tracks: composition.tracks as TimelineTrack[],
      items: composition.items as TimelineItem[],
      keyframes: (composition.keyframes ?? []) as ItemKeyframes[],
      videoHasAudioByMediaId,
    })
    if (!result.changed) {
      return composition
    }
    changed = true
    return {
      ...composition,
      tracks: result.tracks as typeof composition.tracks,
      items: result.items as typeof composition.items,
      keyframes: result.keyframes as typeof composition.keyframes,
    }
  })

  if (!changed) {
    return { project, changed: false }
  }

  return {
    changed: true,
    project: {
      ...project,
      timeline: {
        ...project.timeline,
        tracks: rootResult.tracks as typeof project.timeline.tracks,
        items: rootResult.items as typeof project.timeline.items,
        keyframes: rootResult.keyframes as typeof project.timeline.keyframes,
        compositions: repairedCompositions,
      },
    },
  }
}

async function repairLegacyProjectAvLayouts(
  project: Project,
): Promise<{ project: Project; repaired: boolean }> {
  if (!project.timeline) {
    return { project, repaired: false }
  }

  const videoMediaIds = collectVideoMediaIds(project)
  const videoHasAudioByMediaId =
    videoMediaIds.length > 0 ? await buildVideoHasAudioMap(videoMediaIds) : {}
  const rootItems = (project.timeline.items ?? []) as TimelineItem[]
  const rootRepair = needsLegacyAvTrackLayoutRepair({
    tracks: (project.timeline.tracks ?? []) as TimelineTrack[],
    items: rootItems,
  })
    ? repairLegacyAvTrackLayout({
        tracks: (project.timeline.tracks ?? []) as TimelineTrack[],
        items: rootItems,
        keyframes: (project.timeline.keyframes ?? []) as ItemKeyframes[],
        fps: project.metadata.fps,
        videoHasAudioByMediaId,
      })
    : {
        tracks: (project.timeline.tracks ?? []) as TimelineTrack[],
        items: rootItems,
        keyframes: (project.timeline.keyframes ?? []) as ItemKeyframes[],
        changed: false,
      }
  const repairedCompositions = (project.timeline.compositions ?? []).map((composition) => {
    const compositionTracks = composition.tracks as TimelineTrack[]
    const compositionItems = composition.items as TimelineItem[]
    const repair = needsLegacyAvTrackLayoutRepair({
      tracks: compositionTracks,
      items: compositionItems,
    })
      ? repairLegacyAvTrackLayout({
          tracks: compositionTracks,
          items: compositionItems,
          keyframes: (composition.keyframes ?? []) as ItemKeyframes[],
          fps: composition.fps,
          videoHasAudioByMediaId,
        })
      : {
          tracks: compositionTracks,
          items: compositionItems,
          keyframes: (composition.keyframes ?? []) as ItemKeyframes[],
          changed: false,
        }

    return {
      repair,
      composition: repair.changed
        ? {
            ...composition,
            tracks: repair.tracks as typeof composition.tracks,
            items: repair.items as typeof composition.items,
            keyframes: repair.keyframes as typeof composition.keyframes,
          }
        : composition,
    }
  })

  const repairedLayoutProject: Project = {
    ...project,
    timeline: {
      ...project.timeline,
      tracks: rootRepair.tracks as typeof project.timeline.tracks,
      items: rootRepair.items as typeof project.timeline.items,
      keyframes: rootRepair.keyframes as typeof project.timeline.keyframes,
      compositions: repairedCompositions.map((entry) => entry.composition),
    },
  }
  const backfilledAudio = backfillUnpairedVideoAudio(repairedLayoutProject, videoHasAudioByMediaId)
  const repairedCompoundWrappers = repairCompoundClipWrappers(backfilledAudio.project)
  const cleanedEmptyAudioTracks = cleanupRedundantEmptyClassicAudioTracks(
    repairedCompoundWrappers.project,
  )

  const repaired =
    rootRepair.changed ||
    repairedCompositions.some((entry) => entry.repair.changed) ||
    backfilledAudio.changed ||
    repairedCompoundWrappers.repaired ||
    cleanedEmptyAudioTracks.cleaned
  if (!repaired) {
    return { project, repaired: false }
  }

  return {
    repaired: true,
    project: cleanedEmptyAudioTracks.project,
  }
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
  rootCameras: unknown[]
  rootLights: unknown[]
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
    rootCameras: settings.rootCameras,
    rootLights: settings.rootLights,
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
    tracks: rootTimeline.tracks as ProjectTimeline['tracks'],
    items: rootTimeline.items as ProjectTimeline['items'],
    ...(snapshot.busAudioEq && { busAudioEq: snapshot.busAudioEq }),
    masterBusDb: snapshot.masterBusDb,
    ...(snapshot.audioBuses.length > 0 && { audioBuses: snapshot.audioBuses }),
    ...(snapshot.rootCameras.length > 0 && { cameras: snapshot.rootCameras }),
    ...(snapshot.rootLights.length > 0 && { lights: snapshot.rootLights }),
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
          tracks: c.tracks as ProjectTimeline['tracks'],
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
          ...(c.cameras?.length && { cameras: c.cameras }),
          ...(c.lights?.length && { lights: c.lights }),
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

const lastPersistedRevisionByProject = new Map<string, number>()
const inFlightSavesByProject = new Map<string, number>()
const localSaveSettledListeners = new Set<(projectId: string) => void>()

export function getLastPersistedProjectRevision(projectId: string): number | null {
  return lastPersistedRevisionByProject.get(projectId) ?? null
}

export function setLastPersistedProjectRevision(projectId: string, revision: number): void {
  if (Number.isFinite(revision) && revision >= 0) {
    lastPersistedRevisionByProject.set(projectId, Math.floor(revision))
  }
}

export function clearPersistedProjectRevision(projectId: string): void {
  lastPersistedRevisionByProject.delete(projectId)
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

export async function saveTimeline(
  projectId: string,
  options?: SaveTimelineOptions,
): Promise<void> {
  const opId = createOperationId()
  const event = logger.startEvent('saveTimeline', opId)
  event.set('projectId', projectId)
  beginLocalProjectSave(projectId)

  try {
    // Drain any queued/in-flight session commands (dispatchCommand, undo, redo) before snapshotting
    // so saved UI metadata reflects the settled post-command store state.
    await settleTimelineSnapshot()

    const capturedDirtyVersion = useTimelineSettingsStore.getState().dirtyVersion
    const persistenceSnapshot = captureTimelinePersistenceSnapshot()
    const rootTimeline = persistenceSnapshot.rootTimeline

    const itemsState = {
      items: rootTimeline.items,
      tracks: rootTimeline.tracks,
    }
    const transitionsState = { transitions: rootTimeline.transitions }
    const keyframesState = { keyframes: rootTimeline.keyframes }
    const currentFrame = persistenceSnapshot.currentFrame

    const sanitizedTimeline = buildTimelineFromPersistenceSnapshot(persistenceSnapshot)

    event.merge({
      itemCount: itemsState.items.length,
      trackCount: itemsState.tracks.length,
      transitionCount: transitionsState.transitions.length,
      keyframeCount: keyframesState.keyframes.length,
      currentFrame,
    })

    const project = await getProject(projectId)
    if (!project) {
      throw new Error(`Project not found: ${projectId}`)
    }

    const canonicalDoc = buildCanonicalProjectSnapshot()
    const liveProject = useProjectStore.getState().currentProject
    const effectiveMetadata =
      (canonicalDoc?.id === projectId ? canonicalDoc.metadata : undefined) ??
      (liveProject?.id === projectId ? liveProject.metadata : undefined) ??
      project.metadata

    event.merge({
      fps: effectiveMetadata?.fps,
      width: effectiveMetadata?.width,
      height: effectiveMetadata?.height,
    })

    let thumbnailId: string | undefined
    if (itemsState.items.length > 0) {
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

        let thumbnailBlob: Blob | null = null

        const captureCanvasSource = usePreviewBridgeStore.getState().captureCanvasSource
        if (captureCanvasSource && persistenceSnapshot.isRootTimelineLive) {
          try {
            const sourceCanvas = await captureCanvasSource()
            if (sourceCanvas) {
              thumbnailBlob = await scaleCanvasToBlob(sourceCanvas, thumbWidth, thumbHeight, 0.85)
            }
          } catch {
            // Fall through to slow path
          }
        }

        if (!thumbnailBlob) {
          const fps = effectiveMetadata?.fps || 30
          const backgroundColor = effectiveMetadata?.backgroundColor
          const composition = convertTimelineToComposition(
            itemsState.tracks,
            itemsState.items,
            transitionsState.transitions,
            fps,
            width,
            height,
            null,
            null,
            keyframesState.keyframes,
            backgroundColor,
          )
          const resolvedTracks = await resolveMediaUrls(composition.tracks)
          const resolvedComposition = { ...composition, tracks: resolvedTracks }
          const { renderSingleFrame } = await importCanvasRenderOrchestrator()
          thumbnailBlob = await renderSingleFrame({
            composition: resolvedComposition,
            frame: currentFrame,
            width: thumbWidth,
            height: thumbHeight,
            quality: 0.85,
            format: 'image/jpeg',
          })
        }

        thumbnailId = `project:${projectId}:cover`
        await saveProjectThumbnail(projectId, thumbnailBlob)
      } catch (thumbError) {
        event.set(
          'thumbnailError',
          thumbError instanceof Error ? thumbError.message : String(thumbError),
        )
      }
    }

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
      const uiMetadataPayload = {
        id: project.id,
        name: project.name,
        ...(project.description !== undefined ? { description: project.description } : {}),
        createdAt: project.createdAt,
        updatedAt,
        duration: project.duration,
        ...(thumbnailId ? { thumbnailId, thumbnail: null } : {}),
        timeline: {
          ...canonicalTimeline,
          markers: canonicalTimeline.markers ?? [],
          inPoint: canonicalTimeline.inPoint ?? null,
          outPoint: canonicalTimeline.outPoint ?? null,
        },
      }
      const expectedBase =
        options?.expectedBaseRevision ?? getLastPersistedProjectRevision(projectId) ?? undefined
      const nextRev =
        (await sessionStore.saveSession(
          projectDest,
          JSON.stringify(uiMetadataPayload),
          expectedBase,
        )) ?? savedRevision
      setLastPersistedProjectRevision(projectId, nextRev)
      await updateProjectIndexOnly(projectId, project.name, updatedAt)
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
      const expectedBase =
        options?.expectedBaseRevision ?? lastPersistedRevisionByProject.get(projectId)
      const diskRevision = project.revision ?? 1
      if (expectedBase !== undefined && diskRevision > expectedBase) {
        throw new RevisionConflictError(
          `revision conflict: expected ${expectedBase}, found ${diskRevision}`,
          { expected: expectedBase, actual: diskRevision },
        )
      }
      const nextRevision = options?.forceRevision ?? savedRevision
      await updateProject(projectId, {
        metadata: effectiveMetadata,
        schemaVersion: CANONICAL_SCHEMA_VERSION,
        revision: nextRevision,
        timeline: canonicalTimeline,
        ...(Object.keys(embeddedMedia).length > 0 ? { media: embeddedMedia } : {}),
        ...(thumbnailId && { thumbnailId, thumbnail: undefined }),
        updatedAt,
      })
      setLastPersistedProjectRevision(projectId, nextRevision)
    }

    useTimelineSettingsStore.getState().markClean(capturedDirtyVersion)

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
): Promise<void> {
  await settleTimelineSnapshot()
  const sessionStore = useSessionStore.getState()
  if (window.editorHost?.session && window.editorHost.workspace && sessionStore.sessionOpen) {
    if (sessionStore.revision > diskRevision) {
      await saveTimeline(projectId, { expectedBaseRevision: diskRevision })
      return
    }
    const nextRevision = diskRevision + 1
    const canonicalDoc = buildCanonicalProjectSnapshot()
    if (!canonicalDoc) {
      throw new Error(`Project not open: ${projectId}`)
    }
    if (getLastPersistedProjectRevision(projectId) === null) {
      setLastPersistedProjectRevision(projectId, Math.min(sessionStore.revision, diskRevision))
    }
    const journalPath = await window.editorHost.workspace.resolvePath(
      `projects/${projectId}/session.journal.ndjson`,
    )
    await sessionStore.openSessionForProject(
      projectId,
      { ...canonicalDoc, revision: nextRevision },
      journalPath,
      canonicalDoc.media,
      { skipJournalRecovery: true },
    )
    useSessionStore.getState().clearHistory()
    await saveTimeline(projectId, { expectedBaseRevision: diskRevision })
    return
  }
  const nextRevision = Math.max(sessionStore.revision, diskRevision) + 1
  await saveTimeline(projectId, {
    expectedBaseRevision: diskRevision,
    forceRevision: nextRevision,
  })
}

export class ExternalReloadAbortedError extends Error {
  constructor(message = 'External project reload aborted because a local edit started') {
    super(message)
    this.name = 'ExternalReloadAbortedError'
  }
}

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
          const compWith3d = c as typeof c & { cameras?: unknown[]; lights?: unknown[] }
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
            keyframes: canonical21ToUiKeyframes(c.keyframes ?? []) as unknown as ItemKeyframes[],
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
            ...(Array.isArray(compWith3d.cameras) && compWith3d.cameras.length > 0
              ? { cameras: compWith3d.cameras }
              : {}),
            ...(Array.isArray(compWith3d.lights) && compWith3d.lights.length > 0
              ? { lights: compWith3d.lights }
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

  // Phase B: synchronous atomic store commit (zero awaits).
  useCompositionNavigationStore.getState().resetToRoot()
  loadTrackHeightOverrides(project.id)
  useMixerStore.getState().resetForProject(project.timeline?.audioBuses ?? [])

  if (hasTracks && project.timeline) {
    const t = project.timeline
    useItemsStore.getState().setTracks(sortedTracks as TimelineTrack[])
    useItemsStore.getState().setItems(hydratedItems)
    mediaLifecycle?.onTimelineHydrated?.(hydratedItems)
    useTransitionsStore.getState().setTransitions((t.transitions || []) as Transition[])
    useKeyframesStore
      .getState()
      .setKeyframes(canonical21ToUiKeyframes(t.keyframes || []) as unknown as ItemKeyframes[])
    useMarkersStore.getState().setMarkers(t.markers || [])
    useMarkersStore.getState().setInPoint(sanitizedInOutPoints.inPoint)
    useMarkersStore.getState().setOutPoint(sanitizedInOutPoints.outPoint)
    useTimelineSettingsStore.getState().setScrollPosition(t.scrollPosition || 0)
    const timelineWith3d = t as ProjectTimeline & { cameras?: unknown[]; lights?: unknown[] }
    useTimelineSettingsStore
      .getState()
      .setRootCameras(Array.isArray(timelineWith3d.cameras) ? timelineWith3d.cameras : [])
    useTimelineSettingsStore
      .getState()
      .setRootLights(Array.isArray(timelineWith3d.lights) ? timelineWith3d.lights : [])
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
      useZoomStore.getState().setZoomLevel(t.zoomLevel)
    } else {
      useZoomStore.getState().setZoomLevel(1)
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
    useZoomStore.getState().setZoomLevel(1)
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

function getTimelineLoadKey(projectId: string, options: LoadTimelineOptions): string {
  return JSON.stringify([projectId, options.allowProjectUpgrade === true])
}

export function loadTimeline(projectId: string, options: LoadTimelineOptions = {}): Promise<void> {
  const loadKey = getTimelineLoadKey(projectId, options)
  const inFlightLoad = inFlightTimelineLoads.get(loadKey)
  if (inFlightLoad) return inFlightLoad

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
        useTimelineSettingsStore.getState().setTimelineLoading(false)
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

    const loadedRevision = useSessionStore.getState().sessionOpen
      ? useSessionStore.getState().revision
      : (project.revision ?? 1)
    setLastPersistedProjectRevision(projectId, loadedRevision)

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
  options?: { abortIfLocalEdited?: boolean },
): Promise<number> {
  if (requiresLegacyUpgrade(rawProject.schemaVersion)) {
    throw new Error(
      `Project schema v${rawProject.schemaVersion ?? 1} requires upgrade before reloading`,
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

  const wasLoading = useTimelineSettingsStore.getState().isTimelineLoading
  useTimelineSettingsStore.getState().setTimelineLoading(true)
  try {
    await useSessionStore.getState().flush()
    const startMutationEpoch = getSessionMutationEpoch()
    const hasLocalEdit = () => {
      if (!options?.abortIfLocalEdited) return false
      const session = useSessionStore.getState()
      return (
        getSessionMutationEpoch() !== startMutationEpoch ||
        useTimelineSettingsStore.getState().isDirty ||
        session.hasPendingBridgeTasks ||
        session.transactionDepth > 0 ||
        Boolean(useSelectionStore.getState().dragState?.isDragging)
      )
    }

    if (hasLocalEdit()) {
      throw new ExternalReloadAbortedError()
    }

    const journalPath =
      window.editorHost?.session && window.editorHost.workspace
        ? await window.editorHost.workspace.resolvePath(
            `projects/${projectId}/session.journal.ndjson`,
          )
        : null

    if (hasLocalEdit()) {
      throw new ExternalReloadAbortedError()
    }

    const prepared = await prepareTimelineHydration(project, {
      shouldAbort: hasLocalEdit,
    })
    if (!prepared || hasLocalEdit()) {
      throw new ExternalReloadAbortedError()
    }

    // Everything from here through invoking `openSessionForProject` (which bumps `sessionGeneration`
    // before its first await) runs in a single synchronous turn with zero microtask gaps.
    const playbackBefore = usePlaybackStore.getState()
    const wasPlaying = playbackBefore.isPlaying
    const prevFrame = playbackBefore.currentFrame
    const prevZoom = useZoomStore.getState().level
    const prevScroll = useTimelineSettingsStore.getState().scrollPosition
    const prevBreadcrumbs = [...useCompositionNavigationStore.getState().breadcrumbs]
    const prevSelectedItemIds = [...useSelectionStore.getState().selectedItemIds]

    commitPreparedTimelineHydration(prepared)

    if (wasPlaying) {
      playbackBefore.pause()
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

    useZoomStore.getState().setZoomLevel(prevZoom)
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

    if (journalPath) {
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
          .openSessionForProject(projectId, canonicalDoc, journalPath, mediaMap, {
            skipJournalRecovery: true,
          })
      }
    } else {
      useSessionStore.setState({ revision: project.revision ?? 1 })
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

    return nextRevision
  } finally {
    if (!wasLoading) {
      useTimelineSettingsStore.getState().setTimelineLoading(false)
    }
  }
}
