import type { ItemKeyframes } from '@/types/keyframe'
import type { MaskMode } from '@/types/masks'
import type { ShapeItem } from '@/types/timeline'
import {
  applyAutoKeyframeOperations,
  removeKeyframesForProperty,
  updateItem,
  useItemsStore,
} from '@/features/editor/deps/timeline-store'
import {
  getAutoKeyframeOperation,
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
  type AutoKeyframeOperation,
} from '@/features/editor/deps/keyframes'
import { editInOneStep } from './edit-in-one-step'
import { isTrackMatteLayer } from './track-matte'

const MASK_ON: Partial<ShapeItem> = {
  isMask: true,
  blendMode: 'normal',
  maskType: 'clip',
  maskFeather: 0,
  maskOpacity: 100,
  maskInvert: false,
  maskMode: 'add',
  maskExpansion: 0,
  pathClosed: true,
  trackMatte: undefined,
}

const MASK_OFF: Partial<ShapeItem> = {
  isMask: false,
  blendMode: undefined,
  maskType: undefined,
  maskFeather: undefined,
  maskOpacity: undefined,
  maskInvert: undefined,
  maskMode: undefined,
  maskExpansion: undefined,
  pathClosed: undefined,
}

function shapeStyleRestoreForUnmask(shape: ShapeItem): Partial<ShapeItem> {
  const hasVisibleStyle = Boolean(shape.fillColor || shape.strokeColor)
  return {
    ...MASK_OFF,
    fillColor: hasVisibleStyle ? shape.fillColor : '#3b82f6',
    fillEnabled: hasVisibleStyle ? shape.fillEnabled : true,
    fillType: shape.fillType,
    gradientStartColor: shape.gradientStartColor,
    gradientEndColor: shape.gradientEndColor,
    gradientAngle: shape.gradientAngle,
    strokeColor: shape.strokeColor,
    strokeWidth: shape.strokeWidth,
    strokeEnabled: shape.strokeEnabled,
    strokeLineCap: shape.strokeLineCap,
    strokeLineJoin: shape.strokeLineJoin,
    strokeMiterLimit: shape.strokeMiterLimit,
    trimPathStart: shape.trimPathStart,
    trimPathEnd: shape.trimPathEnd,
    trimPathOffset: shape.trimPathOffset,
    taperStartWidth: shape.taperStartWidth,
    taperEndWidth: shape.taperEndWidth,
    taperStartLength: shape.taperStartLength,
    taperEndLength: shape.taperEndLength,
  }
}

/**
 * "Use as Mask": a new mask takes the mask defaults and drops its track matte, and layers that
 * used it as their matte lose theirs, since a mask cannot be one. A shape that stops being a
 * mask loses its mask fields and its `maskExpansion` lane, restoring its fill/stroke style fields
 * so Rust redraws it as a visible shape.
 */
export function setShapesAsMasks(shapes: readonly ShapeItem[], isMask: boolean): void {
  const ids = shapes.map((shape) => shape.id)
  const scopeItems = useItemsStore.getState().items
  editInOneStep('SET_IS_MASK', { ids, isMask }, () => {
    for (const shape of shapes) {
      updateItem(shape.id, isMask ? MASK_ON : shapeStyleRestoreForUnmask(shape))
      if (!isMask) removeKeyframesForProperty(shape.id, 'maskExpansion')
    }
    if (!isMask) return
    const masks = new Set(ids)
    for (const item of scopeItems) {
      if (isTrackMatteLayer(item) && item.trackMatte && masks.has(item.trackMatte.layerId)) {
        updateItem(item.id, { trackMatte: undefined })
      }
    }
  })
}

/** The mode every mask shares (absent reads as `add`), or `undefined` when they differ. */
export function getSharedMaskMode(masks: readonly ShapeItem[]): MaskMode | undefined {
  const modes = new Set(masks.map((mask) => mask.maskMode ?? 'add'))
  return modes.size === 1 ? [...modes][0] : undefined
}

export function setMaskMode(masks: readonly ShapeItem[], mode: MaskMode): void {
  editInOneStep('SET_MASK_MODE', { ids: masks.map((mask) => mask.id), mode }, () => {
    for (const mask of masks) updateItem(mask.id, { maskMode: mode })
  })
}

/** The expansion a mask shows at the playhead: its keyframed value when the lane has keys. */
export function getMaskExpansionAt(
  mask: ShapeItem,
  itemKeyframes: ItemKeyframes | null | undefined,
  currentFrame: number,
): number {
  return resolveKeyframedScalarValue(
    getPropertyKeyframes(itemKeyframes ?? undefined, 'maskExpansion'),
    currentFrame - mask.from,
    mask.maskExpansion ?? 0,
    { itemId: mask.id, property: 'maskExpansion', globalFrame: currentFrame },
  )
}

/**
 * Commit an expansion. A mask whose `maskExpansion` lane has keys (or with auto-key on) takes a
 * keyframe at the playhead; the others store the value.
 */
export function commitMaskExpansion(
  masks: readonly ShapeItem[],
  value: number,
  keyframesByItemId: ReadonlyMap<string, ItemKeyframes | null>,
  currentFrame: number,
): void {
  editInOneStep('SET_MASK_EXPANSION', { ids: masks.map((mask) => mask.id), value }, () => {
    const keyed: AutoKeyframeOperation[] = []
    for (const mask of masks) {
      const operation = getAutoKeyframeOperation(
        mask,
        keyframesByItemId.get(mask.id) ?? undefined,
        'maskExpansion',
        value,
        currentFrame,
      )
      if (operation) keyed.push(operation)
      else updateItem(mask.id, { maskExpansion: value })
    }
    if (keyed.length > 0) applyAutoKeyframeOperations(keyed)
  })
}
