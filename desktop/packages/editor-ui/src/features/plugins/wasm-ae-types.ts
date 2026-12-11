export type WasmPluginKind = 'effect' | 'generator'

export type WasmParamType = 'float' | 'int' | 'bool' | 'color'

export interface WasmParamDescriptor {
  readonly name: string
  readonly label: string
  readonly paramType: WasmParamType
  readonly defaultJson?: string | null
  readonly min?: number | null
  readonly max?: number | null
  readonly step?: number | null
  readonly animatable: boolean
}

export interface WasmSandboxGuarantees {
  readonly zeroFilesystem: boolean
  readonly zeroNetwork: boolean
  readonly zeroImports: boolean
  readonly maxMemoryBytes: number
  readonly maxFuelPerFrame: number
}

export interface WasmPluginDescriptor {
  readonly id: string
  readonly name: string
  readonly version: string
  readonly author: string
  readonly description: string
  readonly kind: WasmPluginKind
  readonly abiVersion: number
  readonly sha256: string
  readonly byteLen: number
  readonly sandbox: WasmSandboxGuarantees
  readonly parameters: readonly WasmParamDescriptor[]
  readonly builtin: boolean
}

export interface AeUnsupportedEffect {
  readonly compName: string
  readonly layerId: string
  readonly layerName: string
  readonly effectName: string
  readonly matchName: string
}

export interface AeImportWarning {
  readonly code: string
  readonly severity: 'info' | 'warning'
  readonly trackId?: string | null
  readonly clipId?: string | null
  readonly message: string
}

export interface AeImportReport {
  readonly projectName: string
  readonly aeBridgeVersion: string
  readonly afterEffectsVersion: string
  readonly compositionsImported: number
  readonly layersImported: number
  readonly layers3d: number
  readonly nullLayers: number
  readonly textLayers: number
  readonly shapeLayers: number
  readonly adjustmentLayers: number
  readonly masksImported: number
  readonly camerasImported: number
  readonly lightsImported: number
  readonly keyframesImported: number
  readonly expressionsImported: number
  readonly expressionControlsImported: number
  readonly unsupportedEffects: readonly AeUnsupportedEffect[]
  readonly warnings: readonly AeImportWarning[]
}
