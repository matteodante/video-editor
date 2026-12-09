import { applyLottieColorOverrides } from './lottie-color'
import { parseLottieJsonObject as parseJson } from './lottie-json'
import { fetchLottieAnimation, fetchLottieThemeData } from './lottie-metadata'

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

function writeSlotText(data: Record<string, unknown>, slotId: string, text: string): boolean {
  let changed = false
  const p = (data.slots as Record<string, SlotDef> | undefined)?.[slotId]?.p
  const slotDoc = slotTextDocument(p?.k)
  if (slotDoc) {
    slotDoc.t = text
    changed = true
  }
  if (p?.p && typeof p.p === 'object') {
    p.p.t = text
    changed = true
  }
  for (const layer of boundTextLayers(data, slotId)) {
    const layerDoc = slotTextDocument(layer.t?.d?.k)
    if (layerDoc) {
      layerDoc.t = text
      changed = true
    }
  }
  return changed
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

export function applyLottieTextOverrides(
  json: unknown,
  overrides: Record<string, string>,
): string | null {
  const data = parseJson(json)
  const layers = data?.layers
  if (!data || !Array.isArray(layers)) return null
  if (Object.keys(overrides).length === 0) return null

  let changed = false
  for (const [key, value] of Object.entries(overrides)) {
    if (!key.startsWith('s:')) continue
    if (writeSlotText(data, key.slice(2), value)) changed = true
  }
  layers.forEach((raw, index) => {
    const override = overrides[String(index)]
    if (override === undefined) return
    const layer = raw as LottieLayer
    if (layer?.ty !== 5) return
    if (typeof layer.t?.d?.sid === 'string') return
    const keyframes = layer.t?.d?.k
    if (!Array.isArray(keyframes)) return
    for (const kf of keyframes) {
      if (kf?.s && typeof kf.s.t === 'string') {
        kf.s.t = override
        changed = true
      }
    }
  })

  return changed ? JSON.stringify(data) : null
}

export interface LottieRenderInput {
  animationId?: string
  themeId?: string
  textOverrides?: Record<string, string>
  colorOverrides?: Record<string, string>
  slotOverrides?: Record<string, number | [number, number]>
}

export interface LottieRenderSpec {
  data: string | null
  themeData: string | null
  slots: Record<string, number | [number, number]> | null
}

export async function resolveLottieRenderSpec(
  src: string,
  input: LottieRenderInput,
): Promise<LottieRenderSpec> {
  const hasText = !!input.textOverrides && Object.keys(input.textOverrides).length > 0
  const hasColor = !!input.colorOverrides && Object.keys(input.colorOverrides).length > 0
  const needsData = hasText || hasColor || !!input.animationId

  let data: string | null = null
  if (needsData) {
    const animation = await fetchLottieAnimation(src, true, input.animationId)
    if (animation) {
      if (hasText) applyLottieTextOverrides(animation, input.textOverrides!)
      if (hasColor) applyLottieColorOverrides(animation, input.colorOverrides!)
      data = JSON.stringify(animation)
    }
  }

  const themeData = input.themeId ? await fetchLottieThemeData(src, input.themeId) : null
  const slots =
    input.slotOverrides && Object.keys(input.slotOverrides).length > 0 ? input.slotOverrides : null
  return { data, themeData, slots }
}
