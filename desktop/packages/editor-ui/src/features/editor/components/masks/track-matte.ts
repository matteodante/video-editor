import type { TrackMatteMode } from '@/types/masks'
import type {
  CompositionItem,
  ImageItem,
  LottieItem,
  ShapeItem,
  SubtitleSegmentItem,
  TextItem,
  TimelineItem,
  VideoItem,
} from '@/types/timeline'
import {
  NO_LAYER_VALUE,
  getLayerPickerOptions,
  toLayerSelectValue,
} from '@/features/editor/deps/effects-contract'
import { updateItem } from '@/features/editor/deps/timeline-store'
import { editInOneStep } from './edit-in-one-step'

export type TrackMatteLayer =
  | VideoItem
  | ImageItem
  | TextItem
  | ShapeItem
  | CompositionItem
  | LottieItem
  | SubtitleSegmentItem

const TRACK_MATTE_LAYER_TYPES: ReadonlySet<TimelineItem['type']> = new Set([
  'video',
  'image',
  'text',
  'shape',
  'composition',
  'lottie',
  'subtitle',
])

/** A visual layer that is not a mask: what can take a track matte, and what can be one. */
export function isTrackMatteLayer(item: TimelineItem): item is TrackMatteLayer {
  return TRACK_MATTE_LAYER_TYPES.has(item.type) && !(item.type === 'shape' && item.isMask === true)
}

/** Whether following `layer`'s matte, its matte's matte, and so on reaches one of `targetIds`. */
function isMattedByTarget(
  layer: TrackMatteLayer,
  byId: ReadonlyMap<string, TimelineItem>,
  targetIds: ReadonlySet<string>,
): boolean {
  const seen = new Set<string>()
  let next = layer.trackMatte?.layerId
  while (next !== undefined && !seen.has(next)) {
    if (targetIds.has(next)) return true
    seen.add(next)
    const item = byId.get(next)
    next = item && isTrackMatteLayer(item) ? item.trackMatte?.layerId : undefined
  }
  return false
}

/**
 * The layers of `scopeItems` (the open timeline or composition) the `targets` can take as a matte:
 * visual non-mask layers other than the targets, leaving out any layer whose own matte chain
 * leads back to a target, which would make a loop.
 */
export function getTrackMatteLayerOptions(
  scopeItems: readonly TimelineItem[],
  targets: readonly TrackMatteLayer[],
) {
  const targetIds = new Set(targets.map((target) => target.id))
  const byId = new Map(scopeItems.map((item) => [item.id, item]))
  return getLayerPickerOptions(
    scopeItems,
    [...targetIds],
    (item) => isTrackMatteLayer(item) && !isMattedByTarget(item, byId, targetIds),
  )
}

type LayerOptions = ReturnType<typeof getTrackMatteLayerOptions>

/** The matte layer select value every target shares (`NO_LAYER_VALUE` for none), or `undefined`. */
export function getSharedTrackMatteLayer(
  targets: readonly TrackMatteLayer[],
  options: LayerOptions,
): string | undefined {
  const values = new Set(targets.map((target) => toLayerSelectValue(target.trackMatte?.layerId, options)))
  return values.size === 1 ? [...values][0] : undefined
}

/** The targets whose matte names a layer the picker still offers. */
export function getMattedTargets(
  targets: readonly TrackMatteLayer[],
  options: LayerOptions,
): TrackMatteLayer[] {
  return targets.filter(
    (target) => toLayerSelectValue(target.trackMatte?.layerId, options) !== NO_LAYER_VALUE,
  )
}

/** The mode every matted target shares, or `undefined` when they differ. */
export function getSharedTrackMatteMode(matted: readonly TrackMatteLayer[]): TrackMatteMode | undefined {
  const modes = new Set(matted.map((target) => target.trackMatte?.mode))
  const [only] = modes
  return modes.size === 1 ? only : undefined
}

/** Point the targets' matte at `layerId`, keeping each one's mode (`alpha` when new); `null` removes it. */
export function setTrackMatteLayer(targets: readonly TrackMatteLayer[], layerId: string | null): void {
  editInOneStep('SET_TRACK_MATTE', { ids: targets.map((target) => target.id), layerId }, () => {
    for (const target of targets) {
      updateItem(target.id, {
        trackMatte: layerId ? { layerId, mode: target.trackMatte?.mode ?? 'alpha' } : undefined,
      })
    }
  })
}

export function setTrackMatteMode(matted: readonly TrackMatteLayer[], mode: TrackMatteMode): void {
  editInOneStep('SET_TRACK_MATTE_MODE', { ids: matted.map((target) => target.id), mode }, () => {
    for (const target of matted) {
      if (target.trackMatte) updateItem(target.id, { trackMatte: { ...target.trackMatte, mode } })
    }
  })
}
