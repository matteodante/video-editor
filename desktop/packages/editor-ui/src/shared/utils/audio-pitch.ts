export interface AudioPitchFieldSource {
  audioPitchSemitones?: number
  audioPitchCents?: number
}

export const AUDIO_PITCH_SEMITONES_MIN = -12
export const AUDIO_PITCH_SEMITONES_MAX = 12
export const AUDIO_PITCH_CENTS_MIN = -100
export const AUDIO_PITCH_CENTS_MAX = 100

export function clampAudioPitchSemitones(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.max(AUDIO_PITCH_SEMITONES_MIN, Math.min(AUDIO_PITCH_SEMITONES_MAX, Math.round(value)))
}

export function clampAudioPitchCents(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.max(AUDIO_PITCH_CENTS_MIN, Math.min(AUDIO_PITCH_CENTS_MAX, Math.round(value)))
}

export function getAudioPitchShiftSemitones(source?: AudioPitchFieldSource | null): number {
  if (!source) return 0
  return (
    clampAudioPitchSemitones(source.audioPitchSemitones ?? 0) +
    clampAudioPitchCents(source.audioPitchCents ?? 0) / 100
  )
}

