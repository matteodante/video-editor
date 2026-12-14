import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTransitionsStore } from '@/features/timeline/stores/transitions-store'
import { useMarkersStore } from '@/features/timeline/stores/markers-store'
import {
  getActiveSessionCompositionId,
  useSessionStore,
} from '@/features/timeline/stores/session-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { reportSessionTransitionBreakages } from '@/features/timeline/stores/actions/shared'
import { requestPostEditWarmForItems } from '@/features/timeline/stores/actions/edit/shared'
import { getSynchronizedLinkedItemsForEdit } from '@/features/timeline/stores/actions/linked-edit'
import {
  sourceToTimelineFrames,
  timelineToSourceFrames,
} from '@/features/timeline/utils/source-calculations'
import {
  canAddTransition,
  getMaxTransitionDurationForHandles,
} from '@/features/timeline/utils/transition-utils'
import { toRate } from '@/studio/time'
import { findBeatFrames } from '@/studio/beats/mark'
import { toSpeedKeyCommands } from '@/studio/speed/actions'
import { averageSpeed } from '@/studio/speed/curve'
import { requireClip } from '@/studio/sdk/context'
import { studioError, type StudioError } from '@/studio/sdk/errors'
import type { Frame, SmoothEditTimelineOptions, SmoothEditTimelineResult } from '@/studio/sdk/types'
import {
  buildSmoothMotionBlur,
  buildZoomKeyframeCommands,
  canHoldSmoothEdit,
  smoothEditLength,
} from './action'
import { smoothEditCurve, SMOOTH_EDIT_DEFAULTS } from './curve'
import { planSmoothEdit, SMOOTH_SHOT_BARS, type PlanClip, type SmoothPlan } from './plan'

const METHOD = 'clips.smoothEditTimeline'

const SMOOTH_CROSSFADE_SECONDS = 0.25

export interface SongInfo {
  id: string
  label: string
  from: Frame
  durationInFrames: number
}

export interface SmoothEditPreview {
  plan: SmoothPlan
  clipCount: number
  unsupported: string[]
}

interface SimItem {
  item: TimelineItem
  from: number
  trackId: string
  duration: number
  sourceStart: number
  sourceStartOffset: number
  sourceEnd: number
  sourceDuration: number | undefined
  sourceFps: number
  speed: number
  hasSpeedCurve: boolean
}

function timelineFps(): number {
  return useTimelineSettingsStore.getState().fps
}

export function listSongs(): SongInfo[] {
  const items = useItemsStore.getState().items
  const videoGroups = new Set(
    items.filter((item) => item.type === 'video' && item.linkedGroupId).map((item) => item.linkedGroupId),
  )
  return items
    .filter(
      (item) =>
        item.type === 'audio' &&
        item.mediaId !== undefined &&
        !(item.linkedGroupId !== undefined && videoGroups.has(item.linkedGroupId)),
    )
    .toSorted((a, b) => b.durationInFrames - a.durationInFrames || a.from - b.from)
    .map((item) => ({ id: item.id, label: item.label, from: item.from, durationInFrames: item.durationInFrames }))
}

function videoClips(): TimelineItem[] {
  return useItemsStore
    .getState()
    .items.filter((item) => item.type === 'video')
    .toSorted((a, b) => a.from - b.from || a.trackId.localeCompare(b.trackId))
}

function sourceRateOf(item: TimelineItem): number {
  return item.sourceFps ?? timelineFps()
}

function availableFrames(item: TimelineItem): number {
  const start = item.sourceStart ?? 0
  const end = item.sourceDuration ?? item.sourceEnd
  if (end === undefined) return item.durationInFrames
  return sourceToTimelineFrames(Math.max(0, end - start), 1, sourceRateOf(item), timelineFps())
}

