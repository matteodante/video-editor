import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { createClassicTrack, getTrackKind, type TrackKind } from '../../utils/classic-tracks'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useCompositionsStore, type SubComposition } from '../compositions-store'
import { useSequencesStore } from '../sequences-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import {
  buildDroppedCompositionTimelineItems,
  compositionHasOwnedAudio,
} from '../../utils/dropped-composition'
import { DEFAULT_TRACK_HEIGHT } from '../../constants'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import { useCompositionNavigationStore, getActiveTabId } from '../composition-navigation-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import {
  serializeCompositionForSession,
  serializeItemsForSession,
  serializeTracksForSession,
  submitTyped,
} from './shared'

function nextSequenceName(): string {
  const existing = new Set(useCompositionsStore.getState().compositions.map((c) => c.name))
  let n = useSequencesStore.getState().topLevelSequenceIds.length + 1
  let candidate = `Sequence ${n}`
  while (existing.has(candidate)) {
    n += 1
    candidate = `Sequence ${n}`
  }
  return candidate
}

export function createSequence(name?: string): string {
  const id = crypto.randomUUID()
  const projectMetadata = useProjectStore.getState().currentProject?.metadata
  const width = projectMetadata?.width ?? DEFAULT_PROJECT_WIDTH
  const height = projectMetadata?.height ?? DEFAULT_PROJECT_HEIGHT
  const backgroundColor = projectMetadata?.backgroundColor
  const fps = useTimelineSettingsStore.getState().fps
  const sequenceName = name?.trim() || nextSequenceName()

  const makeTrack = (label: string, kind: TrackKind, order: number): TimelineTrack => ({
    id: crypto.randomUUID(),
    name: label,
    kind,
    height: DEFAULT_TRACK_HEIGHT,
    locked: false,
    syncLock: true,
    visible: true,
    muted: false,
    solo: false,
    volume: 0,
    order,
    items: [],
  })

  const sequence: SubComposition = {
    id,
    name: sequenceName,
    editorKind: 'sequence',
    items: [],
    tracks: [makeTrack('V1', 'video', 0), makeTrack('A1', 'audio', 1)],
    transitions: [],
    keyframes: [],
    fps,
    width,
    height,
    durationInFrames: 0,
    ...(backgroundColor && { backgroundColor }),
  }

  submitTyped(
    'CREATE_SEQUENCE',
    {
      op: 'upsertComposition',
      composition_id: getActiveSessionCompositionId(),
      composition_json: serializeCompositionForSession(sequence),
    },
    {
      payload: { sequenceId: id },
      optimisticApply: () => {
        useCompositionsStore.getState().addComposition(sequence)
        useSequencesStore.getState().addTopLevelSequence(id)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
  useCompositionNavigationStore.getState().switchToSequence(id)
  return id
}

export interface CreateCompositeCompositionOptions {
  name?: string
  width?: number
  height?: number
  fps?: number
  durationInFrames?: number
  backgroundColor?: string
}

function finiteClampedInteger(
  value: number | undefined,
  fallback: number,
  min: number,
  max: number,
): number {
  const candidate = typeof value === 'number' && Number.isFinite(value) ? value : fallback
  return Math.max(min, Math.min(max, Math.round(candidate)))
}

function nextCompositeCompositionName(): string {
  const existing = new Set(useCompositionsStore.getState().compositions.map((c) => c.name))
  let n =
    useCompositionsStore
      .getState()
      .compositions.filter((composition) => composition.editorKind === 'composite-2d').length + 1
  let candidate = `Composition ${n}`
  while (existing.has(candidate)) {
    n += 1
    candidate = `Composition ${n}`
  }
  return candidate
}

function resolveVisualEntryItemId(
  items: readonly TimelineItem[],
  compositionId: string,
  entryItemId?: string,
): string | undefined {
  const trimmed = entryItemId?.trim()
  if (!trimmed) return undefined
  const item = items.find(
    (candidate) => candidate.id === trimmed && candidate.compositionId === compositionId,
  )
  if (!item) return undefined
  if (item.type === 'composition') return item.id
  if (item.type === 'audio') {
    if (item.linkedGroupId) {
      const linked = items.find(
        (candidate) =>
          candidate.type === 'composition' &&
          candidate.compositionId === compositionId &&
          candidate.linkedGroupId === item.linkedGroupId,
      )
      if (linked) return linked.id
    }
    const aligned = items.find(
      (candidate) =>
        candidate.type === 'composition' &&
        candidate.compositionId === compositionId &&
        candidate.from === item.from &&
        candidate.durationInFrames === item.durationInFrames,
    )
    if (aligned) return aligned.id
  }
  return item.id
}

function openCompositeCompositionInMotionWorkspace(
  compositionId: string,
  entryItemId?: string,
): void {
  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (composition?.editorKind !== 'composite-2d') return

  const nav = useCompositionNavigationStore.getState()
  const outgoingItems = useItemsStore.getState().items
  const resolvedEntryItemId =
    resolveVisualEntryItemId(outgoingItems, compositionId, entryItemId) ??
    (nav.mainHolder
      ? resolveVisualEntryItemId(nav.mainHolder.items, compositionId, entryItemId)
      : undefined) ??
    (entryItemId?.trim() || undefined)
  const currentComp = nav.activeCompositionId
    ? useCompositionsStore.getState().getComposition(nav.activeCompositionId)
    : undefined
  if (currentComp?.editorKind !== 'composite-2d') {
    nav.setPendingMotionReturnTab(getActiveTabId(nav.breadcrumbs))
  }

  const editor = useEditorStore.getState()
  if (editor.workspace !== 'motion') {
    editor.setWorkspace('motion')
  }
  useCompositionNavigationStore.getState().switchToSequence(compositionId)

  const afterNav = useCompositionNavigationStore.getState()
  const lastIdx = afterNav.breadcrumbs.length - 1
  const lastCrumb = lastIdx >= 0 ? afterNav.breadcrumbs[lastIdx] : undefined
  if (
    afterNav.activeCompositionId === compositionId &&
    lastCrumb?.compositionId === compositionId &&
    lastCrumb.entryItemId !== resolvedEntryItemId
  ) {
    const nextCrumb = resolvedEntryItemId
      ? { compositionId: lastCrumb.compositionId, label: lastCrumb.label, entryItemId: resolvedEntryItemId }
      : { compositionId: lastCrumb.compositionId, label: lastCrumb.label }
    useCompositionNavigationStore.setState({
      breadcrumbs: [...afterNav.breadcrumbs.slice(0, lastIdx), nextCrumb],
    })
  }
}

export function createCompositeComposition(
  options: CreateCompositeCompositionOptions = {},
): string {
  const id = crypto.randomUUID()
  const projectMetadata = useProjectStore.getState().currentProject?.metadata
  const projectFps = useTimelineSettingsStore.getState().fps
  const fps = finiteClampedInteger(options.fps, projectFps, 1, 120)
  const width = finiteClampedInteger(
    options.width,
    projectMetadata?.width ?? DEFAULT_PROJECT_WIDTH,
    1,
    7680,
  )
  const height = finiteClampedInteger(
    options.height,
    projectMetadata?.height ?? DEFAULT_PROJECT_HEIGHT,
    1,
    4320,
  )
  const durationInFrames = finiteClampedInteger(
    options.durationInFrames,
    fps * 10,
    1,
    fps * 60 * 60,
  )
  const name = options.name?.trim() || nextCompositeCompositionName()
  const backgroundColor = options.backgroundColor ?? projectMetadata?.backgroundColor

  const composition: SubComposition = {
    id,
    name,
    editorKind: 'composite-2d',
    items: [],
    tracks: [],
    transitions: [],
    keyframes: [],
    fps,
    width,
    height,
    durationInFrames,
    ...(backgroundColor && { backgroundColor }),
  }

  submitTyped(
    'CREATE_COMPOSITE_COMPOSITION',
    {
      op: 'upsertComposition',
      composition_id: getActiveSessionCompositionId(),
      composition_json: serializeCompositionForSession(composition),
    },
    {
      payload: { compositionId: id, editorKind: composition.editorKind },
      optimisticApply: () => {
        useCompositionsStore.getState().addComposition(composition)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
  openCompositeCompositionInMotionWorkspace(id)
  return id
}

/** Makes a compound clip a Motion composition, in one undo step, so its layers can be edited there. */
export function convertCompositionToMotion(compositionId: string): void {
  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (!composition || composition.editorKind === 'composite-2d') return
  submitTyped(
    'CONVERT_COMPOSITION_TO_MOTION',
    {
      op: 'setUiMeta',
      composition_id: compositionId,
      composition_json: JSON.stringify({ editorKind: 'composite-2d' }),
    },
    {
      crossScope: true,
      payload: { compositionId },
      optimisticApply: () => {
        useCompositionsStore.getState().updateComposition(compositionId, { editorKind: 'composite-2d' })
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function openComposition(compositionId: string, label?: string, entryItemId?: string): void {
  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (composition?.editorKind === 'composite-2d') {
    openCompositeCompositionInMotionWorkspace(compositionId, entryItemId)
    return
  }
  if (useSequencesStore.getState().isTopLevelSequence(compositionId)) {
    useCompositionNavigationStore.getState().switchToSequence(compositionId)
    return
  }
  const name =
    label ?? useCompositionsStore.getState().getComposition(compositionId)?.name ?? 'Composition'
  useCompositionNavigationStore.getState().enterComposition(compositionId, name, entryItemId)
}

export function repairCompositeCompositionEditorialLeak(params: {
  compositionId: string
  editorialItemIds: readonly string[]
  suggestedDurationInFrames?: number
}): number {
  const composition = useCompositionsStore.getState().getComposition(params.compositionId)
  if (composition?.editorKind !== 'composite-2d') return 0

  const editorialItemIdSet = new Set(params.editorialItemIds)
  const leakedItemIds = new Set(
    composition.items.filter((item) => editorialItemIdSet.has(item.id)).map((item) => item.id),
  )
  if (leakedItemIds.size === 0) return 0

  const items = composition.items.filter((item) => !leakedItemIds.has(item.id))
  const trackById = new Map(composition.tracks.map((track) => [track.id, track]))
  const retainedTrackIds = new Set(items.map((item) => item.trackId))
  for (const trackId of [...retainedTrackIds]) {
    let parentTrackId = trackById.get(trackId)?.parentTrackId
    while (parentTrackId && !retainedTrackIds.has(parentTrackId)) {
      retainedTrackIds.add(parentTrackId)
      parentTrackId = trackById.get(parentTrackId)?.parentTrackId
    }
  }
  const tracks = composition.tracks.filter((track) => retainedTrackIds.has(track.id))
  const transitions = composition.transitions.filter(
    (transition) =>
      !leakedItemIds.has(transition.leftClipId) && !leakedItemIds.has(transition.rightClipId),
  )
  const keyframes = composition.keyframes.filter((entry) => !leakedItemIds.has(entry.itemId))
  const contentEnd = items.reduce(
    (maximum, item) => Math.max(maximum, item.from + item.durationInFrames),
    1,
  )
  const suggestedDuration = params.suggestedDurationInFrames
  const durationInFrames =
    typeof suggestedDuration === 'number' && Number.isFinite(suggestedDuration)
      ? Math.max(contentEnd, Math.round(suggestedDuration), 1)
      : composition.durationInFrames

  useCompositionsStore.getState().updateComposition(params.compositionId, {
    items,
    tracks,
    transitions,
    keyframes,
    durationInFrames,
  })

  if (useCompositionNavigationStore.getState().activeCompositionId === params.compositionId) {
    useItemsStore.getState().setItems(items)
    useItemsStore.getState().setTracks(tracks)
    useTransitionsStore.getState().setTransitions(transitions)
    useKeyframesStore.getState().setKeyframes(keyframes)
  }
  useTimelineSettingsStore.getState().markDirty()
  return leakedItemIds.size
}

export function openCompositionAsTab(compositionId: string): void {
  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (!composition || composition.editorKind !== 'sequence') return
  useSequencesStore.getState().addTopLevelSequence(compositionId)
  useTimelineSettingsStore.getState().markDirty()
  useCompositionNavigationStore.getState().switchToSequence(compositionId)
}

export function closeSequenceTab(compositionId: string): void {
  const nav = useCompositionNavigationStore.getState()
  if (getActiveTabId(nav.breadcrumbs) === compositionId) {
    nav.switchToSequence(null)
  }
  useSequencesStore.getState().removeTopLevelSequence(compositionId)
  useTimelineSettingsStore.getState().markDirty()
}

export function isCompositionUsedInRootTimeline(
  compositionId: string,
  rootItems: readonly TimelineItem[],
  compositionById: Record<string, SubComposition | undefined>,
): boolean {
  const visited = new Set<string>()
  const stack: Array<readonly TimelineItem[]> = [rootItems]

  while (stack.length > 0) {
    const items = stack.pop()
    if (!items) continue
    for (const item of items) {
      const refId = item.compositionId
      if (!refId) continue
      if (refId === compositionId) return true
      if (!visited.has(refId)) {
        visited.add(refId)
        const childComp = compositionById[refId]
        if (childComp) {
          stack.push(childComp.items)
        }
      }
    }
  }

  return false
}

function findCompositionInstanceInRoot(
  compositionId: string,
  rootItems: readonly TimelineItem[],
): TimelineItem | null {
  return (
    rootItems.find((item) => item.type === 'composition' && item.compositionId === compositionId) ??
    rootItems.find((item) => item.compositionId === compositionId) ??
    null
  )
}

export function insertCompositionIntoMain(compositionId: string): TimelineItem | null {
  const initialComp = useCompositionsStore.getState().getComposition(compositionId)
  if (!initialComp || initialComp.editorKind !== 'composite-2d') return null

  const nav = useCompositionNavigationStore.getState()
  const prevActiveId = nav.activeCompositionId
  const prevWorkspace = useEditorStore.getState().workspace

  if (prevActiveId !== null) {
    nav.switchToSequence(null)
  }

  const compositionsState = useCompositionsStore.getState()
  const composition = compositionsState.getComposition(compositionId)
  if (!composition || composition.editorKind !== 'composite-2d') {
    if (prevActiveId !== null) {
      useCompositionNavigationStore.getState().switchToSequence(prevActiveId)
    }
    return null
  }

  const compositionById = compositionsState.compositionById
  const itemsState = useItemsStore.getState()
  const tracks = itemsState.tracks
  const items = itemsState.items
  const from = Math.max(0, Math.round(usePlaybackStore.getState().currentFrame))
  const durationInFrames = Math.max(1, composition.durationInFrames)
  const hasOverlap = (trackId: string) =>
    items.some(
      (item) =>
        item.trackId === trackId &&
        item.from < from + durationInFrames &&
        item.from + item.durationInFrames > from,
    )

  let nextTracks = tracks
  const videoTracks = nextTracks
    .filter((track) => getTrackKind(track) === 'video' && !track.isGroup && !track.locked)
    .sort((left, right) => right.order - left.order)
  let targetVideoTrack = videoTracks.find((track) => !hasOverlap(track.id))
  if (!targetVideoTrack) {
    const minVideoOrder = nextTracks
      .filter((track) => getTrackKind(track) === 'video')
      .reduce((min, track) => Math.min(min, track.order), 0)
    targetVideoTrack = createClassicTrack({
      tracks: nextTracks,
      kind: 'video',
      order: minVideoOrder - 1,
    })
    nextTracks = [targetVideoTrack, ...nextTracks]
  }

  const placements: Parameters<typeof buildDroppedCompositionTimelineItems>[0]['placements'] = [
    {
      trackId: targetVideoTrack.id,
      from,
      durationInFrames,
      mediaType: 'video',
    },
  ]

  if (compositionHasOwnedAudio({ composition, compositionById })) {
    const audioTracks = nextTracks
      .filter((track) => getTrackKind(track) === 'audio' && !track.isGroup && !track.locked)
      .sort((left, right) => left.order - right.order)
    let targetAudioTrack = audioTracks.find((track) => !hasOverlap(track.id))
    if (!targetAudioTrack) {
      const maxAudioOrder = nextTracks
        .filter((track) => getTrackKind(track) === 'audio')
        .reduce((max, track) => Math.max(max, track.order), 0)
      targetAudioTrack = createClassicTrack({
        tracks: nextTracks,
        kind: 'audio',
        order: maxAudioOrder + 1,
      })
      nextTracks = [...nextTracks, targetAudioTrack]
    }
    placements.push({
      trackId: targetAudioTrack.id,
      from,
      durationInFrames,
      mediaType: 'audio',
    })
  }

  const createdItems = buildDroppedCompositionTimelineItems({
    compositionId,
    composition,
    label: composition.name,
    placements,
  })

  const commands: EditorCommand[] = []
  if (nextTracks !== tracks) {
    commands.push({
      op: 'setTracks',
      tracks_json: serializeTracksForSession(nextTracks),
    })
  }
  if (createdItems.length > 0) {
    commands.push({
      op: 'insertItems',
      items_json: serializeItemsForSession(createdItems),
      repair_transitions: false,
    })
  }

  const inserted = submitTyped<TimelineItem | null>('INSERT_COMPOSITION_INTO_MAIN', commands, {
    payload: { compositionId },
    optimisticApply: () => {
      if (nextTracks !== tracks) {
        useItemsStore.getState().setTracks(nextTracks)
      }
      for (const item of createdItems) {
        useItemsStore.getState()._addItem(item)
      }
      useTimelineSettingsStore.getState().markDirty()
      return createdItems.find((item) => item.type === 'composition') ?? createdItems[0] ?? null
    },
  })

  if (prevWorkspace === 'motion' && prevActiveId) {
    useCompositionNavigationStore.getState().switchToSequence(prevActiveId)
  }

  return inserted
}

export function revealCompositionInMain(compositionId: string): boolean {
  const nav = useCompositionNavigationStore.getState()
  nav.setPendingMotionReturnTab(null)
  nav.switchToSequence(null)
  useEditorStore.getState().setWorkspace('edit')
  const wrapper = findCompositionInstanceInRoot(compositionId, useItemsStore.getState().items)
  if (!wrapper) return false
  useSelectionStore.getState().selectItems([wrapper.id])
  usePlaybackStore.getState().setCurrentFrame(wrapper.from)
  return true
}
