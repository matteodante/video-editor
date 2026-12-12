import type { EditorCommand, MotionBlurPatch } from '@editor/host-bridge'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTransitionsStore } from '@/features/timeline/stores/transitions-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import {
  getActiveSessionCompositionId,
  useSessionStore,
} from '@/features/timeline/stores/session-store'
import { notifyRefusedChange } from '@/features/timeline/stores/session-refusal'
import {
  canAddKeyframeAtFrame,
  reportSessionTransitionBreakages,
} from '@/features/timeline/stores/actions/shared'
import { getSynchronizedLinkedItemsForEdit } from '@/features/timeline/stores/actions/linked-edit'
import {
  isLinkedSelectionEnabled,
  requestPostEditWarmForItems,
} from '@/features/timeline/stores/actions/edit/shared'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { getSourceDimensions, resolveTransform } from '@/infrastructure/composition/transform-resolver'
import type { TimelineItem } from '@/types/timeline'
import { canHoldMotionBlur, DEFAULT_SHUTTER_DEGREES } from '@/studio/motion-blur/settings'
import type { MotionBlurSettings } from '@/studio/motion-blur/types'
import { canHoldSpeedCurve, toSpeedKeyCommands } from '@/studio/speed/actions'
import { areaAt, averageSpeed, type SpeedKey } from '@/studio/speed/curve'
import { normalizeSpeedCurve } from '@/studio/speed/normalize'
import { toRate } from '@/studio/time'
import { SMOOTH_EDIT_DEFAULTS, SMOOTH_EDIT_MIN_FRAMES, smoothEditCurve } from './curve'

export interface SmoothEditInput {
  peak?: number
  slow?: number
  zoom?: number
  /** When true (SDK), prevalidate zoom transition regions and refuse before mutating speed/blur. */
  strictZoom?: boolean
  throwOnRefusal?: boolean
}

export interface SmoothEditOutcome {
  keys: SpeedKey[]
  averageSpeed: number
  durationInFrames: number
  motionBlur: MotionBlurSettings
  zoom: { firstFrame: number; lastFrame: number; scale: number } | null
  zoomBlocked: boolean
}

export function canHoldSmoothEdit(item: TimelineItem): boolean {
  return (
    canHoldSpeedCurve(item) &&
    canHoldMotionBlur(item) &&
    Math.round(item.durationInFrames) >= SMOOTH_EDIT_MIN_FRAMES
  )
}

export function smoothEditLength(
  startFrames: number,
  sourceSpanFrames: number,
  sourceFps: number,
  projectFps: number,
  options: SmoothEditInput = {},
): number {
  const peak = options.peak ?? SMOOTH_EDIT_DEFAULTS.peak
  const slow = options.slow ?? SMOOTH_EDIT_DEFAULTS.slow
  const raw = smoothEditCurve(startFrames, peak, slow)
  const roundedKeys: SpeedKey[] = raw.keys.map((key) => ({
    ...key,
    frame: Math.round(key.frame),
    speed: toHundredth(key.speed),
  }))
  const shape = normalizeSpeedCurve({ keys: roundedKeys }, startFrames)
  if (shape === undefined) return Math.round(startFrames)
  const source = toRate(sourceFps)
  const project = toRate(projectFps)
  return Math.max(
    1,
    Math.round(
      (sourceSpanFrames * source.den * project.num) / (averageSpeed(shape) * source.num * project.den),
    ),
  )
}

function toHundredth(value: number): number {
  return Math.round(value * 100) / 100
}

function resolvedSize(item: TimelineItem): { width: number; height: number } {
  const metadata = useProjectStore.getState().currentProject?.metadata
  const fps = useTimelineSettingsStore.getState().fps
  const canvas = { width: metadata?.width ?? 1920, height: metadata?.height ?? 1080, fps }
  const { width, height } = resolveTransform(item, canvas, getSourceDimensions(item))
  return { width, height }
}

export function buildZoomKeyframeCommands(
  item: TimelineItem,
  lastFrame: number,
  scale: number,
  compositionId: string | null | undefined,
): EditorCommand[] {
  const { width, height } = resolvedSize(item)
  return [
    { op: 'clearKeyframeLane', composition_id: compositionId, item_id: item.id, property: 'width' },
    { op: 'clearKeyframeLane', composition_id: compositionId, item_id: item.id, property: 'height' },
    { op: 'clearKeyframeLane', composition_id: compositionId, item_id: item.id, property: 'scale' },
    {
      op: 'setKeyframe',
      composition_id: compositionId,
      item_id: item.id,
      property: 'width',
      frame: 0,
      value: toHundredth(width),
      easing: 'ease-in-out',
    },
    {
      op: 'setKeyframe',
      composition_id: compositionId,
      item_id: item.id,
      property: 'width',
      frame: lastFrame,
      value: toHundredth(width * scale),
      easing: 'linear',
    },
    {
      op: 'setKeyframe',
      composition_id: compositionId,
      item_id: item.id,
      property: 'height',
      frame: 0,
      value: toHundredth(height),
      easing: 'ease-in-out',
    },
    {
      op: 'setKeyframe',
      composition_id: compositionId,
      item_id: item.id,
      property: 'height',
      frame: lastFrame,
      value: toHundredth(height * scale),
      easing: 'linear',
    },
  ]
}

