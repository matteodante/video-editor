export type AudioEqCutSlopeDbPerOct = 6 | 12 | 18 | 24
export type AudioEqBand1Type = 'low-shelf' | 'peaking' | 'high-shelf' | 'high-pass'
export type AudioEqInnerBandType = 'low-shelf' | 'peaking' | 'high-shelf' | 'notch'
export type AudioEqBand6Type = 'low-pass' | 'low-shelf' | 'peaking' | 'high-shelf'

export interface AudioEqSettings {
  enabled?: boolean
  outputGainDb?: number
  band1Enabled?: boolean
  band1Type?: AudioEqBand1Type
  band1FrequencyHz?: number
  band1GainDb?: number
  band1Q?: number
  band1SlopeDbPerOct?: AudioEqCutSlopeDbPerOct
  lowCutEnabled?: boolean
  lowCutFrequencyHz?: number
  lowCutSlopeDbPerOct?: AudioEqCutSlopeDbPerOct
  lowEnabled?: boolean
  lowType?: AudioEqInnerBandType
  lowGainDb?: number
  lowFrequencyHz?: number
  lowQ?: number
  lowMidEnabled?: boolean
  lowMidType?: AudioEqInnerBandType
  lowMidGainDb?: number
  lowMidFrequencyHz?: number
  lowMidQ?: number
  midGainDb?: number
  highMidEnabled?: boolean
  highMidType?: AudioEqInnerBandType
  highMidGainDb?: number
  highMidFrequencyHz?: number
  highMidQ?: number
  highEnabled?: boolean
  highType?: AudioEqInnerBandType
  highGainDb?: number
  highFrequencyHz?: number
  highQ?: number
  band6Enabled?: boolean
  band6Type?: AudioEqBand6Type
  band6FrequencyHz?: number
  band6GainDb?: number
  band6Q?: number
  band6SlopeDbPerOct?: AudioEqCutSlopeDbPerOct
  highCutEnabled?: boolean
  highCutFrequencyHz?: number
  highCutSlopeDbPerOct?: AudioEqCutSlopeDbPerOct
}

export interface ResolvedAudioEqSettings {
  outputGainDb: number
  band1Enabled: boolean
  band1Type: AudioEqBand1Type
  band1FrequencyHz: number
  band1GainDb: number
  band1Q: number
  band1SlopeDbPerOct: AudioEqCutSlopeDbPerOct
  lowCutEnabled: boolean
  lowCutFrequencyHz: number
  lowCutSlopeDbPerOct: AudioEqCutSlopeDbPerOct
  lowEnabled: boolean
  lowType: AudioEqInnerBandType
  lowGainDb: number
  lowFrequencyHz: number
  lowQ: number
  lowMidEnabled: boolean
  lowMidType: AudioEqInnerBandType
  lowMidGainDb: number
  lowMidFrequencyHz: number
  lowMidQ: number
  midGainDb: number
  highMidEnabled: boolean
  highMidType: AudioEqInnerBandType
  highMidGainDb: number
  highMidFrequencyHz: number
  highMidQ: number
  highEnabled: boolean
  highType: AudioEqInnerBandType
  highGainDb: number
  highFrequencyHz: number
  highQ: number
  band6Enabled: boolean
  band6Type: AudioEqBand6Type
  band6FrequencyHz: number
  band6GainDb: number
  band6Q: number
  band6SlopeDbPerOct: AudioEqCutSlopeDbPerOct
  highCutEnabled: boolean
  highCutFrequencyHz: number
  highCutSlopeDbPerOct: AudioEqCutSlopeDbPerOct
}

/** One point of a mixer automation lane, in root timeline frames (no id: lanes are edited whole). */
export interface AudioAutomationPoint {
  frame: number
  value: number
  easing: import('./keyframe').EasingType
  easingConfig?: import('./keyframe').EasingConfig
}

/** A strip's automation: fader level in dB and pan from -1 (left) to 1 (right). */
export interface AudioAutomation {
  volume?: AudioAutomationPoint[]
  pan?: AudioAutomationPoint[]
}

/** A send from a mixer strip to a submix bus, before or after the strip's fader. */
export interface AudioSend {
  busId: string
  levelDb?: number
  preFader?: boolean
}

/** Where a track or bus goes in the mixer; an absent `outputBusId` is the master. */
export interface AudioRouting {
  pan?: number
  outputBusId?: string
  sends?: AudioSend[]
  automation?: AudioAutomation
}

/** A submix bus (`timeline.audioBuses`); its id never equals a track's. */
export interface AudioBus extends AudioRouting {
  id: string
  name?: string
  volume?: number
  muted?: boolean
}
