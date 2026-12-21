import type { ItemKeyframes } from '@/types/keyframe'
import type { ResolvedTransform } from '@/types/transform'

// Keep in sync with graph::anchor_explicit. Motion layers are evaluated later.
export function hasAnimatedTransformAxis(
  keys: ItemKeyframes | undefined,
  axis: 'anchorX' | 'anchorY' | 'width' | 'height',
) {
  const vector = axis === 'width' || axis === 'height' ? 'scale' : 'anchor'
  const controls = (target: string) => target === axis || target === vector
  return Boolean(
    keys?.properties.some((lane) => lane.property === axis && lane.keyframes.length) ||
    keys?.vectorProperties?.some((lane) => lane.property === vector && lane.keyframes.length) ||
    keys?.propertyLinks?.some((link) => link.enabled && controls(link.targetProperty)) ||
    keys?.expressions?.some((expression) => expression.enabled && controls(expression.targetProperty)),
  )
}

// Mirror ResolvedTransform::rescale_anchor for the UI fallback and its inverse.
// Going from a displayed size to an editable size uses the same operation with
// the sizes reversed. The pivot stays fixed in canvas coordinates either way.
export function rescaleTransformAnchor(
  base: ResolvedTransform,
  next: ResolvedTransform,
  keys?: ItemKeyframes,
): ResolvedTransform {
  if (base.width === next.width && base.height === next.height) return next
  const result = { ...next }
  for (const [size, anchor, position] of [
    ['width', 'anchorX', 'x'],
    ['height', 'anchorY', 'y'],
  ] as const) {
    if (base[size] === next[size] || Math.abs(base[size]) <= 1e-9 || hasAnimatedTransformAxis(keys, anchor)) continue
    const offset = base[anchor] - base[size] / 2
    result[anchor] = offset === 0 ? next[size] / 2 : base[anchor] * (next[size] / base[size])
    result[position] += offset - (result[anchor] - next[size] / 2)
  }
  return result
}
