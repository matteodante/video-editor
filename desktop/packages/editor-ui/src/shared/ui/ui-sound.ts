import { playSound, VOICES, type SoundToken, type VoiceName } from '@/_legacy/infrastructure/audio/ui-sound'
import { createLogger } from '@/shared/logging/logger'
import { usePlaybackStore } from '@/shared/state/playback'
import { useUiSoundStore } from '@/shared/state/ui-sound-store'

const log = createLogger('ui-sound')

export function emitUiSound(token: SoundToken): void {
  const { enabled, volume, voice } = useUiSoundStore.getState()
  if (!enabled || volume <= 0) return

  if (usePlaybackStore.getState().isPlaying) return

  const recipe = VOICES[voice]?.[token]
  if (!recipe) {
    log.warn('No recipe for token in active voice — sound skipped', { voice, token })
    return
  }

  playSound(token, recipe, volume)
}

export function previewUiSound(voice: VoiceName, token: SoundToken = 'confirm'): void {
  const { enabled, volume } = useUiSoundStore.getState()
  if (!enabled || volume <= 0) return
  const recipe = VOICES[voice]?.[token]
  if (!recipe) {
    log.warn('No recipe for token in previewed voice — preview skipped', { voice, token })
    return
  }
  playSound(`preview:${voice}`, recipe, volume)
}
