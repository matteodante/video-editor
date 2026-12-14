import { parseLottieJsonObject as parseJson } from './lottie-json'

export interface LottieTextLayer {
  key: string
  text: string
  label: string
}

interface TextDocument {
  t?: unknown
}
interface LottieTextData {
  d?: { k?: Array<{ s?: TextDocument }>; sid?: unknown }
}
interface LottieLayer {
  ty?: unknown
  nm?: unknown
  t?: LottieTextData
}
interface SlotDef {
  p?: { a?: unknown; k?: unknown; p?: { t?: unknown } }
  nm?: unknown
}

function firstTextString(layer: LottieLayer): string | null {
  const keyframes = layer.t?.d?.k
  if (!Array.isArray(keyframes)) return null
  for (const kf of keyframes) {
    if (typeof kf?.s?.t === 'string') return kf.s.t
  }
  return null
}

function slotTextDocument(k: unknown): TextDocument | undefined {
  if (!Array.isArray(k)) return undefined
  return (k[0] as { s?: TextDocument } | undefined)?.s
}

function boundTextLayers(data: Record<string, unknown>, slotId: string): LottieLayer[] {
  const layers = data.layers
  if (!Array.isArray(layers)) return []
  return (layers as LottieLayer[]).filter((l) => l?.ty === 5 && l.t?.d?.sid === slotId)
}

function readSlotText(data: Record<string, unknown>, slotId: string): string | undefined {
  const p = (data.slots as Record<string, SlotDef> | undefined)?.[slotId]?.p
  const slotText = slotTextDocument(p?.k)?.t
  if (typeof slotText === 'string') return slotText
  if (typeof p?.p?.t === 'string') return p.p.t
  for (const layer of boundTextLayers(data, slotId)) {
    const layerText = slotTextDocument(layer.t?.d?.k)?.t
    if (typeof layerText === 'string') return layerText
  }
  return undefined
}

function slotTextLayers(data: Record<string, unknown>): LottieTextLayer[] {
  const slots = data.slots
  if (!slots || typeof slots !== 'object') return []
  const result: LottieTextLayer[] = []
  for (const [id, def] of Object.entries(slots as Record<string, SlotDef>)) {
    const text = readSlotText(data, id)
    if (typeof text !== 'string') continue
    const name = typeof def?.nm === 'string' && def.nm.trim() ? def.nm.trim() : ''
    result.push({ key: `s:${id}`, text, label: name || id })
  }
  return result
}

export function extractLottieTextLayers(json: unknown): LottieTextLayer[] {
  const data = parseJson(json)
  const layers = data?.layers
  if (!data || !Array.isArray(layers)) return []

  const result: LottieTextLayer[] = slotTextLayers(data)
  layers.forEach((raw, index) => {
    const layer = raw as LottieLayer
    if (layer?.ty !== 5) return
    if (typeof layer.t?.d?.sid === 'string') return
    const text = firstTextString(layer)
    if (text === null) return
    const name = typeof layer.nm === 'string' && layer.nm.trim() ? layer.nm.trim() : ''
    result.push({ key: String(index), text, label: name || `Text ${index + 1}` })
  })
  return result
}

