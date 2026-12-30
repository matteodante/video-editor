import { useMemo } from 'react'
import { useResolvedPlaybackFrame } from '@/shared/state/playback/use-resolved-playback-frame'
import { resolveMediaCropFitMode } from '@/shared/utils/media-crop'
import type { ItemKeyframes } from '@/types/keyframe'
import type { ResolvedTransform } from '@/types/transform'
import type { TimelineItem, TimelineItemCornerPin } from '@/types/timeline'
import {
  getSourceDimensions,
  resolveCornerPinForSize,
  resolveCornerPinTargetRect,
  resolveItemTransformAtFrame,
  withCornerPinReferenceSize,
} from '../deps/composition-runtime'
import { resolveAnimatedCrop, useSessionEvaluatedItem } from '../deps/keyframes'
import { useItemsStore, useKeyframesStore, useTimelineSettingsStore } from '../deps/timeline-store'
import { useGizmoStore, type ItemPreview } from '../stores/gizmo-store'

const CROP_PROPERTIES = ['cropLeft', 'cropRight', 'cropTop', 'cropBottom', 'cropSoftness'] as const
const ZERO: TimelineItemCornerPin = {
  topLeft: [0, 0], topRight: [0, 0], bottomRight: [0, 0], bottomLeft: [0, 0],
}

// Both editors work in the visible frame's media pixels, before Turn in pin_layer.
export function useCornerPinGeometry(item: TimelineItem, canvas: { width: number; height: number }) {
  const frame = useResolvedPlaybackFrame()
  const fps = useTimelineSettingsStore(s => s.fps)
  const items = useItemsStore(s => s.itemById)
  const keys = useKeyframesStore(s => s.keyframesByItemId)
  const evaluated = useSessionEvaluatedItem(item.id, frame, CROP_PROPERTIES)
  const preview = useGizmoStore(s => s.preview)
  const { width, height } = canvas

  return useMemo(() => {
    const transform = evaluated?.world && !preview?.[item.id]?.transform
      ? evaluated.world
      : resolveItemTransformAtFrame(item, {
          canvas: { width, height, fps }, frame, keyframes: keys[item.id],
          getItem: id => items[id],
          getKeyframes: id => keys[id],
          getPreviewTransform: id => preview?.[id]?.transform,
        })
    return cornerPinGeometry(item, frame, transform, keys[item.id], preview?.[item.id])
  }, [evaluated, fps, frame, height, item, items, keys, preview, width])
}

export function cornerPinGeometry(
  item: TimelineItem,
  frame: number,
  transform: ResolvedTransform,
  keys?: ItemKeyframes,
  preview?: ItemPreview,
) {
  const source = getSourceDimensions(item)
  const properties = preview?.properties
  const target = resolveCornerPinTargetRect(transform.width, transform.height, source && {
    sourceWidth: source.width,
    sourceHeight: source.height,
    fitMode: resolveMediaCropFitMode(item, preview?.transform?.aspectRatioLocked),
    crop: properties && 'crop' in properties ? properties.crop
      : resolveAnimatedCrop(item.crop, keys, frame - item.from, source, frame),
  })
  const pin = withCornerPinReferenceSize(
    resolveCornerPinForSize(item.cornerPin, target.width, target.height) ?? ZERO,
    target.width, target.height,
  )
  return { frame, transform, target, pin }
}
