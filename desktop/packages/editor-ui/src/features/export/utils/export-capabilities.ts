import type { ExportMode, ExportSettings } from '@/types/export'
import type { ExportPreflightResult } from './export-preflight'
import type { VideoCodecOption, VideoContainerOption } from './export-options'
import type { ClientVideoContainer } from '../deps/renderer'

export function resolveSupportedContainer(
  options: VideoContainerOption[],
  currentContainer: ClientVideoContainer,
): ClientVideoContainer | null {
  const currentSupported = options.some(
    (option) => option.value === currentContainer && option.supported,
  )
  if (currentSupported) return null

  const firstSupported = options.find((option) => option.supported)
  return firstSupported ? firstSupported.value : null
}

export function resolveFallbackCodec(
  options: VideoCodecOption[],
  currentCodec: ExportSettings['codec'],
  keepCodec = false,
): ExportSettings['codec'] | null {
  if (keepCodec) return null
  const validCodecs = options.filter((option) => option.supported).map((option) => option.value)
  if (validCodecs.includes(currentCodec)) return null

  return validCodecs[0] ?? options[0]?.value ?? null
}

export function doesPreflightBlockExport(preflight: ExportPreflightResult | null): boolean {
  if (preflight === null) return false

  return preflight.checks.some((check) => check.severity === 'error')
}

export interface ExportActionGateInput {
  exportMode: ExportMode
  smartCopyWillRun: boolean
  nativeMaster?: boolean
  hasSupportedVideoPath: boolean
  isCheckingVideoSupport: boolean
  preflightBlocksExport: boolean
}

export function areExportActionsDisabled(input: ExportActionGateInput): boolean {
  if (input.preflightBlocksExport) return true
  if (input.exportMode !== 'video') return false

  if (input.smartCopyWillRun || input.nativeMaster) return false

  return !input.hasSupportedVideoPath || input.isCheckingVideoSupport
}
