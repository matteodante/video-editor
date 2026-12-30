import type { ExportSettings } from '@/types/export'
import type { ClientVideoContainer } from '../deps/renderer'

export type ExportAlphaMode = 'none' | 'straight' | 'premultiplied'

export const ALPHA_MODE_OPTIONS: readonly ExportAlphaMode[] = ['none', 'straight', 'premultiplied']

type DeliveryCodecId =
  | 'hevc_main10'
  | 'h264'
  | 'prores_422'
  | 'prores_422_hq'
  | 'prores_4444'
  | 'webm_vp9_alpha'
  | 'exr_16f'
  | 'exr_32f'
  | 'png_8'
  | 'png_16'
  | 'dnxhr_hq'
  | 'dnxhr_hqx'
  | 'dnxhr_444'
  | 'av1'

export type DeliveryPresetId =
  | 'prores-4444-alpha'
  | 'webm-vp9-alpha'
  | 'openexr-16f'
  | 'openexr-32f'
  | 'png-sequence-16'
  | 'dnxhr-hq'
  | 'dnxhr-hqx'
  | 'dnxhr-444'
  | 'av1-delivery'

export interface DeliveryPreset {
  readonly id: DeliveryPresetId
  readonly labelKey: string
  readonly nativeCodec: DeliveryCodecId
  readonly uiContainer: ClientVideoContainer
  readonly uiCodec: ExportSettings['codec']
  readonly outputExtension: string
  readonly defaultAudioCodec: 'aac' | 'pcm_s24le' | 'opus'
  readonly supportsAlpha: boolean
  readonly defaultAlphaMode: ExportAlphaMode
  readonly bitDepth: 8 | 10
  readonly isImageSequence: boolean
}

export const DELIVERY_PRESETS: readonly DeliveryPreset[] = [
  {
    id: 'prores-4444-alpha',
    labelKey: 'export.settings.presetProres4444Alpha',
    nativeCodec: 'prores_4444',
    uiContainer: 'mov',
    uiCodec: 'prores',
    outputExtension: 'mov',
    defaultAudioCodec: 'pcm_s24le',
    supportsAlpha: true,
    defaultAlphaMode: 'straight',
    bitDepth: 10,
    isImageSequence: false,
  },
  {
    id: 'webm-vp9-alpha',
    labelKey: 'export.settings.presetWebmVp9Alpha',
    nativeCodec: 'webm_vp9_alpha',
    uiContainer: 'webm',
    uiCodec: 'vp9',
    outputExtension: 'webm',
    defaultAudioCodec: 'opus',
    supportsAlpha: true,
    defaultAlphaMode: 'straight',
    bitDepth: 8,
    isImageSequence: false,
  },
  {
    id: 'openexr-16f',
    labelKey: 'export.settings.presetOpenExr16f',
    nativeCodec: 'exr_16f',
    uiContainer: 'mov',
    uiCodec: 'prores',
    outputExtension: 'exr',
    defaultAudioCodec: 'pcm_s24le',
    supportsAlpha: true,
    defaultAlphaMode: 'straight',
    bitDepth: 10,
    isImageSequence: true,
  },
  {
    id: 'openexr-32f',
    labelKey: 'export.settings.presetOpenExr32f',
    nativeCodec: 'exr_32f',
    uiContainer: 'mov',
    uiCodec: 'prores',
    outputExtension: 'exr',
    defaultAudioCodec: 'pcm_s24le',
    supportsAlpha: true,
    defaultAlphaMode: 'straight',
    bitDepth: 10,
    isImageSequence: true,
  },
  {
    id: 'png-sequence-16',
    labelKey: 'export.settings.presetPngSequence16',
    nativeCodec: 'png_16',
    uiContainer: 'mov',
    uiCodec: 'prores',
    outputExtension: 'png',
    defaultAudioCodec: 'pcm_s24le',
    supportsAlpha: true,
    defaultAlphaMode: 'straight',
    bitDepth: 10,
    isImageSequence: true,
  },
  {
    id: 'dnxhr-hq',
    labelKey: 'export.settings.presetDnxHrHq',
    nativeCodec: 'dnxhr_hq',
    uiContainer: 'mov',
    uiCodec: 'prores',
    outputExtension: 'mov',
    defaultAudioCodec: 'pcm_s24le',
    supportsAlpha: false,
    defaultAlphaMode: 'none',
    bitDepth: 8,
    isImageSequence: false,
  },
  {
    id: 'dnxhr-hqx',
    labelKey: 'export.settings.presetDnxHrHqx',
    nativeCodec: 'dnxhr_hqx',
    uiContainer: 'mov',
    uiCodec: 'prores',
    outputExtension: 'mov',
    defaultAudioCodec: 'pcm_s24le',
    supportsAlpha: false,
    defaultAlphaMode: 'none',
    bitDepth: 10,
    isImageSequence: false,
  },
  {
    id: 'dnxhr-444',
    labelKey: 'export.settings.presetDnxHr444',
    nativeCodec: 'dnxhr_444',
    uiContainer: 'mov',
    uiCodec: 'prores',
    outputExtension: 'mov',
    defaultAudioCodec: 'pcm_s24le',
    supportsAlpha: false,
    defaultAlphaMode: 'none',
    bitDepth: 10,
    isImageSequence: false,
  },
  {
    id: 'av1-delivery',
    labelKey: 'export.settings.presetAv1',
    nativeCodec: 'av1',
    uiContainer: 'mp4',
    uiCodec: 'av1',
    outputExtension: 'mp4',
    defaultAudioCodec: 'aac',
    supportsAlpha: false,
    defaultAlphaMode: 'none',
    bitDepth: 8,
    isImageSequence: false,
  },
] as const

