export interface MediaFileTags {
  raw?: Record<string, unknown>
}

export function droneModelFromTags(tags: MediaFileTags | null | undefined): string | undefined {
  const raw = tags?.raw
  if (!raw) return undefined
  const too = raw['©too']
  if (typeof too === 'string') return djiModelIn(too)
  const dji = raw['©dji']
  if (ArrayBuffer.isView(dji)) {
    const bytes = new Uint8Array(dji.buffer, dji.byteOffset, dji.byteLength)
    return djiModelIn(new TextDecoder('latin1').decode(bytes))
  }
  if (typeof dji === 'string') return djiModelIn(dji)
  return undefined
}

function djiModelIn(text: string): string | undefined {
  const match = /\bDJI[ -][A-Za-z0-9][A-Za-z0-9 -]{0,30}/.exec(text)
  if (!match) return undefined
  return match[0].trim().replace(/[ -]+$/, '')
}

export type KnownDjiDrone = 'avata-2' | 'mini-4-pro' | 'air-3'

export function knownDjiDrone(model: string | null | undefined): KnownDjiDrone | null {
  const key = (model ?? '').toLowerCase().replace(/[^a-z0-9]/g, '')
  if (key.includes('avata2')) return 'avata-2'
  if (key.includes('mini4pro') || key.includes('fc8482')) return 'mini-4-pro'
  if (/air3(?!s)/.test(key)) return 'air-3'
  return null
}

const DRONE_NAMES: Record<KnownDjiDrone, string> = {
  'avata-2': 'DJI Avata 2',
  'mini-4-pro': 'DJI Mini 4 Pro',
  'air-3': 'DJI Air 3',
}

export function droneDisplayName(model: string): string {
  const known = knownDjiDrone(model)
  return known === null ? model : DRONE_NAMES[known]
}

export function dlogMUncheckedFor(model: string | null | undefined): boolean {
  const known = knownDjiDrone(model)
  return known === 'mini-4-pro' || known === 'air-3'
}
