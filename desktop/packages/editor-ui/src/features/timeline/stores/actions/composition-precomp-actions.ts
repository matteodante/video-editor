import type { EditorCommand } from '@editor/host-bridge'
import { i18n } from '@/i18n'
import type { AudioItem, CompositionItem, TimelineItem, TimelineTrack } from '@/types/timeline'
import {
  createClassicTrack,
  findNearestTrackByKind,
  getAdjacentTrackOrder,
  getTrackKind,
} from '../../utils/classic-tracks'
import { getCompositionOwnedAudioSources } from '../../utils/composition-clip-summary'
import { expandSelectionWithLinkedItems } from '../../utils/linked-items'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useCompositionsStore, type SubComposition } from '../compositions-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import { DEFAULT_TRACK_HEIGHT } from '../../constants'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import { useCompositionNavigationStore } from '../composition-navigation-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  getLinkedCompositionAudioCompanion,
  getLinkedCompositionVisualCompanion,
  isCompositionAudioItem,
} from '@/shared/utils/linked-media'
import {
  getDirectReferencedCompositionIds,
  wouldCreateCompositionCycle,
} from '../../utils/composition-graph'
import {
  serializeCompositionForSession,
  serializeItemsForSession,
  serializeTracksForSession,
  submitTyped,
  type TimelineSnapshotLike,
} from './shared'
import { getTrackKindForSelectedItems } from './composition-lifecycle-actions'
import { convertCompositionToMotion, openComposition } from './composition-navigation-actions'
import { useSequencesStore } from '../sequences-store'

function hasCompositionVisualItems(items: TimelineItem[]): boolean {
  return items.some((item) => item.type !== 'audio')
}

function buildCompoundWrapperSourceFields(composition: SubComposition) {
  return {
    sourceStart: 0,
    sourceEnd: composition.durationInFrames,
    sourceDuration: composition.durationInFrames,
    sourceFps: composition.fps,
    speed: 1,
  }
}

function expandSelectionWithCompoundClipCompanions(
  items: TimelineItem[],
  selectedIds: readonly string[],
): string[] {
  const expandedIds = new Set(selectedIds)

  for (const item of items) {
    if (!expandedIds.has(item.id)) continue

    if (item.type === 'composition') {
      const companion = getLinkedCompositionAudioCompanion(items, item)
      if (companion) {
        expandedIds.add(companion.id)
      }
      continue
    }

    if (isCompositionAudioItem(item)) {
      const companion = getLinkedCompositionVisualCompanion(items, item)
      if (companion) {
        expandedIds.add(companion.id)
      }
    }
  }

  return Array.from(expandedIds)
}

interface CreatePreCompOptions {
  editorKind?: SubComposition['editorKind']
  openAfterCreate?: boolean
}

type CompositionLookup = ReturnType<typeof useCompositionsStore.getState>['compositionById']

interface CreatePreCompContext extends TimelineSnapshotLike {
  fps: number
  selectedIds: string[]
  selectedItems: TimelineItem[]
  activeCompositionId: string | null
  compositionById: CompositionLookup
}

interface BuiltPreComp {
  composition: SubComposition
  minFrom: number
  durationInFrames: number
  selectedItemIds: Set<string>
  sourceTrackIds: string[]
}

interface PreCompWrapperPlan {
  hasVisualWrapper: boolean
  hasOwnedAudio: boolean
  visualTargetTrackId: string | null
  audioTargetTrackId: string | null
  tracks: TimelineTrack[]
}

function getPreCompSelectedIds(
  items: TimelineItem[],
  requestedIds: string[],
  linkedSelectionEnabled: boolean,
): string[] {
  const baseIds = linkedSelectionEnabled
    ? expandSelectionWithLinkedItems(items, requestedIds)
    : Array.from(new Set(requestedIds))
  return expandSelectionWithCompoundClipCompanions(items, baseIds)
}

function wouldCreateSelectedCompositionCycle(
  selectedItems: TimelineItem[],
  activeCompositionId: string | null,
  compositionById: CompositionLookup,
): boolean {
  if (activeCompositionId === null) return false
  return getDirectReferencedCompositionIds(selectedItems).some((compositionId) =>
    wouldCreateCompositionCycle({
      parentCompositionId: activeCompositionId,
      insertedCompositionId: compositionId,
      compositionById,
    }),
  )
}

