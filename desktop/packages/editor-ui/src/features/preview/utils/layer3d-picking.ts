import type { LayerLayout3d } from '@editor/host-bridge'
import type { CoordinateParams, Point } from '../types/gizmo'
import type { ResolvedTransform } from '@/types/transform'
import { transformToScreenBounds } from './coordinate-transform'

type Outline = LayerLayout3d['outline']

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

type Layout3d = Pick<LayerLayout3d, 'bin' | 'nearness' | 'outline'>
type Layouts3d = Readonly<Record<string, Layout3d>>

function nearnessAt({ nearness: [a, b, c], outline }: Layout3d, point: Point | undefined): number {
  const count = outline.length || 1
  const x = point?.x ?? outline.reduce((sum, corner) => sum + corner[0], 0) / count
  const y = point?.y ?? outline.reduce((sum, corner) => sum + corner[1], 0) / count
  return a * x + b * y + c
}

/**
 * Items come bottom track first, so the last one drawn takes the click. Between 3D layers of one
 * bin the camera decides instead: they keep their places in the list, filled from the farthest at
 * `point`, or at their middle without one.
 */
export function orderByDepth<T extends { id: string }>(
  items: readonly T[],
  layouts: Layouts3d,
  point?: Point,
): T[] {
  const bins = new Map<number, { item: T; near: number }[]>()
  const taken = new Map<number, number>()
  for (const item of items) {
    const layout = layouts[item.id]
    if (!layout) continue
    const bin = bins.get(layout.bin) ?? []
    bin.push({ item, near: nearnessAt(layout, point) })
    bins.set(layout.bin, bin)
  }
  // At the same distance the later track stays in front, as in the picture.
  for (const bin of bins.values()) bin.sort((a, b) => a.near - b.near)
  return items.map((item) => {
    const layout = layouts[item.id]
    if (!layout) return item
    const next = taken.get(layout.bin) ?? 0
    taken.set(layout.bin, next + 1)
    return bins.get(layout.bin)![next]!.item
  })
}

/** Turns the point back around the layer's anchor and looks for it in the unturned box. */
function isPointInFlatLayer(
  point: Point,
  canvas: { width: number; height: number },
  flat: ResolvedTransform,
): boolean {
  const left = canvas.width / 2 + flat.x - flat.width / 2
  const top = canvas.height / 2 + flat.y - flat.height / 2
  const angle = (-flat.rotation * Math.PI) / 180
  const [dx, dy] = [point.x - left - flat.anchorX, point.y - top - flat.anchorY]
  const x = flat.anchorX + dx * Math.cos(angle) - dy * Math.sin(angle)
  const y = flat.anchorY + dx * Math.sin(angle) + dy * Math.cos(angle)
  return x >= 0 && x <= flat.width && y >= 0 && y <= flat.height
}

/** Every layer under a point of the canvas, the one drawn last at the end. */
export function layersAtPoint<T extends { id: string }>(
  items: readonly T[],
  point: Point,
  canvas: { width: number; height: number },
  transforms: ReadonlyMap<string, ResolvedTransform>,
  layouts: Layouts3d,
): T[] {
  return orderByDepth(items, layouts, point).filter((item) => {
    const outline = layouts[item.id]?.outline
    if (outline) return isPointInPolygon(point, outline)
    const flat = transforms.get(item.id)
    return flat !== undefined && isPointInFlatLayer(point, canvas, flat)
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