const ALPHA_CAPABLE_CODECS = new Set<string>([
  'prores_4444',
  'prores4444',
  'webm_vp9_alpha',
  'vp9_alpha',
  'exr_16f',
  'exr_32f',
  'png_8',
  'png_16',
])

export function isDeliveryPresetId(id: string): id is DeliveryPresetId {
  return DELIVERY_PRESETS.some((p) => p.id === id)
}

export function matchingDeliveryPreset(
  id: DeliveryPresetId | null,
  codec: ExportSettings['codec'],
  container: ClientVideoContainer,
): DeliveryPreset | null {
  const preset = getDeliveryPreset(id)
  return preset?.uiCodec === codec && preset.uiContainer === container ? preset : null
}

export function getDeliveryPreset(id: string | null | undefined): DeliveryPreset | null {
  if (!id) return null
  return DELIVERY_PRESETS.find((p) => p.id === id) ?? null
}

export function codecSupportsAlpha(codec: string | null | undefined): boolean {
  if (!codec) return false
  return ALPHA_CAPABLE_CODECS.has(codec.trim().toLowerCase())
}

export function isImageSequenceCodec(codec: string | null | undefined): boolean {
  if (!codec) return false
  const c = codec.trim().toLowerCase()
  return c.startsWith('exr') || c.startsWith('openexr') || c.startsWith('png')
}

export function resolveDeliveryOutputExtension(codec: string): string {
  const c = codec.trim().toLowerCase()
  if (c.startsWith('prores') || c.startsWith('dnxhr')) return 'mov'
  if (c.includes('vp9') || c.includes('webm')) return 'webm'
  if (c.startsWith('exr') || c.startsWith('openexr')) return 'exr'
  if (c.startsWith('png')) return 'png'
  return 'mp4'
}

export function resolveDeliveryAudioCodec(
  codec: string,
  fallback: 'aac' | 'pcm_s16le' | 'pcm_s24le' | 'opus' | 'none' = 'aac',
): string {
  const c = codec.trim().toLowerCase()
  if (c.includes('vp9') || c.includes('webm')) return 'opus'
  if (c.startsWith('prores') || c.startsWith('dnxhr') || isImageSequenceCodec(c)) {
    return fallback === 'none' ? 'none' : 'pcm_s24le'
  }
  return fallback
}
