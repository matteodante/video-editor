import { useVideoConfig as useCustomVideoConfig } from '@/_legacy/runtime/composition-runtime/deps/player'
import { useBridgedIsPlaying } from '@/_legacy/runtime/composition-runtime/deps/player'

export function useVideoConfig() {
  return useCustomVideoConfig()
}

export function useIsPlaying(): boolean {
  return useBridgedIsPlaying()
}
