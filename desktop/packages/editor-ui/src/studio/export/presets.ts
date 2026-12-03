import type { ExportSettings } from '@/types/export'

export type PilotPresetId =
  | 'same-as-source'
  | 'youtube-4k'
  | 'instagram-reel'
  | 'tiktok'
  | 'youtube-shorts'
  | 'small-file'
  | 'master-prores'
  | 'master-hevc-10bit'

export type NativeMasterFormat = 'hevc-main10' | 'prores-422-hq'

export interface PresetCapabilities {
  nativeEncoder: boolean
  nativeFormats?: readonly NativeMasterFormat[]
}

export const WEB_PRESET_CAPABILITIES: PresetCapabilities = { nativeEncoder: false }

export interface PresetFrame {
  width: number
  height: number
  fps: number
}

export interface PresetSource extends PresetFrame {
  bitrate: number
}

export interface PresetContext {
  project: PresetFrame
  source?: PresetSource
  capabilities: PresetCapabilities
}

export interface PresetNumbers {
  width: number
  height: number
  fps: number
  codec: ExportSettings['codec']
  bitrate: number
  bitDepth: 8 | 10
}

export interface ResolvedPilotPreset {
  container: 'mp4' | 'mov'
  nativeFormat?: NativeMasterFormat
  settings: Pick<
    ExportSettings,
    'codec' | 'quality' | 'resolution' | 'rateControl' | 'videoBitrate' | 'smartCopy'
  > &
    Pick<ExportSettings, 'audioBitrate'> &
    Partial<Pick<ExportSettings, 'proResProfile'>>
  numbers: PresetNumbers
}

interface PilotPresetDefinition {
  id: PilotPresetId
  labelKey: string
  requires?: 'nativeEncoder'
  nativeFormat?: NativeMasterFormat
  needsSource?: boolean
  resolve(context: PresetContext): ResolvedPilotPreset
}

const MIN_VIDEO_BITRATE = 100_000
const MAX_VIDEO_BITRATE = 500_000_000

function youtube4kBitrate(fps: number): number {
  return fps > 30 ? 60_000_000 : 40_000_000
}

function verticalBox(project: PresetFrame): { width: number; height: number } {
  return project.height >= project.width ? { width: 1080, height: 1920 } : { width: 1920, height: 1080 }
}

function instagramReelBitrate(fps: number): number {
  return fps > 30 ? 20_000_000 : 12_000_000
}

function tiktokBitrate(fps: number): number {
  return fps > 30 ? 16_000_000 : 10_000_000
}

function youtubeShortsBitrate(fps: number): number {
  return fps > 30 ? 12_000_000 : 8_000_000
}

function smallFileBitrate(fps: number): number {
  return fps > 30 ? 7_000_000 : 5_000_000
}

const PRORES_HQ_BITS_PER_PIXEL = 2.83

function proresHqBitrate(frame: PresetFrame): number {
  return Math.round((frame.width * frame.height * frame.fps * PRORES_HQ_BITS_PER_PIXEL) / 1_000_000) * 1_000_000
}

function clampBitrate(bitrate: number): number {
  const rounded = Math.round(bitrate / 1000) * 1000
  return Math.min(MAX_VIDEO_BITRATE, Math.max(MIN_VIDEO_BITRATE, rounded))
}

function evenDimension(value: number): number {
  const rounded = Math.max(2, Math.round(value))
  return rounded % 2 === 0 ? rounded : rounded + 1
}

function fitInBox(
  frame: { width: number; height: number },
  box: { width: number; height: number },
): { width: number; height: number } {
  const frameAspect = frame.width / frame.height
  const boxAspect = box.width / box.height
  if (Math.abs(frameAspect / boxAspect - 1) <= 0.01) return { ...box }
  const scale = Math.min(box.width / frame.width, box.height / frame.height)
  return {
    width: evenDimension(frame.width * scale),
    height: evenDimension(frame.height * scale),
  }
}

function build(
  context: PresetContext,
  options: {
    container: 'mp4' | 'mov'
    codec: ExportSettings['codec']
    resolution: { width: number; height: number }
    bitrate: number
    bitDepth: 8 | 10
    quality?: ExportSettings['quality']
    audioBitrate?: string
    proResProfile?: ExportSettings['proResProfile']
    nativeFormat?: NativeMasterFormat
    shownBitrate?: number
  },
): ResolvedPilotPreset {
  const bitrate = clampBitrate(options.bitrate)
  return {
    container: options.container,
    ...(options.nativeFormat ? { nativeFormat: options.nativeFormat } : {}),
    settings: {
      codec: options.codec,
      quality: options.quality ?? 'high',
      resolution: options.resolution,
      rateControl: 'variable',
      videoBitrate: bitrate,
      smartCopy: false,
      audioBitrate: options.audioBitrate,
      ...(options.proResProfile ? { proResProfile: options.proResProfile } : {}),
    },
    numbers: {
      width: options.resolution.width,
      height: options.resolution.height,
      fps: context.project.fps,
      codec: options.codec,
      bitrate: options.shownBitrate ?? bitrate,
      bitDepth: options.bitDepth,
    },
  }
}