export function startLengthFor(shotFrames: number, sourceFps: number, projectFps: number): number {
  const { peak, slow } = SMOOTH_EDIT_DEFAULTS
  const shape = smoothEditCurve(shotFrames, peak, slow)
  const guess = Math.max(4, Math.round(shotFrames * averageSpeed(shape)))
  const lengthAt = (start: number): number =>
    smoothEditLength(start, timelineToSourceFrames(start, 1, projectFps, sourceFps), sourceFps, projectFps)
  for (const offset of [0, 1, -1, 2, -2, 3, -3]) {
    const start = guess + offset
    if (start >= 4 && lengthAt(start) === shotFrames) return start
  }
  return guess
}

export function previewSmoothEdit(songId: string, beats: readonly number[], bars: number): SmoothEditPreview {
  const song = useItemsStore.getState().itemById[songId]
  const fps = timelineFps()
  const clips = videoClips()
  const unsupported = clips.filter((clip) => !canHoldSmoothEdit(clip)).map((clip) => clip.id)
  const planClips: PlanClip[] = clips
    .filter((clip) => canHoldSmoothEdit(clip))
    .map((clip) => ({ id: clip.id, availableFrames: availableFrames(clip) }))
  const byId = new Map(clips.map((clip) => [clip.id, clip]))
  const plan = planSmoothEdit({
    beats,
    songEnd: song === undefined ? 0 : song.from + song.durationInFrames,
    bars,
    clips: planClips,
    footageFor: (shotFrames, clipId) => startLengthFor(shotFrames, sourceRateOf(byId.get(clipId)!), fps),
  })
  return { plan, clipCount: clips.length, unsupported }
}

function stored(id: string): TimelineItem {
  const item = useItemsStore.getState().itemById[id]
  if (item === undefined) throw studioError({ code: 'NOT_FOUND', method: METHOD, message: `clip ${id} is gone` })
  return item
}

function emptyPlanError(plan: SmoothPlan, songId: string): StudioError {
  return studioError({
    code: 'CONFLICT',
    method: METHOD,
    message:
      plan.beatFrames <= 0
        ? `no beats were found in clip ${JSON.stringify(songId)}, so there is nothing to cut to`
        : 'no video clip fits a shot before the end of the song',
    hint: 'Pick a song with a clear beat, put video clips with enough footage on the timeline, or choose shorter shots.',
  })
}

function toSimTimelineItem(sim: SimItem): TimelineItem {
  return {
    ...sim.item,
    from: sim.from,
    trackId: sim.trackId,
    durationInFrames: sim.duration,
    sourceStart: sim.sourceStart,
    sourceEnd: sim.sourceEnd,
    sourceDuration: sim.sourceDuration,
    sourceFps: sim.sourceFps,
    speed: sim.speed,
  } as TimelineItem
}

function planCrossfade(
  left: SimItem,
  right: SimItem,
  frames: number,
  fps: number,
  compositionId: string | null | undefined,
): EditorCommand | null {
  const leftClip = toSimTimelineItem(left)
  const rightClip = toSimTimelineItem(right)
  const maxByClipDuration = Math.floor(Math.min(left.duration, right.duration) - 1)
  if (maxByClipDuration < 1) return null

  const tries: Array<{ durationInFrames: number; alignment: number }> = []
  for (const durationInFrames of [frames, Math.floor(frames / 2)]) {
    if (durationInFrames < 1) continue
    tries.push(
      { durationInFrames, alignment: 0.5 },
      { durationInFrames, alignment: 0 },
      { durationInFrames, alignment: 1 },
    )
  }
  for (const attempt of tries) {
    let duration = Math.max(1, Math.min(Math.round(attempt.durationInFrames), maxByClipDuration))
    const maxHandle = getMaxTransitionDurationForHandles(leftClip, rightClip, attempt.alignment, fps)
    if (maxHandle < 1) continue
    duration = Math.min(duration, maxHandle)
    const validation = canAddTransition(leftClip, rightClip, duration, attempt.alignment, fps)
    if (!validation.canAdd) continue
    return {
      op: 'addTransition',
      composition_id: compositionId,
      transition: {
        id: crypto.randomUUID(),
        trackId: left.trackId,
        leftClipId: left.item.id,
        rightClipId: right.item.id,
        presentation: 'fade',
        durationInFrames: duration,
        alignment: attempt.alignment,
      },
    }
  }
  return null
}

