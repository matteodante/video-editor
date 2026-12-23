import { isNullLayer } from '@/shared/timeline/null-layer'
import type {
  AdjustmentItem,
  AudioItem,
  CompositionItem,
  ControllerItem,
  ImageItem,
  ShapeItem,
  TextItem,
  TimelineItem,
  TimelineTrack,
  VideoItem,
} from '@/types/timeline'
import type { AudioEqSettings } from '@/types/audio'
import type { Transition } from '@/types/transition'
import {
  resolveTransitionWindows,
  type ResolvedTransitionWindow,
} from '@/shared/timeline/transitions/transition-planner'

interface TrackRenderState<TTrack extends TimelineTrack = TimelineTrack> {
  hasSoloTracks: boolean
  maxOrder: number
  visibleTracks: TTrack[]
  visibleTrackIds: Set<string>
  visibleTracksByOrderDesc: TTrack[]
  visibleTracksByOrderAsc: TTrack[]
  allTracksByOrderDesc: TTrack[]
  trackOrderMap: Map<string, number>
}

interface ShapeMaskWithTrackOrder {
  mask: ShapeItem
  trackOrder: number
}

interface AdjustmentLayerWithTrackOrderLike {
  layer: AdjustmentItem
  trackOrder: number
}

type VisualTrackItem = (VideoItem | ImageItem) & {
  zIndex: number
  muted: boolean
  trackVolumeDb: number
  trackAudioEq?: AudioEqSettings
  trackOrder: number
  trackVisible: boolean
}

type VideoTrackItem = Extract<VisualTrackItem, { type: 'video' }>

type AudioTrackItem = AudioItem & {
  muted: boolean
  trackVolumeDb: number
  trackAudioEq?: AudioEqSettings
  trackVisible: boolean
}

type StableDomTrack = TimelineTrack & {
  trackVisible: boolean
  items: Exclude<TimelineItem, VideoItem | AudioItem | AdjustmentItem>[]
}

type TransitionClipItem = VideoItem | ImageItem | CompositionItem

export interface CompositionRenderPlan<TTrack extends TimelineTrack = TimelineTrack> {
  trackRenderState: TrackRenderState<TTrack>
  visualItems: VisualTrackItem[]
  videoItems: VideoTrackItem[]
  audioItems: AudioTrackItem[]
  stableDomTracks: StableDomTrack[]
  visibleShapeMasks: ShapeMaskWithTrackOrder[]
  visibleAdjustmentLayers: AdjustmentLayerWithTrackOrderLike[]
  visibleTextFontFamilies: string[]
  transitionClipItems: TransitionClipItem[]
  transitionClipMap: Map<string, TransitionClipItem>
  transitionWindows: ResolvedTransitionWindow<TransitionClipItem>[]
}

function resolveTrackRenderState<TTrack extends TimelineTrack>(
  tracks: TTrack[],
): TrackRenderState<TTrack> {
  const hasSoloTracks = tracks.some((track) => track.solo)
  const maxOrder = Math.max(...tracks.map((track) => track.order ?? 0), 0)
  const visibleTracks = tracks.filter((track) => {
    if (hasSoloTracks) return track.solo === true
    return track.visible !== false
  })
  const visibleTrackIds = new Set(visibleTracks.map((track) => track.id))
  const visibleTracksByOrderDesc = [...visibleTracks].sort(
    (a, b) => (b.order ?? 0) - (a.order ?? 0),
  )
  const visibleTracksByOrderAsc = [...visibleTracksByOrderDesc].reverse()
  const allTracksByOrderDesc = [...tracks].sort((a, b) => (b.order ?? 0) - (a.order ?? 0))
  const trackOrderMap = new Map<string, number>()

  for (const track of tracks) {
    trackOrderMap.set(track.id, track.order ?? 0)
  }

  return {
    hasSoloTracks,
    maxOrder,
    visibleTracks,
    visibleTrackIds,
    visibleTracksByOrderDesc,
    visibleTracksByOrderAsc,
    allTracksByOrderDesc,
    trackOrderMap,
  }
}

export function resolveCompositionRenderPlan<TTrack extends TimelineTrack>({
  tracks,
  transitions = [],
}: {
  tracks: TTrack[]
  transitions?: Transition[]
}): CompositionRenderPlan<TTrack> {
  const trackRenderState = resolveTrackRenderState(tracks)
  const { visibleTracks, visibleTrackIds, maxOrder } = trackRenderState
  const visualItems = collectVisualTrackItems({
    tracks,
    visibleTrackIds,
    maxOrder,
  })
  const transitionClipItems = collectTransitionClipItems(tracks)

  return {
    trackRenderState,
    visualItems,
    videoItems: visualItems.filter((item): item is VideoTrackItem => item.type === 'video'),
    audioItems: collectAudioTrackItems({ tracks, visibleTrackIds }),
    stableDomTracks: buildStableDomTracks({ tracks, visibleTrackIds }),
    visibleShapeMasks: collectVisibleShapeMasks(visibleTracks),
    visibleAdjustmentLayers: collectVisibleAdjustmentLayers(visibleTracks),
    visibleTextFontFamilies: collectVisibleTextFontFamilies(visibleTracks),
    transitionClipItems,
    transitionClipMap: buildItemIdMap(transitionClipItems),
    transitionWindows: resolveTransitionWindowsForItems(transitions, transitionClipItems),
  }
}