const DEFINITIONS: PilotPresetDefinition[] = [
  {
    id: 'same-as-source',
    labelKey: 'export.settings.presetSameAsSource',
    needsSource: true,
    resolve(context) {
      const source = context.source
      const sameShape =
        source !== undefined &&
        Math.abs(
          source.width / source.height / (context.project.width / context.project.height) - 1,
        ) <= 0.01
      const resolution = sameShape
        ? { width: evenDimension(source.width), height: evenDimension(source.height) }
        : { width: context.project.width, height: context.project.height }
      const fallback = context.project.fps > 30 ? 60_000_000 : 40_000_000
      const bitrate = source && source.bitrate > 0 ? source.bitrate : fallback
      return build(context, { container: 'mp4', codec: 'h265', resolution, bitrate, bitDepth: 8 })
    },
  },
  {
    id: 'youtube-4k',
    labelKey: 'export.settings.presetYoutube4k',
    resolve(context) {
      return build(context, {
        container: 'mp4',
        codec: 'h265',
        resolution: fitInBox(context.project, { width: 3840, height: 2160 }),
        bitrate: youtube4kBitrate(context.project.fps),
        bitDepth: 8,
      })
    },
  },
  {
    id: 'instagram-reel',
    labelKey: 'export.settings.presetInstagramReel',
    resolve(context) {
      const resolution = fitInBox(context.project, verticalBox(context.project))
      return build(context, {
        container: 'mp4',
        codec: 'h264',
        resolution,
        bitrate: instagramReelBitrate(context.project.fps),
        bitDepth: 8,
        audioBitrate: '128k',
      })
    },
  },
  {
    id: 'tiktok',
    labelKey: 'export.settings.presetTiktok',
    resolve(context) {
      return build(context, {
        container: 'mp4',
        codec: 'h264',
        resolution: fitInBox(context.project, verticalBox(context.project)),
        bitrate: tiktokBitrate(context.project.fps),
        bitDepth: 8,
        audioBitrate: '128k',
      })
    },
  },
  {
    id: 'youtube-shorts',
    labelKey: 'export.settings.presetYoutubeShorts',
    resolve(context) {
      return build(context, {
        container: 'mp4',
        codec: 'h264',
        resolution: fitInBox(context.project, verticalBox(context.project)),
        bitrate: youtubeShortsBitrate(context.project.fps),
        bitDepth: 8,
        audioBitrate: '384k',
      })
    },
  },
  {
    id: 'small-file',
    labelKey: 'export.settings.presetSmallFile',
    resolve(context) {
      return build(context, {
        container: 'mp4',
        codec: 'h265',
        resolution: fitInBox(context.project, { width: 1920, height: 1080 }),
        bitrate: smallFileBitrate(context.project.fps),
        bitDepth: 8,
        quality: 'medium',
      })
    },
  },
  {
    id: 'master-prores',
    labelKey: 'export.settings.presetMasterProres',
    requires: 'nativeEncoder',
    nativeFormat: 'prores-422-hq',
    resolve(context) {
      return build(context, {
        container: 'mov',
        codec: 'prores',
        resolution: { width: context.project.width, height: context.project.height },
        bitrate: MAX_VIDEO_BITRATE,
        shownBitrate: proresHqBitrate({ ...context.project }),
        bitDepth: 10,
        proResProfile: 'hq',
        nativeFormat: 'prores-422-hq',
      })
    },
  },
  {
    id: 'master-hevc-10bit',
    labelKey: 'export.settings.presetMasterHevc10',
    requires: 'nativeEncoder',
    nativeFormat: 'hevc-main10',
    resolve(context) {
      return build(context, {
        container: 'mp4',
        codec: 'h265',
        resolution: { width: context.project.width, height: context.project.height },
        bitrate: context.project.fps > 30 ? 120_000_000 : 80_000_000,
        bitDepth: 10,
        nativeFormat: 'hevc-main10',
      })
    },
  },
]

export interface PilotPresetChoice {
  id: PilotPresetId
  labelKey: string
}

function isAvailable(definition: PilotPresetDefinition, context: PresetContext): boolean {
  if (definition.needsSource && !context.source) return false
  if (definition.requires === undefined) return true
  if (!context.capabilities.nativeEncoder) return false
  const formats = context.capabilities.nativeFormats
  return definition.nativeFormat === undefined || formats === undefined || formats.includes(definition.nativeFormat)
}

export function getPilotPresets(context: PresetContext): PilotPresetChoice[] {
  return DEFINITIONS.filter((d) => isAvailable(d, context)).map(({ id, labelKey }) => ({
    id,
    labelKey,
  }))
}

export function isPilotPresetId(id: string): id is PilotPresetId {
  return DEFINITIONS.some((d) => d.id === id)
}

export function resolvePilotPreset(
  id: PilotPresetId,
  context: PresetContext,
): ResolvedPilotPreset | null {
  const definition = DEFINITIONS.find((d) => d.id === id)
  if (!definition || !isAvailable(definition, context)) return null
  return definition.resolve(context)
}

export function findActivePilotPresetId(
  container: string,
  settings: ExportSettings,
  context: PresetContext,
): PilotPresetId | null {
  if ((settings.rateControl ?? 'auto') === 'auto') return null
  for (const { id } of getPilotPresets(context)) {
    const resolved = resolvePilotPreset(id, context)
    if (!resolved) continue
    const s = resolved.settings
    if (
      resolved.container === container &&
      s.codec === settings.codec &&
      s.resolution.width === settings.resolution.width &&
      s.resolution.height === settings.resolution.height &&
      s.videoBitrate === settings.videoBitrate
    ) {
      return id
    }
  }
  return null
}
