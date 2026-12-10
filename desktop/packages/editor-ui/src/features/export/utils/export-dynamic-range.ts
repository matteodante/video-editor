import type { ExportJobRequest } from '@editor/host-bridge'
import type { ExportSettings } from '@/types/export'
import type { PresetCapabilities } from '@/studio/export/presets'
import type { ClientVideoContainer } from '../deps/renderer'

/** The HDR transfer an export is tagged with: Rec.2100 PQ or HLG. */
export type ExportHdr = NonNullable<ExportJobRequest['hdr']>

export type ExportDynamicRange = 'sdr' | ExportHdr

/** An HDR export encodes HEVC Main 10 (`hevc_main10`) into MP4: the dialog's H.265 in an MP4 container. */
export const HDR_CODEC: ExportSettings['codec'] = 'h265'
export const HDR_CONTAINER: ClientVideoContainer = 'mp4'

const SDR_ONLY: readonly ExportDynamicRange[] = ['sdr']

/**
 * The dynamic ranges an export can choose: SDR, plus PQ and HLG where the project's config has
 * that display and the host encodes HEVC Main 10 natively. Only SDR leaves nothing to choose.
 */
export function dynamicRangeOptions(
  hdr: { readonly pq: boolean; readonly hlg: boolean },
  capabilities: PresetCapabilities,
): readonly ExportDynamicRange[] {
  if (capabilities.nativeFormats?.includes('hevc-main10') !== true) return SDR_ONLY
  const options: ExportDynamicRange[] = ['sdr']
  if (hdr.pq) options.push('pq')
  if (hdr.hlg) options.push('hlg')
  return options
}

/** Whether a codec and container pair can carry an HDR export. */
export function carriesHdr(codec: ExportSettings['codec'], container: ClientVideoContainer): boolean {
  return codec === HDR_CODEC && container === HDR_CONTAINER
}

/** `options` with only `value` available: what the codec and format controls offer while HDR is chosen. */
export function onlyAvailable<T extends { readonly value: string; readonly supported: boolean }>(
  options: readonly T[],
  value: string,
): T[] {
  return options.map((option) => ({ ...option, supported: option.value === value }))
}