function getCreatePreCompContext(itemIds?: string[]): CreatePreCompContext | null {
  const { items, tracks } = useItemsStore.getState()
  const transitions = useTransitionsStore.getState().transitions
  const keyframes = useKeyframesStore.getState().keyframes
  const fps = useTimelineSettingsStore.getState().fps
  const requestedIds = itemIds ?? useSelectionStore.getState().selectedItemIds
  const selectedIds = getPreCompSelectedIds(
    items,
    requestedIds,
    useEditorStore.getState().linkedSelectionEnabled,
  )
  if (selectedIds.length === 0) return null
  const selectedIdSet = new Set(selectedIds)
  const selectedItems = items.filter((item) => selectedIdSet.has(item.id))
  if (selectedItems.length === 0) return null
  const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
  const compositionById = useCompositionsStore.getState().compositionById
  if (wouldCreateSelectedCompositionCycle(selectedItems, activeCompositionId, compositionById)) {
    return null
  }
  return {
    items,
    tracks,
    transitions,
    keyframes,
    fps,
    selectedIds,
    selectedItems,
    activeCompositionId,
    compositionById,
  }
}

function getPreCompBounds(selectedItems: TimelineItem[]) {
  const minFrom = Math.min(...selectedItems.map((item) => item.from))
  const maxEnd = Math.max(...selectedItems.map((item) => item.from + item.durationInFrames))
  return { minFrom, durationInFrames: maxEnd - minFrom }
}

function getPreCompCanvas() {
  const metadata = useProjectStore.getState().currentProject?.metadata
  return {
    width: metadata?.width ?? DEFAULT_PROJECT_WIDTH,
    height: metadata?.height ?? DEFAULT_PROJECT_HEIGHT,
    backgroundColor: metadata?.backgroundColor,
  }
}

function createSubCompTrack(
  trackId: string,
  index: number,
  sourceTrack: TimelineTrack | undefined,
  trackItems: TimelineItem[],
): TimelineTrack {
  const baseTrack: TimelineTrack = sourceTrack ?? {
    id: trackId,
    name: `Track ${index + 1}`,
    kind: getTrackKindForSelectedItems(undefined, trackItems),
    height: DEFAULT_TRACK_HEIGHT,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    volume: 0,
    order: index,
    items: [],
  }
  return {
    id: crypto.randomUUID(),
    name: baseTrack.name,
    kind: getTrackKindForSelectedItems(sourceTrack, trackItems),
    height: baseTrack.height,
    locked: false,
    visible: baseTrack.visible,
    muted: baseTrack.muted,
    solo: baseTrack.solo,
    volume: baseTrack.volume,
    color: baseTrack.color,
    order: index,
    items: [],
  }
}

function buildSubCompTracks(selectedItems: TimelineItem[], tracks: TimelineTrack[]) {
  const sourceTrackMap = new Map(tracks.map((track) => [track.id, track]))
  const sourceTrackIds = [...new Set(selectedItems.map((item) => item.trackId))].sort(
    (leftId, rightId) =>
      (sourceTrackMap.get(leftId)?.order ?? 0) - (sourceTrackMap.get(rightId)?.order ?? 0),
  )
  const subCompTracks = sourceTrackIds.map((trackId, index) =>
    createSubCompTrack(
      trackId,
      index,
      sourceTrackMap.get(trackId),
      selectedItems.filter((item) => item.trackId === trackId),
    ),
  )
  const trackIdMapping = new Map<string, string>()
  sourceTrackIds.forEach((trackId, index) => {
    trackIdMapping.set(trackId, subCompTracks[index]!.id)
  })
  return { sourceTrackIds, subCompTracks, trackIdMapping }
}

function buildSubCompItems(
  selectedItems: TimelineItem[],
  minFrom: number,
  trackIdMapping: Map<string, string>,
  fallbackTrackId: string,
) {
  const items = selectedItems.map((item) => ({
    ...item,
    id: crypto.randomUUID(),
    from: item.from - minFrom,
    trackId: trackIdMapping.get(item.trackId) ?? fallbackTrackId,
  }))
  const itemIdMapping = new Map<string, string>()
  selectedItems.forEach((item, index) => itemIdMapping.set(item.id, items[index]!.id))
  return { items, itemIdMapping }
}

function buildSubCompTransitions(
  transitions: TimelineSnapshotLike['transitions'],
  selectedItemIds: Set<string>,
  itemIdMapping: Map<string, string>,
  trackIdMapping: Map<string, string>,
) {
  return transitions
    .filter(
      (transition) =>
        selectedItemIds.has(transition.leftClipId) && selectedItemIds.has(transition.rightClipId),
    )
    .map((transition) => ({
      ...transition,
      id: crypto.randomUUID(),
      leftClipId: itemIdMapping.get(transition.leftClipId) ?? transition.leftClipId,
      rightClipId: itemIdMapping.get(transition.rightClipId) ?? transition.rightClipId,
      trackId: trackIdMapping.get(transition.trackId) ?? transition.trackId,
    }))
}

