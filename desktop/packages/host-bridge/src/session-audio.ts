export type EqBandTypeName = 'low-shelf' | 'peaking' | 'high-shelf' | 'high-pass' | 'low-pass' | 'notch'

export type DspProcessorKindName =
  | 'voiceIsolation'
  | 'noiseGate'
  | 'deEsser'
  | 'parametricEq'
  | 'compressor'
  | 'loudnessNormalizer'
  | 'limiter'

export interface VoiceIsolationConfigCommand {
  readonly enabled?: boolean
  readonly amount?: number
}

export interface ParametricEqBandConfigCommand {
  readonly enabled?: boolean
  readonly kind?: EqBandTypeName
  readonly freqHz?: number
  readonly gainDb?: number
  readonly q?: number
}

export interface ParametricEqConfigCommand {
  readonly enabled?: boolean
  readonly outputGainDb?: number
  readonly bands?: readonly ParametricEqBandConfigCommand[]
}

export interface CompressorConfigCommand {
  readonly enabled?: boolean
  readonly thresholdDb?: number
  readonly ratio?: number
  readonly attackMs?: number
  readonly releaseMs?: number
  readonly kneeDb?: number
  readonly makeupGainDb?: number
  readonly sidechainStripId?: string | null
}

export interface LimiterConfigCommand {
  readonly enabled?: boolean
  readonly ceilingDbtp?: number
  readonly releaseMs?: number
  readonly lookaheadMs?: number
}

export interface NoiseGateConfigCommand {
  readonly enabled?: boolean
  readonly thresholdDb?: number
  readonly rangeDb?: number
  readonly attackMs?: number
  readonly holdMs?: number
  readonly releaseMs?: number
  readonly hysteresisDb?: number
}

export interface DeEsserConfigCommand {
  readonly enabled?: boolean
  readonly frequencyHz?: number
  readonly q?: number
  readonly thresholdDb?: number
  readonly maxReductionDb?: number
  readonly attackMs?: number
  readonly releaseMs?: number
}

export interface LoudnessNormalizerConfigCommand {
  readonly enabled?: boolean
  readonly targetLufs?: number
  readonly truePeakLimitDbtp?: number
  readonly measuredLufs?: number | null
  readonly measuredTruePeakDbtp?: number | null
}

export interface ChannelStripDspCommand {
  readonly bypass?: boolean
  readonly order?: readonly DspProcessorKindName[]
  readonly voiceIsolation?: VoiceIsolationConfigCommand
  readonly parametricEq?: ParametricEqConfigCommand
  readonly compressor?: CompressorConfigCommand
  readonly limiter?: LimiterConfigCommand
  readonly noiseGate?: NoiseGateConfigCommand
  readonly deEsser?: DeEsserConfigCommand
  readonly loudnessNormalizer?: LoudnessNormalizerConfigCommand
}

export interface ChannelStripDspPatchCommand {
  readonly bypass?: boolean
  readonly order?: readonly DspProcessorKindName[]
  readonly voiceIsolation?: VoiceIsolationConfigCommand
  readonly parametricEq?: ParametricEqConfigCommand
  readonly compressor?: CompressorConfigCommand
  readonly limiter?: LimiterConfigCommand
  readonly noiseGate?: NoiseGateConfigCommand
  readonly deEsser?: DeEsserConfigCommand
  readonly loudnessNormalizer?: LoudnessNormalizerConfigCommand
}

export type AudioPluginFormatName = 'clap' | 'vst3' | 'audioUnit' | 'builtinTest'

export interface AudioPluginSlotCommand {
  readonly id: string
  readonly pluginId: string
  readonly name: string
  readonly format: AudioPluginFormatName
  readonly path?: string
  readonly bypassed?: boolean
  readonly reportedLatencySamples?: number
  readonly parameters?: Readonly<Record<string, number>>
}

export type AutomationLaneName = 'volume' | 'pan'

