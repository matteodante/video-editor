export type OfxParamType =
  | 'double'
  | 'int'
  | 'boolean'
  | 'rgba'
  | 'rgb'
  | 'double2d'
  | 'choice'
  | 'string'
  | 'group'

export type OfxParamValue =
  | { readonly kind: 'double'; readonly value: number }
  | { readonly kind: 'int'; readonly value: number }
  | { readonly kind: 'boolean'; readonly value: boolean }
  | { readonly kind: 'rgba'; readonly value: readonly [number, number, number, number] }
  | { readonly kind: 'rgb'; readonly value: readonly [number, number, number] }
  | { readonly kind: 'double2d'; readonly value: readonly [number, number] }
  | { readonly kind: 'choice'; readonly value: number }
  | { readonly kind: 'string'; readonly value: string }

export interface OfxGpuSupport {
  readonly metal: boolean
  readonly cuda: boolean
  readonly opencl: boolean
  readonly opengl: boolean
}

export interface OfxParamDescriptor {
  readonly name: string
  readonly label: string
  readonly scriptName: string
  readonly hint: string
  readonly paramType: OfxParamType
  readonly parentGroup?: string | null
  readonly defaultValue?: OfxParamValue | null
  readonly min?: number | null
  readonly max?: number | null
  readonly displayMin?: number | null
  readonly displayMax?: number | null
  readonly increment?: number | null
  readonly choices: readonly string[]
  readonly animatable: boolean
  readonly secret: boolean
  readonly enabled: boolean
}

export interface OfxPluginDescriptor {
  readonly id: string
  readonly name: string
  readonly grouping: string
  readonly description: string
  readonly version: string
  readonly apiVersion: number
  readonly bundlePath: string
  readonly supportedContexts: readonly string[]
  readonly gpu: OfxGpuSupport
  readonly parameters: readonly OfxParamDescriptor[]
  readonly builtin: boolean
}

export interface OfxScanReport {
  readonly plugins: readonly OfxPluginDescriptor[]
  readonly scannedPaths: readonly string[]
  readonly failedPaths: readonly string[]
  readonly elapsedMs: number
}

export type OfxRuntimeState =
  | { readonly state: 'unloaded' }
  | { readonly state: 'ready' }
  | { readonly state: 'bypassed' }
  | { readonly state: 'crashed'; readonly reason: string; readonly crashCount: number }

export interface OfxCrashEvent {
  readonly instanceId: string
  readonly layerId: string
  readonly layerName?: string
  readonly pluginId: string
  readonly pluginName: string
  readonly reason: string
  readonly crashCount: number
  readonly exitCode?: number | null
  readonly timestampMs: number
}

export interface OfxEffectInstanceView {
  readonly instanceId: string
  readonly layerId: string
  readonly plugin: OfxPluginDescriptor
  readonly enabled: boolean
  readonly values: Readonly<Record<string, OfxParamValue>>
  readonly keyframedParams?: ReadonlySet<string>
  readonly runtimeState?: OfxRuntimeState
}
