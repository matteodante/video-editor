export type InterchangeFormat = 'otio' | 'fcpxml' | 'edl' | 'aaf'

export type InterchangeDialogMode = 'import' | 'export'

export type InterchangeWarningSeverity = 'info' | 'warning'

export interface InterchangeWarning {
  code: string
  severity: InterchangeWarningSeverity
  trackId?: string | null
  clipId?: string | null
  message: string
}

export interface InterchangeExportOptions {
  format: InterchangeFormat
  name: string
  dropFrame: boolean
  sampleRate: 44100 | 48000 | 96000
  includeEmbeddedAudio: boolean
}

export interface InterchangeImportOptions {
  format: InterchangeFormat
  defaultFps: number
  defaultWidth: number
  defaultHeight: number
  dropFrame: boolean
}

export interface InterchangeTransferResult {
  format: InterchangeFormat
  path?: string
  name?: string
  warnings: InterchangeWarning[]
  projectJson?: string
}

export interface InterchangeFormatDescriptor {
  id: InterchangeFormat
  extension: string
  isBinary: boolean
  supportsDropFrame: boolean
  supportsAudioStemOptions: boolean
}

export const INTERCHANGE_FORMATS: readonly InterchangeFormatDescriptor[] = [
  {
    id: 'otio',
    extension: '.otio',
    isBinary: false,
    supportsDropFrame: false,
    supportsAudioStemOptions: false,
  },
  {
    id: 'fcpxml',
    extension: '.fcpxml',
    isBinary: false,
    supportsDropFrame: true,
    supportsAudioStemOptions: false,
  },
  {
    id: 'edl',
    extension: '.edl',
    isBinary: false,
    supportsDropFrame: true,
    supportsAudioStemOptions: false,
  },
  {
    id: 'aaf',
    extension: '.aaf',
    isBinary: true,
    supportsDropFrame: false,
    supportsAudioStemOptions: true,
  },
] as const

export const INTERCHANGE_SAMPLE_RATES = [44100, 48000, 96000] as const

export const INTERCHANGE_FPS_OPTIONS = [23.976, 24, 25, 29.97, 30, 50, 59.94, 60] as const

export function detectInterchangeFormatFromPath(filePath: string): InterchangeFormat | null {
  const lower = filePath.trim().toLowerCase()
  if (lower.endsWith('.otio')) return 'otio'
  if (lower.endsWith('.fcpxml') || lower.endsWith('.xml')) return 'fcpxml'
  if (lower.endsWith('.edl')) return 'edl'
  if (lower.endsWith('.aaf')) return 'aaf'
  return null
}

export function formatWarningsReport(warnings: readonly InterchangeWarning[]): string {
  return warnings
    .map((w) => {
      const ctxParts: string[] = []
      if (w.trackId) ctxParts.push(`track=${w.trackId}`)
      if (w.clipId) ctxParts.push(`clip=${w.clipId}`)
      const ctx = ctxParts.length > 0 ? ` (${ctxParts.join(', ')})` : ''
      return `[${w.severity.toUpperCase()}] ${w.code}${ctx}: ${w.message}`
    })
    .join('\n')
}
