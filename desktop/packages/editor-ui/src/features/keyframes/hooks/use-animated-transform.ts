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
import { resolveAnimatedTransform } from '../utils/animated-transform-resolver'
import { resolveAnimatedTextItem } from '../utils/animated-text-item'
import { applyMotionModifiers } from '../utils/motion-modifier-eval'
import { applyMotionAnimationLayers } from '../utils/motion-layer-eval'
import {
  useSessionEvaluatedItem,
  useSessionEvaluatedItems,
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
  const resolved = itemKeyframes
    ? resolveAnimatedTransform(baseResolved, itemKeyframes, relativeFrame, {
        globalFrame: animationFrame,
        canvas,
        getItem: (itemId) => itemsById.get(itemId),
        getKeyframes: (itemId) => keyframesByItemId.get(itemId),
      })
    : baseResolved
  const layered = applyMotionAnimationLayers(resolved, item.motionLayers, relativeFrame)
  const modulated = applyMotionModifiers(layered, item.motionModifiers, {
    frame: relativeFrame,
    fps: canvas.fps,
    frameWidth: canvas.width,
    frameHeight: canvas.height,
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
      return {
        x: sessionEvaluated.world.x,
        y: sessionEvaluated.world.y,
        width: sessionEvaluated.world.width,
        height: sessionEvaluated.world.height,
        anchorX: sessionEvaluated.world.anchorX,
        anchorY: sessionEvaluated.world.anchorY,
        rotation: sessionEvaluated.world.rotation,
        opacity: sessionEvaluated.world.opacity,
        cornerRadius: sessionEvaluated.world.cornerRadius,
      }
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

export function useAnimatedTransforms(
  items: TimelineItem[],
  projectSize: ProjectSize,
): Map<string, ResolvedTransform> {
  const allKeyframes = useKeyframesStore((s) => s.keyframes)
  const allItems = useItemsStore((s) => s.items)

  const animationFrame = useResolvedPlaybackFrame()
  const itemIds = useMemo(() => items.map((item) => item.id), [items])
  const sessionEvaluatedById = useSessionEvaluatedItems(itemIds, animationFrame)

  return useMemo(() => {
    const transforms = new Map<string, ResolvedTransform>()
    const canvas = { width: projectSize.width, height: projectSize.height, fps: 30 }
    const itemsById = new Map(allItems.map((candidate) => [candidate.id, candidate]))
    const keyframesByItemId = new Map(
      allKeyframes.map((candidate) => [candidate.itemId, candidate]),
    )

    for (const item of items) {
      const world = sessionEvaluatedById.get(item.id)?.world
      if (world) {
        transforms.set(item.id, {
          x: world.x,
          y: world.y,
          width: world.width,
          height: world.height,
          anchorX: world.anchorX,
          anchorY: world.anchorY,
          rotation: world.rotation,
          opacity: world.opacity,
          cornerRadius: world.cornerRadius,
        })
        continue
      }
      transforms.set(
        item.id,
        resolveTransformHierarchy(item, {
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
        }),
      )
    }

    return transforms
  }, [items, projectSize, allItems, allKeyframes, animationFrame, sessionEvaluatedById])
}