function collectVisibleShapeMasks(
  visibleTracks: TimelineTrack[],
): ShapeMaskWithTrackOrder[] {
  const masks: ShapeMaskWithTrackOrder[] = []

  for (const track of visibleTracks) {
    for (const item of track.items) {
      if (item.type === 'shape' && item.isMask) {
        masks.push({ mask: item, trackOrder: track.order ?? 0 })
      }
    }
  }

  return masks
}

function collectVisibleAdjustmentLayers(
  visibleTracks: TimelineTrack[],
): AdjustmentLayerWithTrackOrderLike[] {
  const layers: AdjustmentLayerWithTrackOrderLike[] = []

  for (const track of visibleTracks) {
    for (const item of track.items) {
      if (item.type === 'adjustment') {
        layers.push({ layer: item, trackOrder: track.order ?? 0 })
      }
    }
  }

  return layers
}

function collectVisualTrackItems({
  tracks,
  visibleTrackIds,
  maxOrder,
}: {
  tracks: TimelineTrack[]
  visibleTrackIds: Set<string>
  maxOrder: number
}): VisualTrackItem[] {
  return tracks.flatMap((track) =>
    track.items
      .filter(
        (item): item is VideoItem | ImageItem => item.type === 'video' || item.type === 'image',
      )
      .map((item) => ({
        ...item,
        zIndex: (maxOrder - (track.order ?? 0)) * 1000,
        muted: track.muted ?? false,
        trackVolumeDb: track.volume ?? 0,
        trackAudioEq: track.audioEq,
        trackOrder: track.order ?? 0,
        trackVisible: visibleTrackIds.has(track.id),
      })),
  )
}

function collectAudioTrackItems({
  tracks,
  visibleTrackIds,
}: {
  tracks: TimelineTrack[]
  visibleTrackIds: Set<string>
}): AudioTrackItem[] {
  return tracks.flatMap((track) =>
    track.items
      .filter((item): item is AudioItem => item.type === 'audio')
      .map((item) => ({
        ...item,
        muted: track.muted,
        trackVolumeDb: track.volume ?? 0,
        trackAudioEq: track.audioEq,
        trackVisible: visibleTrackIds.has(track.id),
      })),
  )
}

function buildStableDomTracks({
  tracks,
  visibleTrackIds,
}: {
  tracks: TimelineTrack[]
  visibleTrackIds: Set<string>
}): StableDomTrack[] {
  return tracks.map((track) => ({
    ...track,
    trackVisible: visibleTrackIds.has(track.id),
    items: track.items.filter(
      (
        item,
      ): item is Exclude<
        TimelineItem,
        VideoItem | AudioItem | AdjustmentItem | ControllerItem
      > => {
        if (
          item.type === 'video' ||
          item.type === 'audio' ||
          item.type === 'adjustment' ||
          isNullLayer(item)
        ) {
          return false
        }
        if (item.type === 'shape' && item.isMask) {
          return false
        }
        return true
      },
    ),
  }))
}

function collectVisibleTextFontFamilies(visibleTracks: TimelineTrack[]): string[] {
  const fontFamilies = new Set<string>()

  for (const track of visibleTracks) {
    for (const item of track.items) {
      if (item.type !== 'text' && item.type !== 'subtitle') continue
      const textItem = item as TextItem
      fontFamilies.add(textItem.fontFamily ?? 'Inter')
      for (const span of item.type === 'text' ? (textItem.textSpans ?? []) : []) {
        fontFamilies.add(span.fontFamily ?? textItem.fontFamily ?? 'Inter')
      }
    }
  }

  return [...fontFamilies]
}

function collectTransitionClipItems(tracks: TimelineTrack[]): TransitionClipItem[] {
  return tracks.flatMap((track) =>
    track.items.filter(
      (item): item is TransitionClipItem =>
        item.type === 'video' || item.type === 'image' || item.type === 'composition',
    ),
  )
}

function buildItemIdMap<TItem extends TimelineItem>(items: TItem[]): Map<string, TItem> {
  const itemsById = new Map<string, TItem>()

  for (const item of items) {
    itemsById.set(item.id, item)
  }

  return itemsById
}

export function resolveTransitionWindowsForItems<TItem extends TimelineItem>(
  transitions: Transition[],
  items: TItem[],
): ResolvedTransitionWindow<TItem>[] {
  return resolveTransitionWindows(
    transitions,
    buildItemIdMap(items),
  ) as ResolvedTransitionWindow<TItem>[]
}