function buildSubCompKeyframes(
  keyframes: TimelineSnapshotLike['keyframes'],
  selectedItemIds: Set<string>,
  itemIdMapping: Map<string, string>,
) {
  return keyframes
    .filter((itemKeyframes) => selectedItemIds.has(itemKeyframes.itemId))
    .map((itemKeyframes) => ({
      ...itemKeyframes,
      itemId: itemIdMapping.get(itemKeyframes.itemId) ?? itemKeyframes.itemId,
    }))
}

function getPreCompEditorKind(
  options: CreatePreCompOptions,
  activeCompositionId: string | null,
): SubComposition['editorKind'] {
  if (options.editorKind) return options.editorKind
  if (activeCompositionId === null) return 'sequence'
  const activeComposition = useCompositionsStore.getState().getComposition(activeCompositionId)
  return activeComposition?.editorKind === 'composite-2d' ? 'composite-2d' : 'sequence'
}

export function resolveDefaultPreCompName(
  selectedItems: readonly TimelineItem[],
  existingCompositionCount: number,
): string {
  if (selectedItems.length === 1) {
    const label = selectedItems[0]?.label?.trim()
    if (label) return label
  } else if (selectedItems.length === 2) {
    const [first, second] = selectedItems
    const linked =
      Boolean(first?.linkedGroupId) &&
      first?.linkedGroupId === second?.linkedGroupId &&
      (first?.type === 'audio') !== (second?.type === 'audio')
    if (linked) {
      const visual = first?.type === 'audio' ? second : first
      const audio = first?.type === 'audio' ? first : second
      const label = visual?.label?.trim() || audio?.label?.trim()
      if (label) return label
    }
  }
  return i18n.t('timeline.compoundClipDefaultName', { number: existingCompositionCount + 1 })
}

function buildPreComp(
  context: CreatePreCompContext,
  name: string | undefined,
  options: CreatePreCompOptions,
): BuiltPreComp {
  const { minFrom, durationInFrames } = getPreCompBounds(context.selectedItems)
  const canvas = getPreCompCanvas()
  const { sourceTrackIds, subCompTracks, trackIdMapping } = buildSubCompTracks(
    context.selectedItems,
    context.tracks,
  )
  const { items: subCompItems, itemIdMapping } = buildSubCompItems(
    context.selectedItems,
    minFrom,
    trackIdMapping,
    subCompTracks[0]!.id,
  )
  const selectedItemIds = new Set(context.selectedIds)
  const trimmedName = name?.trim()
  const composition: SubComposition = {
    id: crypto.randomUUID(),
    name:
      trimmedName && trimmedName.length > 0
        ? trimmedName
        : resolveDefaultPreCompName(
            context.selectedItems,
            useCompositionsStore.getState().compositions.length,
          ),
    editorKind: getPreCompEditorKind(options, context.activeCompositionId),
    items: subCompItems,
    tracks: subCompTracks,
    transitions: buildSubCompTransitions(
      context.transitions,
      selectedItemIds,
      itemIdMapping,
      trackIdMapping,
    ),
    keyframes: buildSubCompKeyframes(context.keyframes, selectedItemIds, itemIdMapping),
    fps: context.fps,
    width: canvas.width,
    height: canvas.height,
    durationInFrames,
    backgroundColor: canvas.backgroundColor,
  }
  return { composition, minFrom, durationInFrames, selectedItemIds, sourceTrackIds }
}

function getSourceTrackIdsForMediaType(
  sourceTrackIds: string[],
  selectedItems: TimelineItem[],
  type: 'visual' | 'audio',
): string[] {
  return sourceTrackIds.filter((trackId) =>
    selectedItems.some((item) =>
      type === 'audio'
        ? item.trackId === trackId && item.type === 'audio'
        : item.trackId === trackId && item.type !== 'audio',
    ),
  )
}

function findVisualTargetTrack(
  tracks: TimelineTrack[],
  visualTargetTrackId: string | null,
): TimelineTrack | null {
  if (!visualTargetTrackId) return null
  return tracks.find((track) => track.id === visualTargetTrackId) ?? null
}

