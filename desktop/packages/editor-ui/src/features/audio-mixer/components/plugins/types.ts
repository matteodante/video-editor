export type AudioPluginFormat = 'clap' | 'vst3' | 'audioUnit' | 'builtinTest'

export interface AudioPluginParamDescriptor {
  readonly id: number
  readonly name: string
  readonly min: number
  readonly max: number
  readonly defaultValue: number
  readonly unit: string
  readonly automatable: boolean
}

export interface ScannedAudioPlugin {
  readonly id: string
  readonly name: string
  readonly vendor: string
  readonly version: string
  readonly format: AudioPluginFormat
  readonly path: string
  readonly category: string
  readonly hasGui: boolean
  readonly initialLatencySamples: number
  readonly parameters: readonly AudioPluginParamDescriptor[]
}

export type AudioPluginSlotRuntimeState =
  | { readonly state: 'ready' }
  | { readonly state: 'bypassed' }
  | { readonly state: 'crashed'; readonly reason: string; readonly crashCount: number }
  | { readonly state: 'unloaded' }

export interface AudioPluginSlotView {
  readonly id: string
  readonly pluginId: string
  readonly name: string
  readonly format: AudioPluginFormat
  readonly path: string
  readonly bypassed: boolean
  readonly reportedLatencySamples: number
  readonly parameters: Readonly<Record<number, number>>
  readonly paramDescriptors?: readonly AudioPluginParamDescriptor[]
  readonly runtimeState?: AudioPluginSlotRuntimeState
  readonly guiOpen?: boolean
}

export interface AudioPluginCrashEvent {
  readonly stripId: string
  readonly stripName: string
  readonly slotId: string
  readonly pluginId: string
  readonly pluginName: string
  readonly format: AudioPluginFormat
  readonly reason: string
  readonly crashCount: number
  readonly timestampMs: number
}

export interface PluginScanSummary {
  readonly plugins: readonly ScannedAudioPlugin[]
  readonly scannedPaths: readonly string[]
  readonly failedPaths: readonly string[]
  readonly elapsedMs: number
}

export interface AddAudioPluginCommand {
  readonly op: 'addAudioPlugin'
  readonly strip_id: string
  readonly slot: {
    readonly id: string
    readonly pluginId: string
    readonly name: string
    readonly format: AudioPluginFormat
    readonly path: string
    readonly bypassed: boolean
    readonly reportedLatencySamples: number
    readonly parameters: Record<number, number>
  }
  readonly index?: number
}

export interface RemoveAudioPluginCommand {
  readonly op: 'removeAudioPlugin'
  readonly strip_id: string
  readonly slot_id: string
}

export interface BypassAudioPluginCommand {
  readonly op: 'bypassAudioPlugin'
  readonly strip_id: string
  readonly slot_id: string
  readonly bypassed: boolean
}

export interface SetAudioPluginParamCommand {
  readonly op: 'setAudioPluginParam'
  readonly strip_id: string
  readonly slot_id: string
  readonly param_id: number
  readonly value: number
}

export interface ReorderAudioPluginsCommand {
  readonly op: 'reorderAudioPlugins'
  readonly strip_id: string
  readonly order: string[]
}

export type AudioPluginSessionCommand =
  | AddAudioPluginCommand
  | RemoveAudioPluginCommand
  | BypassAudioPluginCommand
  | SetAudioPluginParamCommand
  | ReorderAudioPluginsCommand
