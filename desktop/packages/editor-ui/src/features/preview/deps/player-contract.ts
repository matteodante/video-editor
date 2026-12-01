/**
 * Single import seam for preview -> player dependencies.
 */

export type { PlayerRef } from '@/_legacy/runtime/player/contracts/preview'
export {
  AbsoluteFill,
  ClockBridgeProvider,
  getGlobalVideoSourcePool,
  HeadlessPlayer,
  PlayerEmitterProvider,
  useClock,
  useClockIsPlaying,
  useClockPlaybackRate,
  usePlayer,
  useVideoConfig,
  VideoConfigProvider,
} from '@/_legacy/runtime/player/contracts/preview'
