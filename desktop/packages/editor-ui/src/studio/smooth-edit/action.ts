import type { KeyframeAddPayload } from '@/features/timeline/stores/keyframes-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useKeyframesStore } from '@/features/timeline/stores/keyframes-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { execute, canAddKeyframeAtFrame } from '@/features/timeline/stores/actions/shared'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { getSourceDimensions, resolveTransform } from '@/_legacy/runtime/composition-runtime/utils/transform-resolver'
import type { TimelineItem } from '@/types/timeline'
import { canHoldMotionBlur, DEFAULT_SHUTTER_DEGREES } from '@/studio/motion-blur/settings'
import type { MotionBlurSettings } from '@/studio/motion-blur/types'
import { applySpeedCurve, canHoldSpeedCurve } from '@/studio/speed/actions'
import { averageSpeed, type SpeedKey } from '@/studio/speed/curve'
import { normalizeSpeedCurve } from '@/studio/speed/normalize'
import { toRate } from '@/studio/time'
import { SMOOTH_EDIT_DEFAULTS, SMOOTH_EDIT_MIN_FRAMES, smoothEditCurve } from './curve'

export interface SmoothEditInput {
  peak?: number
  slow?: number
  zoom?: number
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
  const shape = normalizeSpeedCurve(smoothEditCurve(startFrames, peak, slow), startFrames)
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

function zoomPayloads(item: TimelineItem, lastFrame: number, scale: number): KeyframeAddPayload[] {
  const { width, height } = resolvedSize(item)
  const lanes = [
    ['width', width],
    ['height', height],
  ] as const
  return lanes.flatMap(([property, value]) => [
    { itemId: item.id, property, frame: 0, value: toHundredth(value), easing: 'ease-in-out' as const },
    { itemId: item.id, property, frame: lastFrame, value: toHundredth(value * scale), easing: 'linear' as const },
  ])
}

function turnOnBlur(before: TimelineItem): MotionBlurSettings {
  const motionBlur: MotionBlurSettings = {
    shutterDegrees:
      before.type === 'video'
        ? (before.motionBlur?.shutterDegrees ?? DEFAULT_SHUTTER_DEGREES)
        : DEFAULT_SHUTTER_DEGREES,
    smoothSlowMotion: 'optical-flow',
  }
  useItemsStore.getState()._updateItem(before.id, { motionBlur: { ...motionBlur } })
  return motionBlur
}

function writeZoom(
  item: TimelineItem,
  zoom: number,
): { zoom: SmoothEditOutcome['zoom']; blocked: boolean } {
  const lastFrame = item.durationInFrames - 1
  if (zoom <= 0 || lastFrame < 1) return { zoom: null, blocked: false }
  if (!canAddKeyframeAtFrame(item.id, 0) || !canAddKeyframeAtFrame(item.id, lastFrame)) {
    return { zoom: null, blocked: true }
  }
  const keyframes = useKeyframesStore.getState()
  keyframes._removeKeyframesForProperty(item.id, 'width')
  keyframes._removeKeyframesForProperty(item.id, 'height')
  keyframes._removeVectorKeyframesForProperty(item.id, 'scale')
  keyframes._addKeyframes(zoomPayloads(item, lastFrame, 1 + zoom))
  useTimelineSettingsStore.getState().markDirty()
  return { zoom: { firstFrame: 0, lastFrame, scale: 1 + zoom }, blocked: false }
}

export function smoothEditClip(itemId: string, options: SmoothEditInput = {}): SmoothEditOutcome | undefined {
  const start = useItemsStore.getState().itemById[itemId]
  if (start === undefined || !canHoldSmoothEdit(start)) return undefined
  const peak = options.peak ?? SMOOTH_EDIT_DEFAULTS.peak
  const slow = options.slow ?? SMOOTH_EDIT_DEFAULTS.slow
  const zoom = options.zoom ?? SMOOTH_EDIT_DEFAULTS.zoom

  return execute(
    'SMOOTH_EDIT',
    () => {
      applySpeedCurve(itemId, smoothEditCurve(start.durationInFrames, peak, slow))
      const stretched = useItemsStore.getState().itemById[itemId]
      const curve = stretched?.speedCurve
      if (stretched === undefined || curve === undefined) return undefined

      const motionBlur = turnOnBlur(start)
      const { zoom: zoomResult, blocked } = writeZoom(stretched, zoom)
      return {
        keys: curve.keys.map((key) => ({ ...key })),
        averageSpeed: averageSpeed(curve),
        durationInFrames: stretched.durationInFrames,
        motionBlur,
        zoom: zoomResult,
        zoomBlocked: blocked,
      }
    },
    { id: itemId, peak, slow, zoom },
  )
}