function findAvailableAudioTrack(
  tracks: TimelineTrack[],
  visualTargetTrack: TimelineTrack | null,
): TimelineTrack | null {
  if (visualTargetTrack) {
    return findNearestTrackByKind({
      tracks,
      targetTrack: visualTargetTrack,
      kind: 'audio',
      direction: 'below',
    })
  }
  return (
    tracks
      .filter((track) => !track.isGroup)
      .filter((track) => getTrackKind(track) === 'audio')
      .sort((left, right) => (left.order ?? 0) - (right.order ?? 0))
      .at(-1) ?? null
  )
}

function createAudioWrapperTrack(tracks: TimelineTrack[], visualTargetTrack: TimelineTrack | null) {
  const fallbackTrack = visualTargetTrack ?? tracks.at(-1) ?? null
  const order = fallbackTrack ? getAdjacentTrackOrder(tracks, fallbackTrack, 'below') : 0
  return createClassicTrack({
    tracks,
    kind: 'audio',
    order,
    height: fallbackTrack?.height ?? DEFAULT_TRACK_HEIGHT,
  })
}

function resolveAudioWrapperTrack(params: {
  tracks: TimelineTrack[]
  hasOwnedAudio: boolean
  audioSourceTrackIds: string[]
  visualTargetTrackId: string | null
}): { tracks: TimelineTrack[]; audioTargetTrackId: string | null } {
  if (!params.hasOwnedAudio) return { tracks: params.tracks, audioTargetTrackId: null }
  const sourceTrackId = params.audioSourceTrackIds.at(-1) ?? null
  if (sourceTrackId) return { tracks: params.tracks, audioTargetTrackId: sourceTrackId }
  const visualTargetTrack = findVisualTargetTrack(params.tracks, params.visualTargetTrackId)
  const availableTrack = findAvailableAudioTrack(params.tracks, visualTargetTrack)
  if (availableTrack) return { tracks: params.tracks, audioTargetTrackId: availableTrack.id }
  const createdTrack = createAudioWrapperTrack(params.tracks, visualTargetTrack)
  return {
    tracks: [...params.tracks, createdTrack],
    audioTargetTrackId: createdTrack.id,
  }
}

function buildPreCompWrapperPlan(
  context: CreatePreCompContext,
  built: BuiltPreComp,
): PreCompWrapperPlan {
  const hasVisualWrapper = hasCompositionVisualItems(built.composition.items)
  const hasOwnedAudio =
    getCompositionOwnedAudioSources({
      items: built.composition.items,
      tracks: built.composition.tracks,
      fps: context.fps,
      compositionById: context.compositionById,
    }).length > 0
  const visualSourceTrackIds = getSourceTrackIdsForMediaType(
    built.sourceTrackIds,
    context.selectedItems,
    'visual',
  )
  const audioSourceTrackIds = getSourceTrackIdsForMediaType(
    built.sourceTrackIds,
    context.selectedItems,
    'audio',
  )
  const visualTargetTrackId = hasVisualWrapper ? (visualSourceTrackIds.at(-1) ?? null) : null
  const audio = resolveAudioWrapperTrack({
    tracks: context.tracks,
    hasOwnedAudio,
    audioSourceTrackIds,
    visualTargetTrackId,
  })
  return {
    hasVisualWrapper,
    hasOwnedAudio,
    visualTargetTrackId,
    audioTargetTrackId: audio.audioTargetTrackId,
    tracks: audio.tracks,
  }
}

function removePreCompSourceItems(context: CreatePreCompContext, built: BuiltPreComp): void {
  useItemsStore.getState()._removeItems(context.selectedIds)
  useTransitionsStore
    .getState()
    .setTransitions(
      context.transitions.filter(
        (transition) =>
          !built.selectedItemIds.has(transition.leftClipId) &&
          !built.selectedItemIds.has(transition.rightClipId),
      ),
    )
  useKeyframesStore.getState()._removeKeyframesForItems(context.selectedIds)
}

function createVisualPreCompWrapper(
  built: BuiltPreComp,
  enabled: boolean,
  trackId: string | null,
  linkedGroupId: string | undefined,
): CompositionItem | null {
  if (!enabled || !trackId) return null
  return {
    id: crypto.randomUUID(),
    type: 'composition',
    trackId,
    from: built.minFrom,
    durationInFrames: built.durationInFrames,
    label: built.composition.name,
    compositionId: built.composition.id,
    linkedGroupId,
    compositionWidth: built.composition.width,
    compositionHeight: built.composition.height,
    transform: { x: 0, y: 0, rotation: 0, opacity: 1 },
    ...buildCompoundWrapperSourceFields(built.composition),
  }
}

