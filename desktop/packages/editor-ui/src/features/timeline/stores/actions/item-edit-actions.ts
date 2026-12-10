export type { RemoveSilenceResult } from './edit/range-removal-actions'
export {
  removeSilenceFromItems,
  removeFillerWordsFromItems,
  removeTranscriptRangesFromItems,
} from './edit/range-removal-actions'
export {
  trimItemStart,
  trimItemEnd,
  trimItemBreakingTransition,
  rippleTrimItem,
  rollingTrimItems,
  slipItem,
  slideItem,
  isSpeedCurveTrimBlocked,
  warnSpeedCurveTrimRefused,
} from './edit/trim-actions'
export { splitItem, splitAllItemsAtFrame, splitItemAtFrames } from './edit/split-actions'
export { joinItems } from './edit/join-actions'
export {
  rateStretchItemWithoutHistory,
  rateStretchItem,
  resetSpeedWithRipple,
} from './edit/rate-stretch-actions'
export { insertFreezeFrame } from './edit/freeze-frame-actions'
