import type { PresetCapabilities, NativeMasterFormat } from './presets'
import { WEB_PRESET_CAPABILITIES } from './presets'

export function hasNativeExportBridge(): boolean {
  return typeof window !== 'undefined' && window.editorHost?.export !== undefined
}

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
