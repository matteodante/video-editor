import type { LayerLayout3d } from '@editor/host-bridge'
import type { CoordinateParams, Point } from '../types/gizmo'
import type { ResolvedTransform } from '@/types/transform'
import { transformToScreenBounds } from './coordinate-transform'

type Outline = LayerLayout3d['outline']

/** A null, under the name the document gives it or the one the timeline does. */
export function isNullLayer(item: { type: string }): boolean {
  return item.type === 'null' || item.type === 'controller'
}

export function isPointInPolygon(point: Point, outline: Outline): boolean {
  let inside = false
  for (let i = 0, j = outline.length - 1; i < outline.length; j = i, i += 1) {
    const [xi, yi] = outline[i]!
    const [xj, yj] = outline[j]!
    if (yi > point.y !== yj > point.y && point.x < ((xj - xi) * (point.y - yi)) / (yj - yi) + xi) {
      inside = !inside
    }
  }
  return inside
}

/** The box around an outline in window pixels, for the marquee. */
function outlineRect(
  outline: Outline,
  origin: { left: number; top: number },
  scale: number,
) {
  if (outline.length === 0) return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }
  const xs = outline.map(([x]) => origin.left + x * scale)
  const ys = outline.map(([, y]) => origin.top + y * scale)
  const [left, top, right, bottom] = [
    Math.min(...xs),
    Math.min(...ys),
    Math.max(...xs),
    Math.max(...ys),
  ]
  return { left, top, right, bottom, width: right - left, height: bottom - top }
}

/**
 * Items come bottom track first, so the last one drawn takes the click. Between 3D layers the
 * camera decides instead: they keep their places in the list, filled from the farthest.
 */
export function orderByDepth<T extends { id: string }>(
  items: readonly T[],
  layouts: Readonly<Record<string, Pick<LayerLayout3d, 'depth'>>>,
): T[] {
  const byDepth = items
    .filter((item) => layouts[item.id])
    .toSorted((a, b) => layouts[b.id]!.depth - layouts[a.id]!.depth)
  let next = 0
  return items.map((item) => (layouts[item.id] ? byDepth[next++]! : item))
}

type Layouts3d = Readonly<Record<string, Pick<LayerLayout3d, 'depth' | 'outline'>>>

/** Every layer under a point of the canvas, the one drawn last at the end. */
export function layersAtPoint<T extends { id: string }>(
  items: readonly T[],
  point: Point,
  canvas: { width: number; height: number },
  transforms: ReadonlyMap<string, ResolvedTransform>,
  layouts: Layouts3d,
): T[] {
  return orderByDepth(items, layouts).filter((item) => {
    const outline = layouts[item.id]?.outline
    if (outline) return isPointInPolygon(point, outline)
    const flat = transforms.get(item.id)
    return (
      flat !== undefined &&
      Math.abs(point.x - canvas.width / 2 - flat.x) <= flat.width / 2 &&
      Math.abs(point.y - canvas.height / 2 - flat.y) <= flat.height / 2
    )
  })
}

/** The box of a layer in window pixels, empty for a layer that is not in the picture. */
export function layerWindowRect(
  id: string,
  coordParams: CoordinateParams,
  container: { left: number; top: number },
  transforms: ReadonlyMap<string, ResolvedTransform>,
  layouts: Layouts3d,
  scale: number,
) {
  const outline = layouts[id]?.outline
  const flat = transforms.get(id)
  if (outline || !flat) return outlineRect(outline ?? [], container, scale)
  const bounds = transformToScreenBounds(flat, coordParams)
  const [left, top] = [container.left + bounds.left, container.top + bounds.top]
  return {
    left,
    top,
    right: left + bounds.width,
    bottom: top + bounds.height,
    width: bounds.width,
    height: bounds.height,
  }
}
