import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { execute } from '@/features/timeline/stores/actions/shared'
import { rateStretchItemWithoutHistory } from '@/features/timeline/stores/timeline-actions'
import { getSynchronizedLinkedItemsForEdit } from '@/features/timeline/stores/actions/linked-edit'
import { isLinkedSelectionEnabled } from '@/features/timeline/stores/actions/edit/shared'
import { timelineToSourceFrames } from '@/features/timeline/utils/source-calculations'
import { floorFraction, multiplyFractions, rateRatio, toRate } from '@/studio/time'
import { averageSpeed, constantSpeed, type SpeedCurve } from './curve'
import { scaledEaseFields } from './ease-cut'
import { exactAreaAt } from './exact-curve'
import { sourceFramesAt } from './mapping'
import { normalizeSpeedCurve } from './normalize'

export function canHoldSpeedCurve(item: TimelineItem): boolean {
  if (item.type !== 'video') return false
  return item.isReversed !== true
}

function curveTargets(itemId: string): TimelineItem[] {
  const items = useItemsStore.getState().items
  return getSynchronizedLinkedItemsForEdit(items, itemId, isLinkedSelectionEnabled()).filter(
    canHoldSpeedCurve,
  )
}

function currentSourceSpan(item: TimelineItem): number {
  const sourceStart = item.sourceStart ?? 0
  if (item.sourceEnd !== undefined) return Math.max(1, item.sourceEnd - sourceStart)
  const fps = useTimelineSettingsStore.getState().fps
  const duration = Math.round(item.durationInFrames)
  if (item.speedCurve !== undefined) {
    return Math.max(
      1,
      Math.floor(
        sourceFramesAt(item.speedCurve, duration, toRate(item.sourceFps ?? fps), toRate(fps)),
      ),
    )
  }
  return Math.max(1, timelineToSourceFrames(duration, item.speed ?? 1, fps, item.sourceFps ?? fps))
}

function toHundredth(speed: number): number {
  return Math.round(speed * 100) / 100
}

function curveSourceEnd(item: TimelineItem, curve: SpeedCurve, duration: number): number {
  const fps = useTimelineSettingsStore.getState().fps
  const span = multiplyFractions(
    exactAreaAt(curve, duration),
    rateRatio(toRate(item.sourceFps ?? fps), toRate(fps)),
  )
  const sourceStart = Math.max(0, Math.floor(item.sourceStart ?? 0))
  const end = sourceStart + Math.max(1, Number(floorFraction(span)))
  return Math.min(item.sourceDuration ?? Number.POSITIVE_INFINITY, end)
}

export function setSpeedCurve(itemId: string, curve: SpeedCurve | null): void {
  execute('SET_SPEED_CURVE', () => applySpeedCurve(itemId, curve), { id: itemId })
}

export function applySpeedCurve(itemId: string, curve: SpeedCurve | null): void {
  const itemsStore = useItemsStore.getState()
  const item = itemsStore.itemById[itemId]
  if (item === undefined || !canHoldSpeedCurve(item)) return
  const targets = curveTargets(itemId)

  if (curve === null) {
    for (const target of targets) {
      itemsStore._updateItem(target.id, { speedCurve: undefined, sourceFrameOffset: undefined })
    }
    useTimelineSettingsStore.getState().markDirty()
    return
  }

  const authored = {
    keys: curve.keys.map((key) => ({
      frame: key.frame,
      speed: toHundredth(key.speed),
      ...(key.ease !== undefined ? { ease: key.ease } : {}),
      ...(key.easeSlice !== undefined ? { easeSlice: key.easeSlice } : {}),
    })),
  }
  const shape = normalizeSpeedCurve(authored, item.durationInFrames)
  if (shape === undefined) return

  const sourceFps = item.sourceFps ?? useTimelineSettingsStore.getState().fps
  const sourceRate = toRate(sourceFps)
  const projectRate = toRate(useTimelineSettingsStore.getState().fps)
  const sourceSpan = currentSourceSpan(item)
  const average = averageSpeed(shape)
  const duration = Math.max(
    1,
    Math.round(
      (sourceSpan * sourceRate.den * projectRate.num) /
        (average * sourceRate.num * projectRate.den),
    ),
  )
  const factor = duration / item.durationInFrames
  const nextCurve = normalizeSpeedCurve(
    {
      keys: shape.keys.map((key) => ({
        frame: key.frame * factor,
        speed: key.speed,
        ...scaledEaseFields(key, factor, 1),
      })),
    },
    duration,
  )
  if (nextCurve === undefined) return

  rateStretchItemWithoutHistory(itemId, item.from, duration, average, { rippleOverlapOnly: true })

  const isNonConstant = constantSpeed(nextCurve) === undefined
  const store = useItemsStore.getState()
  for (const target of targets) {
    const stretched = store.itemById[target.id]
    if (stretched === undefined || stretched.type !== 'video') continue
    store._updateItem(target.id, {
      speedCurve: nextCurve,
      sourceEnd: curveSourceEnd(stretched, nextCurve, duration),
      sourceFrameOffset: undefined,
      ...(isNonConstant ? { embeddedAudioMuted: true } : {}),
    } as Partial<TimelineItem>)
  }
}
