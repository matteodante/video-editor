import { unzipSync } from 'fflate'

export interface LottieMetadata {
  width: number
  height: number
  frameRate: number
  totalFrames: number
  durationSeconds: number
}

export function parseLottieMetadata(json: unknown): LottieMetadata | null {
  const data =
    typeof json === 'string'
      ? (() => {
          try {
            return JSON.parse(json) as Record<string, unknown>
          } catch {
            return null
          }
        })()
      : (json as Record<string, unknown> | null)
  if (!data || typeof data !== 'object') return null
  const w = data.w
  const h = data.h
  const fr = data.fr
  const ip = data.ip
  const op = data.op
  if (
    typeof w !== 'number' ||
    typeof h !== 'number' ||
    typeof fr !== 'number' ||
    typeof op !== 'number' ||
    !Array.isArray(data.layers)
  ) {
    return null
  }
  const inPoint = typeof ip === 'number' ? ip : 0
  const totalFrames = Math.max(1, Math.round(op - inPoint))
  const frameRate = fr > 0 ? fr : 30
  return {
    width: Math.round(w),
    height: Math.round(h),
    frameRate,
    totalFrames,
    durationSeconds: totalFrames / frameRate,
  }
}

function isZipArchive(bytes: Uint8Array): boolean {
  return (
    bytes.length >= 4 &&
    bytes[0] === 0x50 &&
    bytes[1] === 0x4b &&
    bytes[2] === 0x03 &&
    bytes[3] === 0x04
  )
}

function animationEntryForId(entries: string[], id: string): string | undefined {
  const target = `${id}.json`.toLowerCase()
  return entries.find((p) => p.split('/').pop()?.toLowerCase() === target)
}

function orderedAnimationEntries(
  files: Record<string, Uint8Array>,
  preferredId?: string,
): string[] {
  const animationEntries = Object.keys(files).filter((p) =>
    /(^|\/)(?:animations|a)\/[^/]+\.json$/i.test(p),
  )
  if (animationEntries.length === 0) return []

  const front = (id: string | undefined): string[] | null => {
    if (!id) return null
    const entry = animationEntryForId(animationEntries, id)
    return entry ? [entry, ...animationEntries.filter((p) => p !== entry)] : null
  }

  const preferred = front(preferredId)
  if (preferred) return preferred

  const manifestKey = Object.keys(files).find((p) => /(^|\/)manifest\.json$/i.test(p))
  if (!manifestKey) return animationEntries
  try {
    const manifest = JSON.parse(new TextDecoder().decode(files[manifestKey]!)) as {
      animations?: Array<{ id?: string }>
    }
    return front(manifest.animations?.[0]?.id) ?? animationEntries
  } catch {
    return animationEntries
  }
}

function parseDotLottieArchive(bytes: Uint8Array, animationId?: string): LottieMetadata | null {
  let files: Record<string, Uint8Array>
  try {
    files = unzipSync(bytes)
  } catch {
    return null
  }
  const decoder = new TextDecoder()
  for (const entry of orderedAnimationEntries(files, animationId)) {
    try {
      const meta = parseLottieMetadata(JSON.parse(decoder.decode(files[entry]!)))
      if (meta) return meta
    } catch {
      // try the next animation entry
    }
  }
  return null
}

const IMAGE_MIME: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  svg: 'image/svg+xml',
  bmp: 'image/bmp',
}

function mimeFromName(name: string): string {
  const ext = name.split('.').pop()?.toLowerCase() ?? ''
  return IMAGE_MIME[ext] ?? 'application/octet-stream'
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = ''
  const chunk = 0x8000
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk))
  }
  return btoa(binary)
}

function inlineArchiveImages(
  data: Record<string, unknown>,
  files: Record<string, Uint8Array>,
): void {
  const assets = data.assets
  if (!Array.isArray(assets)) return
  const keys = Object.keys(files)
  for (const raw of assets) {
    const asset = raw as { p?: unknown; u?: unknown; e?: unknown }
    const p = asset?.p
    if (typeof p !== 'string' || p.startsWith('data:')) continue
    const dir = typeof asset.u === 'string' ? asset.u : ''
    const candidates = [`${dir}${p}`, `images/${p}`, p].map((c) => c.toLowerCase())
    const entry = keys.find((k) => {
      const lower = k.toLowerCase()
      return candidates.includes(lower) || candidates.some((c) => lower.endsWith(`/${c}`))
    })
    if (!entry) continue
    try {
      asset.p = `data:${mimeFromName(p)};base64,${bytesToBase64(files[entry]!)}`
      asset.u = ''
      asset.e = 1
    } catch {
      // leave the asset reference as-is if encoding fails
    }
  }
}

function asLottieObject(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && Array.isArray((value as { layers?: unknown }).layers)
    ? (value as Record<string, unknown>)
    : null
}

