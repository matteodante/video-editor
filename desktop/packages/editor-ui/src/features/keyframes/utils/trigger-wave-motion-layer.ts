import type { AudioPulseModulation } from '@/types/effects'
import { clamp } from '@/shared/utils/math'

function mixPackedRgb(left: number, right: number, amount: number): number {
  const t = clamp(amount, 0, 1)
  const lr = (left >> 16) & 0xff
  const lg = (left >> 8) & 0xff
  const lb = left & 0xff
  const rr = (right >> 16) & 0xff
  const rg = (right >> 8) & 0xff
  const rb = right & 0xff
  return (
    (Math.round(lr + (rr - lr) * t) << 16) +
    (Math.round(lg + (rg - lg) * t) << 8) +
    Math.round(lb + (rb - lb) * t)
  )
}

function smoothstep(t: number): number {
  const x = clamp(t, 0, 1)
  return x * x * (3 - 2 * x)
}

function pulseEnvelope(progress: number): number {
  if (progress < 0.15) return smoothstep(progress / 0.15)
  return 1 - smoothstep((progress - 0.15) / 0.85)
}

export interface AudioPulseFrameValues {
  strength: number
  chroma: number
  phase: number
  glowColor: number
}

export function evaluateAudioPulseParams(
  modulation: AudioPulseModulation,
  relativeFrame: number,
): AudioPulseFrameValues | null {
  if (!modulation.enabled || modulation.beats.length === 0) return null

  const duration = Math.max(1, modulation.durationFrames)
  let bestPulse = 0
  let bestProgress = 0
  let bestAmplitude = 0
  let found = false

  for (const beat of modulation.beats) {
    const progress = (relativeFrame - beat.frame) / duration
    if (progress < 0 || progress >= 1) continue
    const pulse = pulseEnvelope(progress) * (0.5 + 0.5 * beat.amplitude)
    if (pulse > bestPulse) {
      bestPulse = pulse
      bestProgress = progress
      bestAmplitude = beat.amplitude
      found = true
    }
  }

  if (!found) {
    return { strength: 0, chroma: 0, phase: 0, glowColor: modulation.glowColorBase }
  }

  const accent = mixPackedRgb(modulation.glowColorBase, 0xffffff, 0.18 + 0.28 * bestAmplitude)
  return {
    strength: modulation.strength * bestPulse,
    chroma: modulation.chroma * (1 - bestProgress) * (0.5 + 0.5 * bestAmplitude),
    phase: bestProgress,
    glowColor: mixPackedRgb(modulation.glowColorBase, accent, smoothstep(bestPulse)),
  }
}
