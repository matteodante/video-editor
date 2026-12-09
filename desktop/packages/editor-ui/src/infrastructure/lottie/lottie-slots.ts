import { parseLottieJsonObject as parseJson } from './lottie-json'

export type LottieSlotValue = number | [number, number]

interface LottieSlotBase {
  id: string
  label: string
}
export interface LottieScalarSlot extends LottieSlotBase {
  type: 'scalar'
  value: number
}
export interface LottieVectorSlot extends LottieSlotBase {
  type: 'vector'
  value: [number, number]
}
export type LottieValueSlot = LottieScalarSlot | LottieVectorSlot

interface SlotProp {
  a?: unknown
  k?: unknown
}
interface SlotDef {
  p?: SlotProp
  nm?: unknown
}

function isVec2(v: unknown): v is [number, number] {
  return Array.isArray(v) && v.length === 2 && typeof v[0] === 'number' && typeof v[1] === 'number'
}

function slotStaticValue(p: SlotProp | undefined): unknown {
  if (!p || typeof p !== 'object') return undefined
  if (p.a === 1) {
    const first = Array.isArray(p.k) ? (p.k[0] as { s?: unknown } | undefined) : undefined
    return first?.s
  }
  return p.k
}

function trimmedName(v: unknown): string {
  return typeof v === 'string' && v.trim() ? v.trim() : ''
}

export function extractLottieValueSlots(json: unknown): LottieValueSlot[] {
  const data = parseJson(json)
  const slots = data?.slots
  if (!slots || typeof slots !== 'object') return []

  const result: LottieValueSlot[] = []
  for (const [id, def] of Object.entries(slots as Record<string, SlotDef>)) {
    const value = slotStaticValue(def?.p)
    const label = trimmedName(def?.nm) || id
    if (typeof value === 'number') {
      result.push({ id, type: 'scalar', label, value })
    } else if (isVec2(value)) {
      result.push({ id, type: 'vector', label, value: [value[0], value[1]] })
    }
  }
  return result
}
