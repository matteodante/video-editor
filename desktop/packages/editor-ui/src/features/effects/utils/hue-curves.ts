import type { EffectDataTexturePayload } from '@/infrastructure/gpu-effects/types'

export type HueCurveKind = 'hueVsSat' | 'hueVsHue' | 'hueVsLuma' | 'lumaVsSat' | 'satVsSat'

export const HUE_CURVE_KINDS: readonly HueCurveKind[] = [
  'hueVsSat',
  'hueVsHue',
  'hueVsLuma',
  'lumaVsSat',
  'satVsSat',
]

export const HUE_CURVES_LUT_WIDTH = 256
export const HUE_CURVES_LUT_HEIGHT = 2
export const HUE_CURVES_MAX_POINTS = 24
export const HUE_CURVES_MIN_GAP = 0.015

export interface HueCurvePoint {
  x: number
  y: number
}

export function isPeriodicHueCurve(kind: HueCurveKind): boolean {
  return kind === 'hueVsSat' || kind === 'hueVsHue' || kind === 'hueVsLuma'
}

export function getHueCurvePointsParamKey(kind: HueCurveKind): string {
  return `${kind}Points`
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value))
}

function wrap01(value: number): number {
  if (value >= 0 && value < 1 - 1e-6) return value
  const mod = ((value % 1) + 1) % 1
  return mod >= 1 - 1e-6 ? 0 : mod
}

export function sanitizeHueCurvePoints(
  points: readonly HueCurvePoint[],
  periodic: boolean,
): HueCurvePoint[] {
  const cleaned = points
    .filter((pt) => Number.isFinite(pt.x) && Number.isFinite(pt.y))
    .map((pt) => ({
      x: periodic ? wrap01(pt.x) : clamp(pt.x, 0, 1),
      y: clamp(pt.y, 0, 1),
    }))
    .sort((a, b) => a.x - b.x)
    .slice(0, HUE_CURVES_MAX_POINTS)

  const result: HueCurvePoint[] = []
  for (const pt of cleaned) {
    const prev = result[result.length - 1]
    if (prev && Math.abs(pt.x - prev.x) < HUE_CURVES_MIN_GAP) {
      continue
    }
    result.push(pt)
  }
  if (periodic && result.length >= 2) {
    const first = result[0]!
    const last = result[result.length - 1]!
    if (first.x + 1 - last.x < HUE_CURVES_MIN_GAP) {
      result.pop()
    }
  }
  return result
}

export function parseHueCurvePoints(raw: unknown, periodic: boolean): HueCurvePoint[] {
  if (typeof raw !== 'string' || raw.trim().length === 0) return []
  try {
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    const pts: HueCurvePoint[] = []
    for (const item of parsed) {
      if (
        Array.isArray(item) &&
        item.length >= 2 &&
        typeof item[0] === 'number' &&
        typeof item[1] === 'number'
      ) {
        pts.push({ x: item[0], y: item[1] })
      }
    }
    return sanitizeHueCurvePoints(pts, periodic)
  } catch {
    return []
  }
}

export function serializeHueCurvePoints(
  points: readonly HueCurvePoint[],
  periodic: boolean,
): string {
  const sanitized = sanitizeHueCurvePoints(points, periodic)
  if (sanitized.length === 0) return ''
  return JSON.stringify(
    sanitized.map((pt) => [Math.round(pt.x * 10000) / 10000, Math.round(pt.y * 10000) / 10000]),
  )
}

export function isHueCurveNeutral(points: readonly HueCurvePoint[]): boolean {
  return points.length === 0 || points.every((pt) => Math.abs(pt.y - 0.5) < 1e-4)
}

