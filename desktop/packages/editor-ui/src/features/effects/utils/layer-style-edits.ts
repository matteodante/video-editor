import {
  applyAutoKeyframeOperations,
  updateLayerStyle,
} from '@/features/effects/deps/timeline-contract'
import { getAutoKeyframeOperation } from '@/features/effects/deps/keyframes-contract'
import type { ItemKeyframes } from '@/types/keyframe'
import {
  LAYER_STYLE_KINDS,
  applyLayerStyleUpdate,
  buildLayerStyleAnimatableProperty,
  getLayerStyleNumber,
  type LayerStyle,
  type LayerStyleKind,
  type LayerStyleNumberParam,
} from '@/types/layer-style'
import type { TimelineItem } from '@/types/timeline'

/** The kinds the add menu offers: those the clip has no style of yet. */
export function getAbsentLayerStyleKinds(styles: readonly LayerStyle[]): LayerStyleKind[] {
  return LAYER_STYLE_KINDS.filter((kind) => !styles.some((style) => style.kind === kind))
}

/**
 * Commit a numeric style edit. A param whose lane has keys (or auto-key on) takes a keyframe at
 * the playhead, as effect params do; otherwise the stored value changes.
 */
export function commitLayerStyleNumber(
  item: TimelineItem,
  style: LayerStyle,
  param: LayerStyleNumberParam,
  value: number,
  itemKeyframes: ItemKeyframes | null | undefined,
  currentFrame: number,
): void {
  const stored = getLayerStyleNumber(applyLayerStyleUpdate(style, { [param]: value }), param)
  const operation = getAutoKeyframeOperation(
    item,
    itemKeyframes ?? undefined,
    buildLayerStyleAnimatableProperty(style.kind, style.id, param),
    stored,
    currentFrame,
  )
  if (operation) applyAutoKeyframeOperations([operation])
  else updateLayerStyle(item.id, style.id, { [param]: stored })
}
