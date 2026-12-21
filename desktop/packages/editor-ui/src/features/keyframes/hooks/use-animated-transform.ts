import { useMemo } from 'react'
import type { TimelineItem } from '@/types/timeline'
import type { ResolvedTransform } from '@/types/transform'
import {
  useItemsStore,
  useKeyframesStore,
} from '@/features/keyframes/deps/timeline'
import { useResolvedPlaybackFrame } from '@/shared/state/playback/use-resolved-playback-frame'
import {
  resolveTransform,
  getSourceDimensions,
  expandTextTransformToFitContent,
  hasCornerPin,
} from '@/features/keyframes/deps/composition-runtime-contract'
import { resolveLocalMotionTransform } from '../utils/animated-transform-resolver'
import { resolveAnimatedTextItem } from '../utils/animated-text-item'
import {
  useSessionEvaluatedItem,
} from '../utils/session-evaluation'
import { resolveTransformHierarchy } from '@/shared/utils/transform-parenting'
import type { CanvasSettings } from '@/types/transform'
import type { ItemKeyframes } from '@/types/keyframe'

interface AnimatedTransformResult {
  transform: ResolvedTransform
  hasKeyframes: boolean
  relativeFrame: number
}

interface ProjectSize {
  width: number
  height: number
}

function resolveLocalAnimatedTransform(params: {
  item: TimelineItem
  canvas: CanvasSettings
  animationFrame: number
  itemKeyframes?: ItemKeyframes
  itemsById: ReadonlyMap<string, TimelineItem>
  keyframesByItemId: ReadonlyMap<string, ItemKeyframes>
}): ResolvedTransform {
  const { item, canvas, animationFrame, itemKeyframes, itemsById, keyframesByItemId } = params
  const relativeFrame = animationFrame - item.from
  const baseResolved = resolveTransform(item, canvas, getSourceDimensions(item))
  const modulated = resolveLocalMotionTransform(item, baseResolved, itemKeyframes, relativeFrame, canvas, {
    globalFrame: animationFrame,
    canvas,
    getItem: (itemId) => itemsById.get(itemId),
    getKeyframes: (itemId) => keyframesByItemId.get(itemId),
  })
  if (item.type !== 'text' || hasCornerPin(item.cornerPin)) return modulated
  return expandTextTransformToFitContent(
    resolveAnimatedTextItem(item, itemKeyframes, relativeFrame, canvas),
    modulated,
  )
}

export function useAnimatedTransform(
  item: TimelineItem,
  projectSize: ProjectSize,
): AnimatedTransformResult {
  const allKeyframes = useKeyframesStore((s) => s.keyframes)
  const allItems = useItemsStore((s) => s.items)
  const itemKeyframes = useMemo(
    () => allKeyframes.find((k) => k.itemId === item.id),
    [allKeyframes, item.id],
  )

  const animationFrame = useResolvedPlaybackFrame()
  const sessionEvaluated = useSessionEvaluatedItem(item.id, animationFrame)

  const relativeFrame = animationFrame - item.from

  const transform = useMemo(() => {
    if (sessionEvaluated?.world) {
      // The evaluated world orientation includes inherited and cancelled reflections.
      return { ...sessionEvaluated.world }
    }
    const canvas = { width: projectSize.width, height: projectSize.height, fps: 30 }
    const itemsById = new Map(allItems.map((candidate) => [candidate.id, candidate]))
    const keyframesByItemId = new Map(
      allKeyframes.map((candidate) => [candidate.itemId, candidate]),
    )
    return resolveTransformHierarchy(item, {
      getItem: (itemId) => itemsById.get(itemId),
      resolveLocal: (candidate) =>
        resolveLocalAnimatedTransform({
          item: candidate,
          canvas,
          animationFrame,
          itemKeyframes: keyframesByItemId.get(candidate.id),
          itemsById,
          keyframesByItemId,
        }),
    })
  }, [allItems, allKeyframes, animationFrame, item, projectSize, sessionEvaluated])

  return {
    transform,
    hasKeyframes: !!itemKeyframes,
    relativeFrame,
  }
}

