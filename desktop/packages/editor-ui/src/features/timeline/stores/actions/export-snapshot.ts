import type { TimelineItem, TimelineTrack, ProjectMarker } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import type { ItemKeyframes } from '@/types/keyframe'
import type { AudioEqSettings } from '@/types/audio'
import { i18n } from '@/i18n'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import { DEFAULT_FPS } from '@/shared/timeline/defaults'
import { useMarkersStore } from '../markers-store'
import { useCompositionsStore, type SubComposition } from '../compositions-store'
import { useSequencesStore } from '../sequences-store'
import { rootScene3dFields, scene3dFields, useTimelineSettingsStore, type Scene3dFields } from '../timeline-settings-store'
import { useCompositionNavigationStore, getActiveTabId } from '../composition-navigation-store'
import { useMixerStore } from '@/features/timeline/deps/audio-mixer-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  getCurrentTimelineSnapshot,
  getEffectiveCompositions,
  getRootTimelineSnapshot,
} from './shared'

export interface ExportableSequence extends Scene3dFields {
  id: string | null
  name: string
  tracks: TimelineTrack[]
  items: TimelineItem[]
  transitions: Transition[]
  keyframes: ItemKeyframes[]
  fps: number
  width: number
  height: number
  backgroundColor?: string
  busAudioEq?: AudioEqSettings
  masterBusDb: number
  audioBuses?: unknown[]
  durationFrames: number
  inPoint: number | null
  outPoint: number | null
  markers: ProjectMarker[]
}

function getMainTimelineLabel(): string {
  return i18n.t('timeline.breadcrumbs.mainTimeline', { defaultValue: 'Main Timeline' })
}

function furthestItemEnd(items: TimelineItem[]): number {
  if (items.length === 0) return 0
  return Math.max(...items.map((item) => item.from + item.durationInFrames))
}

export function getActiveExportSequenceId(): string | null {
  return useCompositionNavigationStore.getState().activeCompositionId
}

export function listExportableSequences(): Array<{ id: string | null; name: string }> {
  const compositionsState = useCompositionsStore.getState()
  const compositionById = compositionsState.compositionById
  const topLevelSequenceIds = useSequencesStore.getState().topLevelSequenceIds
  const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
  const listedIds = new Set<string>(topLevelSequenceIds)
  const options: Array<{ id: string | null; name: string }> = [
    { id: null, name: getMainTimelineLabel() },
    ...topLevelSequenceIds.flatMap((id) => {
      const comp = compositionById[id]
      return comp ? [{ id, name: comp.name }] : []
    }),
  ]
  for (const composition of compositionsState.compositions) {
    if (composition.editorKind === 'composite-2d' && !listedIds.has(composition.id)) {
      listedIds.add(composition.id)
      options.push({ id: composition.id, name: composition.name })
    }
  }
  if (activeCompositionId && !listedIds.has(activeCompositionId)) {
    const activeComp = compositionById[activeCompositionId]
    if (activeComp) {
      options.push({ id: activeComp.id, name: activeComp.name })
    }
  }
  return options
}

export function getEffectiveCompositionsForExport(): SubComposition[] {
  const current = getCurrentTimelineSnapshot()
  const nav = useCompositionNavigationStore.getState()
  const playback = usePlaybackStore.getState()
  const markers = useMarkersStore.getState()
  const activeCompositionId = nav.activeCompositionId

  return getEffectiveCompositions(current).map((composition) => {
    if (composition.id === activeCompositionId) {
      const contentEnd = furthestItemEnd(current.items)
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
    }
    const stashed = nav.stashStack.find((entry) => entry.compositionId === composition.id)
    if (!stashed) return composition
    return {
      ...composition,
      busAudioEq: stashed.busAudioEq,
      markers: stashed.markers,
      inPoint: stashed.inPoint,
      outPoint: stashed.outPoint,
    }
  })
}

export function getExportableSequence(sequenceId: string | null): ExportableSequence {
  const current = getCurrentTimelineSnapshot()
  const nav = useCompositionNavigationStore.getState()
  const activeTabId = getActiveTabId(nav.breadcrumbs)
  const playback = usePlaybackStore.getState()
  const markersState = useMarkersStore.getState()
  const holdsLiveRange = sequenceId === nav.activeCompositionId

  const range = (
    held:
      | {
          markers?: ProjectMarker[]
          inPoint?: number | null
          outPoint?: number | null
        }
      | null
      | undefined,
  ) =>
    holdsLiveRange
      ? {
          markers: markersState.markers,
          inPoint: markersState.inPoint,
          outPoint: markersState.outPoint,
        }
      : {
          markers: held?.markers ?? [],
          inPoint: held?.inPoint ?? null,
          outPoint: held?.outPoint ?? null,
        }

  const audioBuses = useMixerStore.getState().buses

  if (sequenceId === null) {
    const root = getRootTimelineSnapshot(current)
    const metadata = useProjectStore.getState().currentProject?.metadata
    const settings = useTimelineSettingsStore.getState()
    const heldRoot =
      activeTabId !== null
        ? nav.mainHolder
        : nav.activeCompositionId !== null
          ? nav.stashStack[0]
          : null
    const busAudioEq = heldRoot ? heldRoot.busAudioEq : playback.busAudioEq
    return {
      id: null,
      name: getMainTimelineLabel(),
      tracks: root.tracks,
      items: root.items,
      transitions: root.transitions,
      keyframes: root.keyframes,
      fps: metadata?.fps ?? DEFAULT_FPS,
      width: metadata?.width ?? DEFAULT_PROJECT_WIDTH,
      height: metadata?.height ?? DEFAULT_PROJECT_HEIGHT,
      backgroundColor: metadata?.backgroundColor,
      busAudioEq,
      masterBusDb: playback.masterBusDb,
      ...(audioBuses.length > 0 ? { audioBuses } : {}),
      ...rootScene3dFields(settings),
      durationFrames: furthestItemEnd(root.items),
      ...range(heldRoot),
    }
  }

  const comp = getEffectiveCompositions(current).find((c) => c.id === sequenceId)
  if (!comp) {
    return getExportableSequence(null)
  }
  const stashed = nav.stashStack.find((entry) => entry.compositionId === sequenceId)
  return {
    id: sequenceId,
    name: comp.name,
    tracks: comp.tracks,
    items: comp.items,
    transitions: comp.transitions ?? [],
    keyframes: comp.keyframes ?? [],
    fps: comp.fps,
    width: comp.width,
    height: comp.height,
    backgroundColor: comp.backgroundColor,
    busAudioEq: holdsLiveRange ? playback.busAudioEq : (stashed?.busAudioEq ?? comp.busAudioEq),
    masterBusDb: playback.masterBusDb,
    ...(audioBuses.length > 0 ? { audioBuses } : {}),
    ...scene3dFields(comp),
    durationFrames: comp.durationInFrames || furthestItemEnd(comp.items),
    ...range(stashed ?? comp),
  }
}