export async function applySmoothPlan(
  songId: string,
  beats: readonly number[],
  bars: number,
  options: { crossfade: boolean },
): Promise<SmoothEditTimelineResult> {
  const song = requireClip(songId, METHOD, 'songId')
  const preview = previewSmoothEdit(songId, beats, bars)
  const { plan } = preview
  if (plan.shots.length === 0) throw emptyPlanError(plan, songId)
  const fps = timelineFps()
  const crossfadeFrames = Math.max(1, Math.round(fps * SMOOTH_CROSSFADE_SECONDS))
  const songEnd = song.from + song.durationInFrames
  const baseTrack = stored(plan.shots[0]!.clipId).trackId

  const shotIds = plan.shots.map((shot) => shot.clipId)
  const leftoverIds = videoClips()
    .map((clip) => clip.id)
    .filter((id) => !shotIds.includes(id))
  const allManagedIds = [...shotIds, ...leftoverIds]

  const itemsState = useItemsStore.getState()
  const lockedTrackList = itemsState.tracks.filter((track) => track.locked).map((track) => track.id)
  const lockedTrackIds = new Set(lockedTrackList)
  for (const clipId of allManagedIds) {
    const clip = stored(clipId)
    if (lockedTrackIds.has(clip.trackId)) {
      throw studioError({
        code: 'CONFLICT',
        method: METHOD,
        message: `track ${JSON.stringify(clip.trackId)} is locked`,
        entity: { kind: 'clip', id: clipId },
      })
    }
  }

  const compositionId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = []

  // Build local simulation state for all managed clips and their synchronized linked partners so
  // every sub-command in the single atomic Rust `Batch` computes exact positions and durations.
  const linkedByAnchor = new Map<string, string[]>()
  const simById = new Map<string, SimItem>()
  const registerSim = (item: TimelineItem): SimItem => {
    const existing = simById.get(item.id)
    if (existing) return existing
    const srcStart = item.sourceStart ?? 0
    const srcStartOffset =
      !item.isReversed &&
      item.sourceFrameOffset &&
      item.sourceFrameOffset.den > 0
        ? item.sourceFrameOffset.num / item.sourceFrameOffset.den
        : 0
    const srcFps = item.sourceFps ?? fps
    const srcEnd =
      item.sourceEnd !== undefined
        ? item.sourceEnd
        : srcStart +
          Math.floor(
            srcStartOffset + timelineToSourceFrames(item.durationInFrames, item.speed ?? 1, fps, srcFps),
          )
    const entry: SimItem = {
      item,
      from: item.from,
      trackId: item.trackId,
      duration: item.durationInFrames,
      sourceStart: srcStart,
      sourceStartOffset: srcStartOffset,
      sourceEnd: srcEnd,
      sourceDuration: item.sourceDuration,
      sourceFps: srcFps,
      speed: item.speed ?? 1,
      hasSpeedCurve: item.speedCurve !== undefined,
    }
    simById.set(item.id, entry)
    return entry
  }

  for (const id of allManagedIds) {
    const group = getSynchronizedLinkedItemsForEdit(itemsState.items, id, true)
    const companions = group
      .filter((candidate) => candidate.id !== id && !lockedTrackIds.has(candidate.trackId))
      .map((candidate) => candidate.id)
    linkedByAnchor.set(id, companions)
    registerSim(stored(id))
    for (const compId of companions) {
      const comp = itemsState.itemById[compId]
      if (comp) registerSim(comp)
    }
  }

  const pushMoveGroup = (anchorId: string, toFrame: number, newTrackId?: string): void => {
    const anchor = simById.get(anchorId)
    if (!anchor) return
    const delta = toFrame - anchor.from
    const companions = linkedByAnchor.get(anchorId) ?? []
    for (const memberId of [anchorId, ...companions]) {
      const sim = simById.get(memberId)
      if (!sim) continue
      const nextFrom = Math.max(0, sim.from + delta)
      const nextTrack = memberId === anchorId && newTrackId !== undefined ? newTrackId : undefined
      if (nextFrom === sim.from && (nextTrack === undefined || nextTrack === sim.trackId)) continue
      commands.push({
        op: 'moveItem',
        composition_id: compositionId,
        item_id: memberId,
        new_from: nextFrom,
        ...(nextTrack !== undefined ? { new_track_id: nextTrack } : {}),
      })
      sim.from = nextFrom
      if (nextTrack !== undefined) sim.trackId = nextTrack
    }
  }

  // 1. Remove transitions touching any managed clip.
  const touchedSet = new Set(allManagedIds)
  for (const transition of useTransitionsStore.getState().transitions) {
    if (touchedSet.has(transition.leftClipId) || touchedSet.has(transition.rightClipId)) {
      commands.push({
        op: 'removeTransition',
        composition_id: compositionId,
        transition_id: transition.id,
      })
    }
  }

  // 2. Park all managed clips past the end of the timeline so trims/curves never collide.
  const farthest = Math.max(
    songEnd,
    ...itemsState.items.map((item) => item.from + item.durationInFrames),
  )
  const room =
    Math.max(...allManagedIds.map((id) => availableFrames(stored(id)) + stored(id).durationInFrames)) +
    100
  allManagedIds.forEach((id, index) => {
    pushMoveGroup(id, farthest + 1000 + index * room)
  })

  // 3. Prepare, smooth-edit, trim, and place every planned shot.
  const { peak, slow, zoom } = SMOOTH_EDIT_DEFAULTS
  for (const shot of plan.shots) {
    const sim = simById.get(shot.clipId)!
    const linkedIds = linkedByAnchor.get(shot.clipId) ?? []
    const syncCompanionsDuration = (nextDuration: number, nextSpeed?: number): void => {
      for (const compId of linkedIds) {
        const comp = simById.get(compId)
        if (!comp) continue
        comp.duration = nextDuration
        if (nextSpeed !== undefined) comp.speed = nextSpeed
      }
    }

    if (sim.hasSpeedCurve) {
      commands.push({
        op: 'setSpeedCurve',
        composition_id: compositionId,
        item_id: shot.clipId,
        keys: null,
        linked_item_ids: linkedIds,
        locked_track_ids: lockedTrackList,
      })
      sim.hasSpeedCurve = false
      sim.sourceStartOffset = 0
    }

    if (Math.abs(sim.speed - 1) > 1e-9) {
      const span = Math.max(1, sim.sourceEnd - sim.sourceStart)
      const resetDuration = Math.max(1, Math.round(sourceToTimelineFrames(span, 1, sim.sourceFps, fps)))
      commands.push({
        op: 'rateStretch',
        composition_id: compositionId,
        targets: [
          {
            item_id: shot.clipId,
            new_from: sim.from,
            new_duration: resetDuration,
            new_speed: 1,
            linked_item_ids: linkedIds,
            keep_speed_curve: false,
          },
        ],
        ripple_mode: 'none',
        locked_track_ids: lockedTrackList,
      })
      sim.speed = 1
      sim.duration = resetDuration
      syncCompanionsDuration(resetDuration, 1)
    }

    // Refine start length before curve so smoothEditLength hits shot.durationInFrames.
    const srcRate = toRate(sim.sourceFps)
    const projRate = toRate(fps)
    const maxStartDuration =
      sim.sourceDuration !== undefined
        ? Math.max(
            1,
            Math.floor(
              sourceToTimelineFrames(
                Math.max(1, sim.sourceDuration - (sim.sourceStart + sim.sourceStartOffset)),
                1,
                sim.sourceFps,
                fps,
              ),
            ),
          )
        : Number.MAX_SAFE_INTEGER
    let start = startLengthFor(shot.durationInFrames, sim.sourceFps, fps)
    let chosenStart = sim.duration
    let chosenSourceSpan = Math.max(1, sim.sourceEnd - sim.sourceStart)
    for (let attempt = 0; attempt < 6; attempt += 1) {
      const clampedStart = Math.max(1, Math.min(start, maxStartDuration))
      const rawEnd = Math.floor(
        sim.sourceStart +
          sim.sourceStartOffset +
          (clampedStart * srcRate.num * projRate.den) / (srcRate.den * projRate.num),
      )
      const clampedEnd =
        sim.sourceDuration !== undefined ? Math.min(sim.sourceDuration, rawEnd) : rawEnd
      const nextSourceSpan = Math.max(1, clampedEnd - sim.sourceStart)
      chosenStart = clampedStart
      chosenSourceSpan = nextSourceSpan
      const got = smoothEditLength(clampedStart, nextSourceSpan, sim.sourceFps, fps)
      if (got === shot.durationInFrames) break
      start += got < shot.durationInFrames ? 1 : -1
    }

    const trimDelta = chosenStart - sim.duration
    if (trimDelta !== 0) {
      commands.push({
        op: 'edgeTrim',
        composition_id: compositionId,
        item_id: shot.clipId,
        edge: 'end',
        delta: trimDelta,
        linked_item_ids: linkedIds,
        locked_track_ids: lockedTrackList,
        break_transition_ids: [],
        attached_captions: [],
        media_durations: {},
      })
      sim.duration = chosenStart
      sim.sourceEnd = Math.min(
        sim.sourceDuration ?? Number.POSITIVE_INFINITY,
        sim.sourceStart + chosenSourceSpan,
      )
      syncCompanionsDuration(chosenStart)
    }

    const rawCurve = smoothEditCurve(sim.duration, peak, slow)
    const expectedLength = smoothEditLength(
      sim.duration,
      Math.max(1, sim.sourceEnd - sim.sourceStart),
      sim.sourceFps,
      fps,
      { peak, slow },
    )
    const { patch: motionBlurPatch } = buildSmoothMotionBlur(sim.item)

    commands.push(
      {
        op: 'setSpeedCurve',
        composition_id: compositionId,
        item_id: shot.clipId,
        keys: toSpeedKeyCommands(rawCurve),
        linked_item_ids: linkedIds,
        locked_track_ids: lockedTrackList,
      },
      {
        op: 'setMotionBlur',
        composition_id: compositionId,
        item_id: shot.clipId,
        motion_blur: motionBlurPatch,
      },
    )
    const curveAvgSpeed = averageSpeed(rawCurve)
    sim.duration = expectedLength
    sim.speed = curveAvgSpeed
    sim.hasSpeedCurve = true
    sim.sourceStartOffset = 0
    syncCompanionsDuration(expectedLength, curveAvgSpeed)

    const over = sim.duration - shot.durationInFrames
    if (over > 0) {
      commands.push({
        op: 'edgeTrim',
        composition_id: compositionId,
        item_id: shot.clipId,
        edge: 'end',
        delta: -over,
        linked_item_ids: linkedIds,
        locked_track_ids: lockedTrackList,
        break_transition_ids: [],
        attached_captions: [],
        media_durations: {},
      })
      sim.duration = shot.durationInFrames
      syncCompanionsDuration(shot.durationInFrames)
    }

    const lastZoomFrame = sim.duration - 1
    if (zoom > 0 && lastZoomFrame >= 1) {
      commands.push(
        ...buildZoomKeyframeCommands(sim.item, lastZoomFrame, 1 + zoom, compositionId),
      )
    }

    pushMoveGroup(shot.clipId, shot.from, baseTrack)
  }

  // 4. Lay leftover clips sequentially after the song and shots.
  let nextLeftover = Math.max(
    songEnd,
    ...plan.shots.map((shot) => shot.from + shot.durationInFrames),
  )
  for (const id of leftoverIds) {
    const sim = simById.get(id)!
    pushMoveGroup(id, nextLeftover)
    nextLeftover += sim.duration
  }

  // 5. Add crossfades between adjacent shots when handles permit.
  let crossfades = 0
  if (options.crossfade) {
    for (let index = 1; index < plan.shots.length; index += 1) {
      const left = simById.get(plan.shots[index - 1]!.clipId)!
      const right = simById.get(plan.shots[index]!.clipId)!
      if (left.from + left.duration === right.from) {
        const cmd = planCrossfade(left, right, crossfadeFrames, fps, compositionId)
        if (cmd) {
          commands.push(cmd)
          crossfades += 1
        }
      }
    }
  }

  const transitionsBefore = useTransitionsStore.getState().transitions
  const existingMarkers = useMarkersStore.getState().markers
  const taken = new Set(existingMarkers.map((marker) => marker.frame))
  const addedMarkers: Array<{ id: string; frame: number; color: string }> = []
  for (const frame of beats) {
    if (!taken.has(frame)) {
      addedMarkers.push({ id: crypto.randomUUID(), frame, color: '#3B82F6' })
      taken.add(frame)
    }
  }
  if (addedMarkers.length > 0) {
    const mergedMarkers = [
      ...existingMarkers.map((marker) => ({
        id: marker.id,
        frame: marker.frame,
        color: marker.color,
        ...(marker.label ? { label: marker.label } : {}),
      })),
      ...addedMarkers,
    ].sort((a, b) => a.frame - b.frame || a.id.localeCompare(b.id))
    commands.push({
      op: 'setMarkers',
      composition_id: compositionId,
      markers: mergedMarkers,
    })
  }

  const delta = await useSessionStore.getState().dispatchCommand(
    {
      op: 'batch',
      composition_id: compositionId,
      commands,
    },
    { type: 'CLIPS_SMOOTH_EDIT_TIMELINE', payload: { songId, bars } },
  )
  if (delta) {
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  }

  return {
    songId,
    bars,
    beats: beats.length,
    firstDownbeat: plan.firstDownbeat,
    shots: plan.shots.map((shot) => {
      const item = stored(shot.clipId)
      return { clipId: shot.clipId, from: item.from, durationInFrames: item.durationInFrames }
    }),
    crossfades,
    tooShort: plan.tooShort,
    unsupported: preview.unsupported,
    afterSong: plan.afterSong,
  }
}