export function buildSmoothMotionBlur(before: TimelineItem): {
  settings: MotionBlurSettings
  patch: MotionBlurPatch
} {
  const shutterDegrees =
    before.type === 'video'
      ? (before.motionBlur?.shutterDegrees ?? DEFAULT_SHUTTER_DEGREES)
      : DEFAULT_SHUTTER_DEGREES
  const settings: MotionBlurSettings = {
    shutterDegrees,
    smoothSlowMotion: 'optical-flow',
  }
  const patch: MotionBlurPatch = {
    shutterDegrees,
    smoothSlowMotion: 'optical-flow',
  }
  return { settings, patch }
}

function isZoomEndpointBlockedByTransition(
  itemId: string,
  currentDuration: number,
  expectedLength: number,
): boolean {
  if (!canAddKeyframeAtFrame(itemId, 0)) return true
  if (!canAddKeyframeAtFrame(itemId, expectedLength - 1)) return true
  // When a clip grows and already carries an outgoing transition, check the current end frame too
  // because the transition region occupies the trailing portion of the clip.
  if (expectedLength >= currentDuration && !canAddKeyframeAtFrame(itemId, currentDuration - 1)) {
    return true
  }
  return false
}

export async function smoothEditClip(
  itemId: string,
  options: SmoothEditInput = {},
): Promise<SmoothEditOutcome | undefined> {
  const { items, tracks, itemById } = useItemsStore.getState()
  const start = itemById[itemId]
  if (start === undefined || !canHoldSmoothEdit(start)) return undefined
  const peak = options.peak ?? SMOOTH_EDIT_DEFAULTS.peak
  const slow = options.slow ?? SMOOTH_EDIT_DEFAULTS.slow
  const zoom = options.zoom ?? SMOOTH_EDIT_DEFAULTS.zoom

  const timelineFps = useTimelineSettingsStore.getState().fps || 30
  const sourceFps = start.sourceFps ?? timelineFps
  const existingCurveSpan =
    start.type === 'video' && start.speedCurve
      ? Math.floor((areaAt(start.speedCurve, start.durationInFrames) * sourceFps) / timelineFps)
      : undefined
  const sourceSpan =
    start.sourceStart !== undefined && start.sourceEnd !== undefined
      ? Math.max(1, start.sourceEnd - start.sourceStart)
      : Math.max(
          1,
          existingCurveSpan ?? (start.durationInFrames * (start.speed ?? 1) * sourceFps) / timelineFps,
        )
  const rawCurve = smoothEditCurve(start.durationInFrames, peak, slow)
  const expectedLength = smoothEditLength(
    start.durationInFrames,
    sourceSpan,
    sourceFps,
    timelineFps,
    { peak, slow },
  )
  const { settings: motionBlur, patch: motionBlurPatch } = buildSmoothMotionBlur(start)

  const wantsZoom = zoom > 0 && expectedLength >= 2
  const zoomBlocked =
    wantsZoom && isZoomEndpointBlockedByTransition(start.id, start.durationInFrames, expectedLength)
  if (zoomBlocked && options.strictZoom) {
    return {
      keys: [],
      averageSpeed: 1,
      durationInFrames: start.durationInFrames,
      motionBlur,
      zoom: null,
      zoomBlocked: true,
    }
  }

  const synchronized = getSynchronizedLinkedItemsForEdit(
    items,
    itemId,
    isLinkedSelectionEnabled(),
  )
  const linkedIds = synchronized
    .filter((candidate) => candidate.id !== itemId)
    .map((candidate) => candidate.id)
  const lockedTrackIds = tracks.filter((track) => track.locked).map((track) => track.id)
  const compositionId = getActiveSessionCompositionId()
  const zoomResult =
    wantsZoom && !zoomBlocked
      ? { firstFrame: 0, lastFrame: expectedLength - 1, scale: 1 + zoom }
      : null

  const commands: EditorCommand[] = [
    {
      op: 'setSpeedCurve',
      composition_id: compositionId,
      item_id: itemId,
      keys: toSpeedKeyCommands(rawCurve),
      linked_item_ids: linkedIds,
      locked_track_ids: lockedTrackIds,
    },
    {
      op: 'setMotionBlur',
      composition_id: compositionId,
      item_id: itemId,
      motion_blur: motionBlurPatch,
    },
    ...(zoomResult
      ? buildZoomKeyframeCommands(start, zoomResult.lastFrame, zoomResult.scale, compositionId)
      : []),
  ]

  const transitionsBefore = useTransitionsStore.getState().transitions
  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'batch',
        composition_id: compositionId,
        commands,
      },
      { type: 'SMOOTH_EDIT', payload: { id: itemId, peak, slow, zoom } },
    )
    if (!delta) return undefined
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    if (options.throwOnRefusal) throw error
    notifyRefusedChange(error)
    return undefined
  }

  const stretched = useItemsStore.getState().itemById[itemId]
  const curve = stretched?.speedCurve
  if (stretched === undefined || curve === undefined) return undefined
  return {
    keys: curve.keys.map((key) => ({ ...key })),
    averageSpeed: averageSpeed(curve),
    durationInFrames: stretched.durationInFrames,
    motionBlur,
    zoom: zoomResult,
    zoomBlocked,
  }
}