export function extractLottieAnimation(
  bytes: Uint8Array,
  inlineImages = false,
  animationId?: string,
): Record<string, unknown> | null {
  if (isZipArchive(bytes)) {
    let files: Record<string, Uint8Array>
    try {
      files = unzipSync(bytes)
    } catch {
      return null
    }
    const decoder = new TextDecoder()
    for (const entry of orderedAnimationEntries(files, animationId)) {
      try {
        const data = asLottieObject(JSON.parse(decoder.decode(files[entry]!)))
        if (!data) continue
        if (inlineImages) inlineArchiveImages(data, files)
        return data
      } catch {
        // try the next animation entry
      }
    }
    return null
  }
  try {
    return asLottieObject(JSON.parse(new TextDecoder().decode(bytes)))
  } catch {
    return null
  }
}

export async function fetchLottieAnimation(
  src: string,
  inlineImages = false,
  animationId?: string,
): Promise<Record<string, unknown> | null> {
  try {
    const buffer = await (await fetch(src)).arrayBuffer()
    return extractLottieAnimation(new Uint8Array(buffer), inlineImages, animationId)
  } catch {
    return null
  }
}

export interface LottieAnimationEntry {
  id: string
}

export interface LottieManifestInfo {
  animations: LottieAnimationEntry[]
  themes: string[]
}

export interface LottieMarker {
  name: string
  start: number
  duration: number
}

function readArchiveFiles(bytes: Uint8Array): Record<string, Uint8Array> | null {
  if (!isZipArchive(bytes)) return null
  try {
    return unzipSync(bytes)
  } catch {
    return null
  }
}

export function extractLottieManifest(bytes: Uint8Array): LottieManifestInfo | null {
  const files = readArchiveFiles(bytes)
  if (!files) return null
  const manifestKey = Object.keys(files).find((p) => /(^|\/)manifest\.json$/i.test(p))
  if (!manifestKey) return null
  try {
    const manifest = JSON.parse(new TextDecoder().decode(files[manifestKey]!)) as {
      animations?: Array<{ id?: unknown; themes?: unknown }>
      themes?: Array<{ id?: unknown }>
    }
    const animations: LottieAnimationEntry[] = []
    const themeIds = new Set<string>()
    for (const raw of manifest.themes ?? []) {
      if (typeof raw?.id === 'string' && raw.id) themeIds.add(raw.id)
    }
    for (const raw of manifest.animations ?? []) {
      if (typeof raw?.id !== 'string' || !raw.id) continue
      animations.push({ id: raw.id })
      if (Array.isArray(raw.themes)) {
        for (const t of raw.themes) if (typeof t === 'string' && t) themeIds.add(t)
      }
    }
    if (animations.length === 0 && themeIds.size === 0) return null
    return { animations, themes: [...themeIds] }
  } catch {
    return null
  }
}

export function extractLottieThemeData(bytes: Uint8Array, themeId: string): string | null {
  const files = readArchiveFiles(bytes)
  if (!files) return null
  const suffix = `themes/${themeId}.json`.toLowerCase()
  const key = Object.keys(files).find((p) => {
    const lower = p.toLowerCase()
    return lower === suffix || lower.endsWith(`/${suffix}`)
  })
  if (!key) return null
  try {
    return new TextDecoder().decode(files[key]!)
  } catch {
    return null
  }
}

export function readLottieMarkers(animation: unknown): LottieMarker[] {
  const markers = (animation as { markers?: unknown } | null)?.markers
  if (!Array.isArray(markers)) return []
  const result: LottieMarker[] = []
  for (const raw of markers) {
    const m = raw as { tm?: unknown; cm?: unknown; dr?: unknown }
    const name = typeof m?.cm === 'string' ? m.cm.trim() : ''
    if (!name) continue
    const start = typeof m.tm === 'number' && m.tm >= 0 ? m.tm : 0
    const duration = typeof m.dr === 'number' && m.dr > 0 ? m.dr : 0
    result.push({ name, start, duration })
  }
  return result
}

export async function fetchLottieManifest(src: string): Promise<LottieManifestInfo | null> {
  try {
    const buffer = await (await fetch(src)).arrayBuffer()
    return extractLottieManifest(new Uint8Array(buffer))
  } catch {
    return null
  }
}

export async function fetchLottieThemeData(src: string, themeId: string): Promise<string | null> {
  try {
    const buffer = await (await fetch(src)).arrayBuffer()
    return extractLottieThemeData(new Uint8Array(buffer), themeId)
  } catch {
    return null
  }
}

export function parseLottieFileBytes(
  bytes: Uint8Array,
  animationId?: string,
): LottieMetadata | null {
  if (isZipArchive(bytes)) {
    return parseDotLottieArchive(bytes, animationId)
  }
  try {
    return parseLottieMetadata(new TextDecoder().decode(bytes))
  } catch {
    return null
  }
}
