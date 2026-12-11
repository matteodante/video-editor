export type RotoPromptKind = 'foreground' | 'background'

export interface RotoPointPromptData {
  readonly x: number
  readonly y: number
  readonly kind: RotoPromptKind
}

export interface RotoBrushStrokeData {
  readonly points: readonly (readonly [number, number])[]
  readonly radiusPx: number
  readonly kind: RotoPromptKind
}

export interface RotoBoxPromptData {
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
}

export interface RotoPromptSetData {
  readonly points: readonly RotoPointPromptData[]
  readonly strokes: readonly RotoBrushStrokeData[]
  readonly boxes: readonly RotoBoxPromptData[]
  readonly featherPx: number
  readonly choke: number
  readonly invert: boolean
}

export interface RotoModelFileInfoData {
  readonly name: string
  readonly url: string
  readonly sha256: string
  readonly bytes: number
}

export interface RotoModelStatusInfo {
  readonly id: string
  readonly label: string
  readonly licence: string
  readonly installed: boolean
  readonly missing: readonly string[]
  readonly downloadBytes: number
  readonly installedBytes: number
  readonly files?: readonly RotoModelFileInfoData[]
}

export interface RotoSegmentRequestData {
  readonly mediaId: string
  readonly frame: number
  readonly prompts: RotoPromptSetData
}

export interface RotoPropagateRequestData {
  readonly mediaId: string
  readonly startFrame: number
  readonly endFrame: number
  readonly anchorFrame: number
  readonly prompts: RotoPromptSetData
}

export interface RotoMatteResultData {
  readonly mediaId: string
  readonly frame: number
  readonly width: number
  readonly height: number
  readonly promptHash: string
  readonly cached?: boolean
}

export interface RotoProviderContract {
  readonly id: string
  readonly label: string
  readonly isRemote?: boolean
  readonly getModelStatus?: () => Promise<RotoModelStatusInfo>
  readonly downloadModel?: (onProgress?: (fraction: number) => void) => Promise<RotoModelStatusInfo>
  readonly removeModel?: () => Promise<boolean>
  readonly segmentFrame: (
    request: RotoSegmentRequestData,
    signal?: AbortSignal,
  ) => Promise<RotoMatteResultData>
  readonly propagate?: (
    request: RotoPropagateRequestData,
    onProgress?: (completed: number, total: number) => void,
    signal?: AbortSignal,
  ) => Promise<readonly RotoMatteResultData[]>
  readonly clearCache?: (mediaId?: string) => Promise<void>
}

export type InpaintQualityOption = 'draft' | 'balanced' | 'high'

export interface InpaintRequestData {
  readonly mediaId: string
  readonly startFrame: number
  readonly endFrame: number
  readonly promptHash: string
  readonly quality: InpaintQualityOption
  readonly temporalRadius?: number
}

export interface InpaintProgressData {
  readonly completedFrames: number
  readonly totalFrames: number
}

export interface InpaintResultData {
  readonly mediaId: string
  readonly startFrame: number
  readonly endFrame: number
  readonly jobId: string
}

export interface InpaintProviderContract {
  readonly id: string
  readonly label: string
  readonly isRemote?: boolean
  readonly removeObject: (
    request: InpaintRequestData,
    onProgress?: (progress: InpaintProgressData) => void,
    signal?: AbortSignal,
  ) => Promise<InpaintResultData>
  readonly cancelJob?: (jobId: string) => Promise<void>
}

export const KEYER_VIEW_MODES = ['final', 'screenMatte', 'status'] as const
export type KeyerViewMode = (typeof KEYER_VIEW_MODES)[number]

export const ROTO_TOOL_MODES = [
  'foreground',
  'background',
  'brushForeground',
  'brushBackground',
] as const
export type RotoToolMode = (typeof ROTO_TOOL_MODES)[number]

export const INPAINT_QUALITIES: readonly InpaintQualityOption[] = ['draft', 'balanced', 'high']

export interface ChromaKeySettings {
  readonly keyColor: string
  readonly tolerance: number
  readonly screenSoftness: number
  readonly spillSuppression: number
  readonly clipBlack: number
  readonly clipWhite: number
  readonly edgeChoke: number
  readonly viewMode: KeyerViewMode
}

export const DEFAULT_CHROMA_KEY_SETTINGS: ChromaKeySettings = {
  keyColor: 'green',
  tolerance: 0.2,
  screenSoftness: 0.1,
  spillSuppression: 0.5,
  clipBlack: 0.0,
  clipWhite: 1.0,
  edgeChoke: 0.0,
  viewMode: 'final',
}

export interface LumaKeySettings {
  readonly thresholdLow: number
  readonly thresholdHigh: number
  readonly softness: number
  readonly invert: boolean
  readonly clipBlack: number
  readonly clipWhite: number
  readonly edgeChoke: number
  readonly viewMode: KeyerViewMode
}

