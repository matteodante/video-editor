export { evaluateGlyphMotion, getActiveTextMotionSlot, isTextMotionActive } from './evaluate'
export type { GlyphMotionState } from './evaluate'

export { segmentTextUnits } from './segment-units'
export type { TextUnitSegmentation } from './segment-units'

export {
  getTextMotionPreset,
  createTextMotionEffect,
  TEXT_MOTION_IN_PRESETS,
  TEXT_MOTION_OUT_PRESETS,
  TEXT_MOTION_LOOP_PRESETS,
} from './text-motion-presets'
export type { TextMotionPreset } from './text-motion-presets'