function createAudioPreCompWrapper(
  built: BuiltPreComp,
  enabled: boolean,
  trackId: string | null,
  linkedGroupId: string | undefined,
): AudioItem | null {
  if (!enabled || !trackId) return null
  return {
    id: crypto.randomUUID(),
    type: 'audio',
    trackId,
    from: built.minFrom,
    durationInFrames: built.durationInFrames,
    label: built.composition.name,
    compositionId: built.composition.id,
    linkedGroupId,
    src: '',
    ...buildCompoundWrapperSourceFields(built.composition),
  }
}

function getPreCompLinkedGroupId(plan: PreCompWrapperPlan): string | undefined {
  return plan.hasVisualWrapper && plan.hasOwnedAudio ? crypto.randomUUID() : undefined
}

function buildPreCompWrappers(
  built: BuiltPreComp,
  plan: PreCompWrapperPlan,
): Array<CompositionItem | AudioItem> {
  const linkedGroupId = getPreCompLinkedGroupId(plan)
  const visualWrapper = createVisualPreCompWrapper(
    built,
    plan.hasVisualWrapper,
    plan.visualTargetTrackId,
    linkedGroupId,
  )
  const audioWrapper = createAudioPreCompWrapper(
    built,
    plan.hasOwnedAudio,
    plan.audioTargetTrackId,
    linkedGroupId,
  )
  return [visualWrapper, audioWrapper].filter(
    (wrapper): wrapper is CompositionItem | AudioItem => wrapper !== null,
  )
}

export function createPreComp(
  name?: string,
  itemIds?: string[],
  options: CreatePreCompOptions = {},
): TimelineItem | null {
  const context = getCreatePreCompContext(itemIds)
  if (!context) return null

  const built = buildPreComp(context, name, options)
  const wrapperPlan = buildPreCompWrapperPlan(context, built)
  const wrappers = buildPreCompWrappers(built, wrapperPlan)
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'upsertComposition',
      composition_json: serializeCompositionForSession(built.composition),
    },
    {
      op: 'removeItems',
      composition_id: compId,
      item_ids: context.selectedIds,
      repair_transitions: false,
    },
  ]
  if (wrapperPlan.tracks !== context.tracks) {
    commands.push({
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(wrapperPlan.tracks),
    })
  }
  if (wrappers.length > 0) {
    commands.push({
      op: 'insertItems',
      composition_id: compId,
      items_json: serializeItemsForSession(wrappers),
      repair_transitions: false,
    })
  }

  const created = submitTyped<TimelineItem | null>('CREATE_PRE_COMP', commands, {
    crossScope: true,
    payload: { name, editorKind: options.editorKind },
    optimisticApply: () => {
      useCompositionsStore.getState().addComposition(built.composition)
      removePreCompSourceItems(context, built)
      if (wrapperPlan.tracks !== context.tracks) {
        useItemsStore.getState().setTracks(wrapperPlan.tracks)
      }
      for (const wrapper of wrappers) useItemsStore.getState()._addItem(wrapper)
      if (wrappers.length > 0) {
        useSelectionStore.getState().selectItems(wrappers.map((wrapper) => wrapper.id))
      }
      useTimelineSettingsStore.getState().markDirty()
      return wrappers[0] ?? null
    },
  })

  if (options.openAfterCreate && created?.compositionId) {
    openComposition(created.compositionId, created.label, created.id)
  }

  return created
}

export function createMotionClip(name?: string, itemIds?: string[]): TimelineItem | null {
  return createPreComp(name, itemIds, {
    editorKind: 'composite-2d',
    openAfterCreate: true,
  })
}

export function openItemsInMotion(itemIds?: string[]): TimelineItem | null {
  const items = useItemsStore.getState().items
  const candidateIds = itemIds && itemIds.length > 0 ? itemIds : useSelectionStore.getState().selectedItemIds
  const idSet = new Set(candidateIds)
  const resolved = items.filter((item) => idSet.has(item.id))
  if (resolved.length === 0) return null

  const firstCompId = resolved[0]?.compositionId
  if (firstCompId && resolved.every((item) => item.compositionId === firstCompId)) {
    const comp = useCompositionsStore.getState().getComposition(firstCompId)
    if (comp && !useSequencesStore.getState().isTopLevelSequence(firstCompId)) {
      convertCompositionToMotion(firstCompId)
      const visualEntry = resolved.find((item) => item.type === 'composition') ?? resolved[0]!
      openComposition(firstCompId, visualEntry.label, visualEntry.id)
      return visualEntry
    }
  }

  return createMotionClip(undefined, resolved.map((item) => item.id))
}
