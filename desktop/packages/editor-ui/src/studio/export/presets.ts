import type { ExportSettings } from '@/types/export'
import rawProfiles from './export-profiles.json'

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
    'codec' | 'quality' | 'resolution' | 'rateControl' | 'videoBitrate' | 'smartCopy' | 'noEditList'
  > &
    Pick<ExportSettings, 'audioBitrate'> &
    Partial<Pick<ExportSettings, 'proResProfile'>>
  numbers: PresetNumbers
}

interface ExportProfileEntry {
  readonly id: PilotPresetId
  readonly labelKey: string
  readonly description: string
  readonly requires?: 'nativeEncoder'
  readonly nativeFormat?: NativeMasterFormat
  readonly needsSource?: boolean
  readonly macosOnly?: boolean
  readonly container: 'mp4' | 'mov'
  readonly codec: ExportSettings['codec']
  readonly cliCodec: string
  readonly bitDepth: 8 | 10
  readonly quality?: ExportSettings['quality']
  readonly sizing: 'same-as-source' | 'fit' | 'fit-vertical-box' | 'project'
  readonly box?: { readonly width: number; readonly height: number }
  readonly videoBitrateLowFps?: number
  readonly videoBitrateHighFps?: number
  readonly useMaxBitrate?: boolean
  readonly audioBitrate?: string
  readonly proResProfile?: ExportSettings['proResProfile']
  readonly noEditList?: boolean
}

interface ExportProfilesFile {
  readonly minVideoBitrate: number
  readonly maxVideoBitrate: number
  readonly proresHqBitsPerPixel: number
  readonly profiles: readonly ExportProfileEntry[]
}

const PROFILE_TABLE = rawProfiles as ExportProfilesFile

const MIN_VIDEO_BITRATE = PROFILE_TABLE.minVideoBitrate
const MAX_VIDEO_BITRATE = PROFILE_TABLE.maxVideoBitrate
const PRORES_HQ_BITS_PER_PIXEL = PROFILE_TABLE.proresHqBitsPerPixel

function verticalBox(project: PresetFrame): { width: number; height: number } {
  return project.height >= project.width ? { width: 1080, height: 1920 } : { width: 1920, height: 1080 }
}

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

function resolveProfile(profile: ExportProfileEntry, context: PresetContext): ResolvedPilotPreset {
  const { project, source } = context
  let resolution: { width: number; height: number }
  if (profile.sizing === 'same-as-source') {
    const sameShape =
      source !== undefined &&
      Math.abs(source.width / source.height / (project.width / project.height) - 1) <= 0.01
    resolution = sameShape
      ? { width: evenDimension(source.width), height: evenDimension(source.height) }
      : { width: project.width, height: project.height }
  } else if (profile.sizing === 'fit' && profile.box) {
    resolution = fitInBox(project, profile.box)
  } else if (profile.sizing === 'fit-vertical-box') {
    resolution = fitInBox(project, verticalBox(project))
  } else {
    resolution = { width: project.width, height: project.height }
  }

  let rawBitrate: number
  let shownBitrate: number | undefined
  if (profile.useMaxBitrate) {
    rawBitrate = MAX_VIDEO_BITRATE
    shownBitrate = proresHqBitrate({ ...project })
  } else {
    const tableBitrate =
      project.fps > 30
        ? (profile.videoBitrateHighFps ?? 60_000_000)
        : (profile.videoBitrateLowFps ?? 40_000_000)
    rawBitrate =
      profile.sizing === 'same-as-source' && source && source.bitrate > 0
        ? source.bitrate
        : tableBitrate
  }

  const bitrate = clampBitrate(rawBitrate)
  return {
    container: profile.container,
    ...(profile.nativeFormat ? { nativeFormat: profile.nativeFormat } : {}),
    settings: {
      codec: profile.codec,
      quality: profile.quality ?? 'high',
      resolution,
      rateControl: 'variable',
      videoBitrate: bitrate,
      smartCopy: false,
      noEditList: Boolean(profile.noEditList),
      audioBitrate: profile.audioBitrate,
      ...(profile.proResProfile ? { proResProfile: profile.proResProfile } : {}),
    },
    numbers: {
      width: resolution.width,
      height: resolution.height,
      fps: project.fps,
      codec: profile.codec,
      bitrate: shownBitrate ?? bitrate,
      bitDepth: profile.bitDepth,
    },
  }
}

export interface PilotPresetChoice {
  id: PilotPresetId
  labelKey: string
}

function isAvailable(profile: ExportProfileEntry, context: PresetContext): boolean {
  if (profile.needsSource && !context.source) return false
  if (profile.requires === undefined) return true
  if (!context.capabilities.nativeEncoder) return false
  const formats = context.capabilities.nativeFormats
  return profile.nativeFormat === undefined || formats === undefined || formats.includes(profile.nativeFormat)
}

export function getPilotPresets(context: PresetContext): PilotPresetChoice[] {
  return PROFILE_TABLE.profiles.filter((d) => isAvailable(d, context)).map(({ id, labelKey }) => ({
    id,
    labelKey,
  }))
}

export function isPilotPresetId(id: string): id is PilotPresetId {
  return PROFILE_TABLE.profiles.some((d) => d.id === id)
}

export function resolvePilotPreset(
  id: PilotPresetId,
  context: PresetContext,
): ResolvedPilotPreset | null {
  const profile = PROFILE_TABLE.profiles.find((d) => d.id === id)
  if (!profile || !isAvailable(profile, context)) return null
  return resolveProfile(profile, context)
}

export function shouldUseNoEditList(params: {
  noEditList?: boolean
  exportMode: 'video' | 'audio'
  videoContainer: string
  codec: ExportSettings['codec']
  deliveryPresetId: string | null
  hdr?: unknown
}): boolean {
  return (
    Boolean(params.noEditList) &&
    params.exportMode === 'video' &&
    params.videoContainer === 'mp4' &&
    params.codec === 'h264' &&
    params.deliveryPresetId === null &&
    !params.hdr
  )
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