export function evaluatePeriodicHueCurve(rawPoints: readonly HueCurvePoint[], h: number): number {
  const pts = sanitizeHueCurvePoints(rawPoints, true)
  const n = pts.length
  if (n === 0) return 0.5
  if (n === 1) return clamp(pts[0]!.y, 0, 1)

  const dx = new Array<number>(n)
  const slopes = new Array<number>(n)
  for (let i = 0; i < n; i += 1) {
    const next = (i + 1) % n
    const width = Math.max(next > i ? pts[next]!.x - pts[i]!.x : pts[0]!.x + 1 - pts[i]!.x, 1e-6)
    dx[i] = width
    slopes[i] = (pts[next]!.y - pts[i]!.y) / width
  }

  const tangents = new Array<number>(n)
  for (let i = 0; i < n; i += 1) {
    const prev = slopes[(i + n - 1) % n]!
    const next = slopes[i]!
    tangents[i] = prev * next <= 0 ? 0 : 0.5 * (prev + next)
  }

  for (let i = 0; i < n; i += 1) {
    const next = (i + 1) % n
    const s = slopes[i]!
    if (Math.abs(s) < 1e-9) {
      tangents[i] = 0
      tangents[next] = 0
      continue
    }
    const a = tangents[i]! / s
    const b = tangents[next]! / s
    const mag2 = a * a + b * b
    if (mag2 > 9) {
      const scale = 3 / Math.sqrt(mag2)
      tangents[i] = scale * a * s
      tangents[next] = scale * b * s
    }
  }

  const wrapped = wrap01(h)
  let seg = n - 1
  let dist = 0
  if (wrapped < pts[0]!.x || wrapped >= pts[n - 1]!.x) {
    seg = n - 1
    dist = wrapped < pts[0]!.x ? wrapped + 1 - pts[n - 1]!.x : wrapped - pts[n - 1]!.x
  } else {
    seg = 0
    for (let i = 0; i < n - 1; i += 1) {
      if (wrapped >= pts[i]!.x && wrapped <= pts[i + 1]!.x) {
        seg = i
        break
      }
    }
    dist = wrapped - pts[seg]!.x
  }

  const next = (seg + 1) % n
  const width = dx[seg]!
  const t = clamp(dist / width, 0, 1)
  const t2 = t * t
  const t3 = t2 * t
  const h00 = 2 * t3 - 3 * t2 + 1
  const h10 = t3 - 2 * t2 + t
  const h01 = -2 * t3 + 3 * t2
  const h11 = t3 - t2
  const y =
    h00 * pts[seg]!.y +
    h10 * width * tangents[seg]! +
    h01 * pts[next]!.y +
    h11 * width * tangents[next]!
  return clamp(y, 0, 1)
}

export function evaluateClampedVectorCurve(rawPoints: readonly HueCurvePoint[], x: number): number {
  const pts = sanitizeHueCurvePoints(rawPoints, false)
  if (pts.length === 0) return 0.5
  if (pts.length === 1) return clamp(pts[0]!.y, 0, 1)

  if (pts[0]!.x > 1e-4) {
    pts.unshift({ x: 0, y: pts[0]!.y })
  } else {
    pts[0] = { x: 0, y: pts[0]!.y }
  }
  const last = pts[pts.length - 1]!
  if (last.x < 1 - 1e-4) {
    pts.push({ x: 1, y: last.y })
  } else {
    pts[pts.length - 1] = { x: 1, y: last.y }
  }

  const input = clamp(x, 0, 1)
  const n = pts.length
  const segCount = n - 1
  const slopes = new Array<number>(segCount)
  for (let i = 0; i < segCount; i += 1) {
    const w = Math.max(pts[i + 1]!.x - pts[i]!.x, 1e-6)
    slopes[i] = (pts[i + 1]!.y - pts[i]!.y) / w
  }
  const tangents = new Array<number>(n)
  tangents[0] = slopes[0]!
  tangents[n - 1] = slopes[segCount - 1]!
  for (let i = 1; i < n - 1; i += 1) {
    const prev = slopes[i - 1]!
    const next = slopes[i]!
    tangents[i] = prev * next <= 0 ? 0 : 0.5 * (prev + next)
  }
  for (let i = 0; i < segCount; i += 1) {
    const s = slopes[i]!
    if (Math.abs(s) < 1e-9) {
      tangents[i] = 0
      tangents[i + 1] = 0
      continue
    }
    const a = tangents[i]! / s
    const b = tangents[i + 1]! / s
    const mag2 = a * a + b * b
    if (mag2 > 9) {
      const scale = 3 / Math.sqrt(mag2)
      tangents[i] = scale * a * s
      tangents[i + 1] = scale * b * s
    }
  }

  let seg = segCount - 1
  for (let i = 0; i < segCount; i += 1) {
    if (input >= pts[i]!.x && input <= pts[i + 1]!.x) {
      seg = i
      break
    }
  }
  const left = pts[seg]!
  const right = pts[seg + 1]!
  const width = Math.max(right.x - left.x, 1e-6)
  const t = clamp((input - left.x) / width, 0, 1)
  const t2 = t * t
  const t3 = t2 * t
  const h00 = 2 * t3 - 3 * t2 + 1
  const h10 = t3 - 2 * t2 + t
  const h01 = -2 * t3 + 3 * t2
  const h11 = t3 - t2
  const y =
    h00 * left.y + h10 * width * tangents[seg]! + h01 * right.y + h11 * width * tangents[seg + 1]!
  return clamp(y, 0, 1)
}