function resolveSong(songId: string | undefined): SongInfo {
  const songs = listSongs()
  const found = songId === undefined ? songs[0] : songs.find((song) => song.id === songId)
  if (found !== undefined) return found
  if (songId !== undefined) {
    requireClip(songId, METHOD, 'songId')
    throw studioError({
      code: 'UNSUPPORTED',
      method: METHOD,
      argument: 'songId',
      message: `clip ${JSON.stringify(songId)} is not an audio clip of a song`,
      hint: 'Pass the id of an audio clip, or leave songId out to use the longest one.',
    })
  }
  throw studioError({
    code: 'CONFLICT',
    method: METHOD,
    message: 'there is no song on the timeline: no audio clip to cut to',
    hint: 'Add a song to the timeline first.',
  })
}

export function isShotBars(value: unknown): value is (typeof SMOOTH_SHOT_BARS)[number] {
  return SMOOTH_SHOT_BARS.some((bars) => bars === value)
}

export async function smoothEditTimeline(
  options: SmoothEditTimelineOptions = {},
): Promise<SmoothEditTimelineResult> {
  const bars = options.bars ?? 1
  const crossfadeOn = options.crossfade ?? true
  const song = resolveSong(options.songId)
  const beats = await findBeatFrames(song.id, {}, METHOD)
  return applySmoothPlan(song.id, beats, bars, { crossfade: crossfadeOn })
}
