/**
 * Whether this run of the editor can export through the desktop's native encoder (task 3.4): the masters
 * of `presets.ts` ("Master ProRes", "HEVC 10-bit") are offered only where it can.
 *
 * It can when the desktop shell's preload offers everything a native export uses (the encoder and the decoder
 * of its media engine, the media registry that names each clip's file, and the save dialog that grants the
 * output path) and the shell's FFmpeg answers `capabilities` as available with the format. The browser build has
 * no such bridge, so the answer there is known at once and no request is made.
 */
import type { PresetCapabilities, NativeMasterFormat } from './presets'
import { WEB_PRESET_CAPABILITIES } from './presets'

/** Whether the page runs in Electron with `window.editorHost.export`. */
export function hasNativeExportBridge(): boolean {
  return typeof window !== 'undefined' && window.editorHost?.export !== undefined
}

/** Asks `HostBridge.export.capabilities()` once; falls back to web capabilities outside Electron. */
export async function readNativePresetCapabilities(): Promise<PresetCapabilities> {
  const exportBridge = typeof window !== 'undefined' ? window.editorHost?.export : undefined
  if (!exportBridge) return WEB_PRESET_CAPABILITIES
  try {
    const caps = await exportBridge.capabilities()
    const nativeFormats: NativeMasterFormat[] = []
    if (caps.codecs.includes('hevc_main10')) nativeFormats.push('hevc-main10')
    if (caps.codecs.includes('prores_422_hq')) nativeFormats.push('prores-422-hq')
    return nativeFormats.length === 0 ? WEB_PRESET_CAPABILITIES : { nativeEncoder: true, nativeFormats }
  } catch {
    return WEB_PRESET_CAPABILITIES
  }
}