export function evaluateHueCurve(
  kind: HueCurveKind,
  points: readonly HueCurvePoint[],
  x: number,
): number {
  return isPeriodicHueCurve(kind)
    ? evaluatePeriodicHueCurve(points, x)
    : evaluateClampedVectorCurve(points, x)
}

export function readAllHueCurves(
  params: Record<string, number | boolean | string>,
): Record<HueCurveKind, HueCurvePoint[]> {
  return {
    hueVsSat: parseHueCurvePoints(params.hueVsSatPoints, true),
    hueVsHue: parseHueCurvePoints(params.hueVsHuePoints, true),
    hueVsLuma: parseHueCurvePoints(params.hueVsLumaPoints, true),
    lumaVsSat: parseHueCurvePoints(params.lumaVsSatPoints, false),
    satVsSat: parseHueCurvePoints(params.satVsSatPoints, false),
  }
}

export function getHueCurvesLutKey(params: Record<string, number | boolean | string>): string {
  return HUE_CURVE_KINDS.map((kind) => {
    const raw = params[getHueCurvePointsParamKey(kind)]
    return `${kind}:${typeof raw === 'string' ? raw : ''}`
  }).join('|')
}

export function buildHueCurvesLutData(
  params: Record<string, number | boolean | string>,
): EffectDataTexturePayload {
  const curves = readAllHueCurves(params)
  const data = new Uint8Array(HUE_CURVES_LUT_WIDTH * HUE_CURVES_LUT_HEIGHT * 4)
  for (let i = 0; i < HUE_CURVES_LUT_WIDTH; i += 1) {
    const h = i / HUE_CURVES_LUT_WIDTH
    const off0 = i * 4
    data[off0] = Math.round(evaluatePeriodicHueCurve(curves.hueVsSat, h) * 255)
    data[off0 + 1] = Math.round(evaluatePeriodicHueCurve(curves.hueVsHue, h) * 255)
    data[off0 + 2] = Math.round(evaluatePeriodicHueCurve(curves.hueVsLuma, h) * 255)
    data[off0 + 3] = 255

    const x = i / (HUE_CURVES_LUT_WIDTH - 1)
    const off1 = (HUE_CURVES_LUT_WIDTH + i) * 4
    data[off1] = Math.round(evaluateClampedVectorCurve(curves.lumaVsSat, x) * 255)
    data[off1 + 1] = Math.round(evaluateClampedVectorCurve(curves.satVsSat, x) * 255)
    data[off1 + 2] = 128
    data[off1 + 3] = 255
  }
  return {
    width: HUE_CURVES_LUT_WIDTH,
    height: HUE_CURVES_LUT_HEIGHT,
    depth: 1,
    data,
  }
}

export function rgbToHueLumaSat(r: number, g: number, b: number): {
  hue: number
  luma: number
  sat: number
} {
  const cr = Math.max(0, r)
  const cg = Math.max(0, g)
  const cb = Math.max(0, b)
  const maxC = Math.max(cr, cg, cb)
  const minC = Math.min(cr, cg, cb)
  const d = maxC - minC
  let h = 0
  if (d > 1e-6) {
    if (maxC === cr) {
      h = (cg - cb) / d + (cg < cb ? 6 : 0)
    } else if (maxC === cg) {
      h = (cb - cr) / d + 2
    } else {
      h = (cr - cg) / d + 4
    }
    h = wrap01(h / 6)
  }
  const sat = maxC > 1e-6 ? clamp(d / maxC, 0, 1) : 0
  const luma = clamp(0.2126 * cr + 0.7152 * cg + 0.0722 * cb, 0, 1)
  return { hue: h, luma, sat }
}
