import { parseLottieJsonObject as parseJson } from './lottie-json'

export interface LottieColorLayer {
  key: string
  color: string
  label: string
  named: boolean
}

type Rgb = [number, number, number]

interface ColorSlot {
  read: () => Rgb
  write: (rgb: Rgb) => void
  label: string
  named: boolean
}

interface AnimatedValue {
  a?: unknown
  k?: unknown
  sid?: unknown
}
interface LottieShapeItem {
  ty?: unknown
  nm?: unknown
  c?: AnimatedValue
  it?: unknown
}

function clamp01(n: number): number {
  return n < 0 ? 0 : n > 1 ? 1 : n
}

function channelToHex(c: number): string {
  return Math.round(clamp01(c) * 255)
    .toString(16)
    .padStart(2, '0')
}

function lottieRgbToHex(k: readonly number[]): string {
  return `#${channelToHex(k[0] ?? 0)}${channelToHex(k[1] ?? 0)}${channelToHex(k[2] ?? 0)}`
}

function isRgbArray(v: unknown): v is number[] {
  return Array.isArray(v) && v.length >= 3 && typeof v[0] === 'number'
}

function trimmedName(v: unknown): string {
  return typeof v === 'string' && v.trim() ? v.trim() : ''
}

const GENERATED_COLOR_NAME = /^(fill|stroke)(\s+\d+)?$/i

function isAuthorColorName(name: string): boolean {
  return name.length > 0 && !GENERATED_COLOR_NAME.test(name)
}

function slotsForShapeItem(item: LottieShapeItem, label: string, named: boolean): ColorSlot[] {
  if (item.ty === 'fl' || item.ty === 'st') {
    const c = item.c
    if (!c || typeof c !== 'object') return []
    if (typeof c.sid === 'string') return []
    if (c.a === 1) {
      const keyframes = c.k
      if (!Array.isArray(keyframes) || !isRgbArray((keyframes[0] as { s?: unknown })?.s)) return []
      return [
        {
          label,
          named,
          read: () => {
            const s = (keyframes[0] as { s: number[] }).s
            return [s[0]!, s[1]!, s[2]!]
          },
          write: (rgb) => {
            for (const kf of keyframes as Array<{ s?: unknown; e?: unknown }>) {
              if (isRgbArray(kf.s)) [kf.s[0], kf.s[1], kf.s[2]] = rgb
              if (isRgbArray(kf.e)) [kf.e[0], kf.e[1], kf.e[2]] = rgb
            }
          },
        },
      ]
    }
    if (!isRgbArray(c.k)) return []
    const k = c.k
    return [
      {
        label,
        named,
        read: () => [k[0]!, k[1]!, k[2]!],
        write: (rgb) => {
          ;[k[0], k[1], k[2]] = rgb
        },
      },
    ]
  }

  return []
}

function walkColorSlots(
  data: Record<string, unknown> | null,
  visit: (slot: ColorSlot, key: string) => void,
): void {
  const layers = data?.layers
  if (!Array.isArray(layers)) return

  let ordinal = 0
  const walkShapes = (shapes: unknown, layerName: string) => {
    if (!Array.isArray(shapes)) return
    for (const raw of shapes) {
      const item = raw as LottieShapeItem
      if (item?.ty === 'gr' && Array.isArray(item.it)) {
        walkShapes(item.it, layerName)
        continue
      }
      const kind = item?.ty === 'st' ? 'Stroke' : 'Fill'
      const shapeName = trimmedName(item?.nm)
      const label = shapeName || (layerName ? `${layerName} ${kind}` : kind)
      for (const slot of slotsForShapeItem(item, label, isAuthorColorName(shapeName))) {
        visit(slot, `c${ordinal}`)
        ordinal += 1
      }
    }
  }

  for (const raw of layers) {
    const layer = raw as { shapes?: unknown; nm?: unknown }
    if (!Array.isArray(layer?.shapes)) continue
    walkShapes(layer.shapes, trimmedName(layer.nm))
  }
}

interface SlotDef {
  p?: AnimatedValue
  nm?: unknown
}

function slotColorValue(p: AnimatedValue | undefined): Rgb | null {
  if (!p || typeof p !== 'object') return null
  if (p.a === 1) {
    const first = Array.isArray(p.k) ? (p.k[0] as { s?: unknown } | undefined) : undefined
    return isRgbArray(first?.s) ? [first!.s[0]!, first!.s[1]!, first!.s[2]!] : null
  }
  return isRgbArray(p.k) ? [p.k[0]!, p.k[1]!, p.k[2]!] : null
}

function slotColorLayers(data: Record<string, unknown>): LottieColorLayer[] {
  const slots = data.slots
  if (!slots || typeof slots !== 'object') return []
  const result: LottieColorLayer[] = []
  for (const [id, def] of Object.entries(slots as Record<string, SlotDef>)) {
    const rgb = slotColorValue(def?.p)
    if (!rgb) continue
    result.push({
      key: `s:${id}`,
      color: lottieRgbToHex(rgb),
      label: trimmedName(def?.nm) || id,
      named: true,
    })
  }
  return result
}

export function extractLottieColorLayers(json: unknown): LottieColorLayer[] {
  const data = parseJson(json)
  if (!data) return []
  const result: LottieColorLayer[] = slotColorLayers(data)
  walkColorSlots(data, (slot, key) => {
    result.push({ key, color: lottieRgbToHex(slot.read()), label: slot.label, named: slot.named })
  })
  return result
}

