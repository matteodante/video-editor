import { storeTypedValue, updateLayerStyle } from '@/features/effects/deps/timeline-contract'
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

/** Commits a numeric style edit: a key under the playhead, or the stored value. */
export function commitLayerStyleNumber(
  item: TimelineItem,
  style: LayerStyle,
  param: LayerStyleNumberParam,
  value: number,
): void {
  const stored = getLayerStyleNumber(applyLayerStyleUpdate(style, { [param]: value }), param)
  const property = buildLayerStyleAnimatableProperty(style.kind, style.id, param)
  storeTypedValue([item.id], property, stored, () =>
    updateLayerStyle(item.id, style.id, { [param]: stored }),
  )
}