export interface AutomationPointCommand {
  readonly frame: number
  readonly value: number
  readonly easing?: string
}

/**
 * One track a multichannel clip plays on: one 0-based source channel (mono) or two (left, right). The
 * first target keeps an audio item in place; a video item mutes its embedded audio and every target
 * becomes a new audio item (`newItemId`, or a generated id). A missing track is created.
 */
export interface ChannelTargetCommand {
  readonly channels: readonly number[]
  readonly trackId: string
  readonly newItemId?: string
}

export type AudioEditorCommand =
  | {
      readonly op: 'setAudioBusState'
      readonly composition_id?: string | null
      readonly master_bus_db?: number | null
      readonly bus_audio_eq_json?: string | null
    }
  | {
      readonly op: 'addAudioBus'
      readonly id: string
      readonly name?: string | null
      readonly volume?: number | null
      readonly output_bus_id?: string | null
    }
  | { readonly op: 'removeAudioBus'; readonly id: string }
  | {
      /** A root track or a submix bus; `output_bus_id: null` routes to the master, absent leaves it. */
      readonly op: 'updateMixerStrip'
      readonly strip_id: string
      readonly name?: string | null
      readonly volume?: number | null
      readonly pan?: number | null
      readonly muted?: boolean | null
      readonly solo?: boolean | null
      readonly output_bus_id?: string | null
    }
  | {
      readonly op: 'setAudioSend'
      readonly strip_id: string
      readonly bus_id: string
      readonly level_db?: number | null
      readonly pre_fader?: boolean | null
    }
  | { readonly op: 'removeAudioSend'; readonly strip_id: string; readonly bus_id: string }
  | {
      /** Replaces a whole lane; frames are root timeline frames, volume in dB, pan from -1 to 1. */
      readonly op: 'setAutomation'
      readonly strip_id: string
      readonly lane: AutomationLaneName
      readonly keyframes: readonly AutomationPointCommand[]
    }
  | {
      /** Writes a touch pass: `[frame, value]` pairs in frame order, thinned, joined to the lane around them. */
      readonly op: 'recordAutomation'
      readonly strip_id: string
      readonly lane: AutomationLaneName
      readonly points: readonly (readonly [number, number])[]
      readonly guard_frames?: number | null
    }
  | {
      readonly op: 'mapClipChannels'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly targets: readonly ChannelTargetCommand[]
    }
  | {
      readonly op: 'setStripDsp'
      readonly strip_id: string
      readonly dsp: ChannelStripDspCommand
    }
  | {
      readonly op: 'updateStripDsp'
      readonly strip_id: string
      readonly patch: ChannelStripDspPatchCommand
    }
  | {
      readonly op: 'bypassStripDsp'
      readonly strip_id: string
      readonly bypass: boolean
      readonly processor?: DspProcessorKindName | null
    }
  | {
      readonly op: 'reorderStripDsp'
      readonly strip_id: string
      readonly order: readonly DspProcessorKindName[]
    }
  | {
      readonly op: 'normalizeStripLoudness'
      readonly strip_id: string
      readonly target_lufs: number
      readonly measured_lufs: number
      readonly true_peak_limit_dbtp?: number | null
      readonly measured_true_peak_dbtp?: number | null
    }
  | {
      readonly op: 'addAudioPlugin'
      readonly strip_id: string
      readonly slot: AudioPluginSlotCommand
      readonly index?: number | null
    }
  | {
      readonly op: 'removeAudioPlugin'
      readonly strip_id: string
      readonly slot_id: string
    }
  | {
      readonly op: 'bypassAudioPlugin'
      readonly strip_id: string
      readonly slot_id: string
      readonly bypassed: boolean
    }
  | {
      readonly op: 'setAudioPluginParam'
      readonly strip_id: string
      readonly slot_id: string
      readonly param_id: number
      readonly value: number
    }
  | {
      readonly op: 'reorderAudioPlugins'
      readonly strip_id: string
      readonly order: readonly string[]
    }