export const DEFAULT_LUMA_KEY_SETTINGS: LumaKeySettings = {
  thresholdLow: 0.1,
  thresholdHigh: 0.4,
  softness: 0.1,
  invert: false,
  clipBlack: 0.0,
  clipWhite: 1.0,
  edgeChoke: 0.0,
  viewMode: 'final',
}

export const EMPTY_ROTO_PROMPTS: RotoPromptSetData = {
  points: [],
  strokes: [],
  boxes: [],
  featherPx: 0,
  choke: 0,
  invert: false,
}

export function clampUnit(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.min(1, Math.max(0, value))
}

export function clampSignedUnit(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.min(1, Math.max(-1, value))
}

export function normalizeChromaKeySettings(
  partial: Partial<ChromaKeySettings>,
): ChromaKeySettings {
  const clipBlack = clampUnit(partial.clipBlack ?? DEFAULT_CHROMA_KEY_SETTINGS.clipBlack)
  const clipWhite = Math.max(
    clipBlack + 0.01,
    clampUnit(partial.clipWhite ?? DEFAULT_CHROMA_KEY_SETTINGS.clipWhite),
  )
  return {
    keyColor: partial.keyColor ?? DEFAULT_CHROMA_KEY_SETTINGS.keyColor,
    tolerance: clampUnit(partial.tolerance ?? DEFAULT_CHROMA_KEY_SETTINGS.tolerance),
    screenSoftness: clampUnit(partial.screenSoftness ?? DEFAULT_CHROMA_KEY_SETTINGS.screenSoftness),
    spillSuppression: clampUnit(
      partial.spillSuppression ?? DEFAULT_CHROMA_KEY_SETTINGS.spillSuppression,
    ),
    clipBlack,
    clipWhite: Math.min(1, clipWhite),
    edgeChoke: clampSignedUnit(partial.edgeChoke ?? DEFAULT_CHROMA_KEY_SETTINGS.edgeChoke),
    viewMode: partial.viewMode ?? DEFAULT_CHROMA_KEY_SETTINGS.viewMode,
  }
}

export function normalizeLumaKeySettings(partial: Partial<LumaKeySettings>): LumaKeySettings {
  const thresholdLow = Math.max(0, partial.thresholdLow ?? DEFAULT_LUMA_KEY_SETTINGS.thresholdLow)
  const thresholdHigh = Math.max(
    thresholdLow,
    partial.thresholdHigh ?? DEFAULT_LUMA_KEY_SETTINGS.thresholdHigh,
  )
  const clipBlack = clampUnit(partial.clipBlack ?? DEFAULT_LUMA_KEY_SETTINGS.clipBlack)
  const clipWhite = Math.max(
    clipBlack + 0.01,
    clampUnit(partial.clipWhite ?? DEFAULT_LUMA_KEY_SETTINGS.clipWhite),
  )
  return {
    thresholdLow,
    thresholdHigh,
    softness: Math.max(0, partial.softness ?? DEFAULT_LUMA_KEY_SETTINGS.softness),
    invert: Boolean(partial.invert ?? DEFAULT_LUMA_KEY_SETTINGS.invert),
    clipBlack,
    clipWhite: Math.min(1, clipWhite),
    edgeChoke: clampSignedUnit(partial.edgeChoke ?? DEFAULT_LUMA_KEY_SETTINGS.edgeChoke),
    viewMode: partial.viewMode ?? DEFAULT_LUMA_KEY_SETTINGS.viewMode,
  }
}

export function addRotoPoint(
  prompts: RotoPromptSetData,
  point: RotoPointPromptData,
): RotoPromptSetData {
  return {
    ...prompts,
    points: [
      ...prompts.points,
      {
        x: clampUnit(point.x),
        y: clampUnit(point.y),
        kind: point.kind,
      },
    ],
  }
}

export function addRotoBrushStroke(
  prompts: RotoPromptSetData,
  stroke: RotoBrushStrokeData,
): RotoPromptSetData {
  if (stroke.points.length === 0) return prompts
  return {
    ...prompts,
    strokes: [
      ...prompts.strokes,
      {
        points: stroke.points.map(([x, y]) => [clampUnit(x), clampUnit(y)] as const),
        radiusPx: Math.max(1, stroke.radiusPx),
        kind: stroke.kind,
      },
    ],
  }
}

export function formatDownloadSizeMb(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 MB'
  const mb = bytes / (1024 * 1024)
  return `${mb >= 100 ? Math.round(mb) : mb.toFixed(1)} MB`
}

export function computePromptFingerprint(prompts: RotoPromptSetData): string {
  const payload = JSON.stringify({
    points: prompts.points,
    strokes: prompts.strokes,
    boxes: prompts.boxes,
    featherPx: prompts.featherPx,
    choke: prompts.choke,
    invert: prompts.invert,
  })
  let hash = 2166136261
  for (let i = 0; i < payload.length; i += 1) {
    hash ^= payload.charCodeAt(i)
    hash = Math.imul(hash, 16777619)
  }
  return (hash >>> 0).toString(16).padStart(8, '0')
}
