import {
  BEZIER_HANDLE_KEYS,
  type BezierHandleKey,
  type BezierWarpState,
  type PuppetMeshPreview,
  type PuppetPinItem,
} from './puppet-types'

export const PUPPET_OVERLAY_PADDING = 48
export const PUPPET_PIN_HIT_RADIUS = 12
export const BEZIER_HANDLE_HIT_RADIUS = 10

export function projectToCanvas(
  point: [number, number],
  scale: number,
  padding = PUPPET_OVERLAY_PADDING,
): [number, number] {
  return [point[0] * scale + padding, point[1] * scale + padding]
}

export function canvasToProject(
  point: [number, number],
  scale: number,
  padding = PUPPET_OVERLAY_PADDING,
): [number, number] {
  const safeScale = scale > 1e-6 ? scale : 1
  return [(point[0] - padding) / safeScale, (point[1] - padding) / safeScale]
}

export function normalizedToProject(
  uv: [number, number],
  projectSize: { width: number; height: number },
): [number, number] {
  return [uv[0] * projectSize.width, uv[1] * projectSize.height]
}

export function projectToNormalized(
  pt: [number, number],
  projectSize: { width: number; height: number },
): [number, number] {
  const w = Math.max(1, projectSize.width)
  const h = Math.max(1, projectSize.height)
  return [pt[0] / w, pt[1] / h]
}

export function hitTestPuppetPin(
  canvasX: number,
  canvasY: number,
  pins: readonly PuppetPinItem[],
  scale: number,
  padding = PUPPET_OVERLAY_PADDING,
  hitRadius = PUPPET_PIN_HIT_RADIUS,
): string | null {
  let bestId: string | null = null
  let bestDistSq = hitRadius * hitRadius
  for (let i = pins.length - 1; i >= 0; i -= 1) {
    const pin = pins[i]
    if (!pin) continue
    const displayPos = pin.kind === 'position' ? pin.targetPos : pin.restPos
    const [cx, cy] = projectToCanvas(displayPos, scale, padding)
    const dx = canvasX - cx
    const dy = canvasY - cy
    const d2 = dx * dx + dy * dy
    if (d2 <= bestDistSq) {
      bestDistSq = d2
      bestId = pin.id
    }
  }
  return bestId
}

export function hitTestBezierHandle(
  canvasX: number,
  canvasY: number,
  bezier: BezierWarpState,
  projectSize: { width: number; height: number },
  scale: number,
  padding = PUPPET_OVERLAY_PADDING,
  hitRadius = BEZIER_HANDLE_HIT_RADIUS,
): BezierHandleKey | null {
  let bestKey: BezierHandleKey | null = null
  let bestDistSq = hitRadius * hitRadius
  for (const key of BEZIER_HANDLE_KEYS) {
    const uv = bezier[key]
    const proj = normalizedToProject(uv, projectSize)
    const [cx, cy] = projectToCanvas(proj, scale, padding)
    const dx = canvasX - cx
    const dy = canvasY - cy
    const d2 = dx * dx + dy * dy
    if (d2 <= bestDistSq) {
      bestDistSq = d2
      bestKey = key
    }
  }
  return bestKey
}

/** Extracts deduplicated undirected wireframe edges `[a, b]` from a triangle mesh preview. */
export function extractWireframeEdges(mesh: PuppetMeshPreview): [number, number][] {
  const seen = new Set<string>()
  const edges: [number, number][] = []
  for (const tri of mesh.triangles) {
    const pairs: [number, number][] = [
      [tri[0], tri[1]],
      [tri[1], tri[2]],
      [tri[2], tri[0]],
    ]
    for (const [u, v] of pairs) {
      const a = Math.min(u, v)
      const b = Math.max(u, v)
      const key = `${a}:${b}`
      if (!seen.has(key)) {
        seen.add(key)
        edges.push([a, b])
      }
    }
  }
  return edges
}
