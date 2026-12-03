import { useEffect, useMemo, useState } from 'react'
import {
  hasNativeExportBridge,
  readNativePresetCapabilities,
} from '@/studio/export/native-capabilities'
import {
  isPilotPresetId,
  resolvePilotPreset,
  WEB_PRESET_CAPABILITIES,
  type PresetCapabilities,
  type PresetContext,
  type PresetNumbers,
  type ResolvedPilotPreset,
} from '@/studio/export/presets'
import type { ExportMode } from '@/types/export'
import type { StartExportOptions } from '@/features/export/hooks/use-client-render'

export interface NativePresetCapabilities {
  capabilities: PresetCapabilities
  showWebLimits: boolean
}

export function useNativePresetCapabilities(): NativePresetCapabilities {
  const [shell] = useState(hasNativeExportBridge)
  const [capabilities, setCapabilities] = useState<PresetCapabilities>(WEB_PRESET_CAPABILITIES)
  const [probing, setProbing] = useState(shell)

  useEffect(() => {
    if (!shell) return
    let cancelled = false
    void readNativePresetCapabilities().then((answer) => {
      if (cancelled) return
      setCapabilities(answer)
      setProbing(false)
    })
    return () => {
      cancelled = true
    }
  }, [shell])

  return { capabilities, showWebLimits: !capabilities.nativeEncoder && !probing }
}

export interface ActiveMaster {
  numbers: PresetNumbers
  isNative: boolean
  startOptions: StartExportOptions | undefined
}

export function useActiveMaster(
  activePresetId: string | null,
  presetContext: PresetContext,
  exportMode: ExportMode,
  fallback: PresetNumbers,
): ActiveMaster {
  const active = useMemo<ResolvedPilotPreset | null>(
    () =>
      activePresetId !== null && isPilotPresetId(activePresetId)
        ? resolvePilotPreset(activePresetId, presetContext)
        : null,
    [activePresetId, presetContext],
  )
  const nativeFormat = exportMode === 'video' ? active?.nativeFormat : undefined
  return {
    numbers: active?.numbers ?? fallback,
    isNative: nativeFormat !== undefined,
    startOptions: useMemo(() => (nativeFormat === undefined ? undefined : { nativeFormat }), [nativeFormat]),
  }
}
