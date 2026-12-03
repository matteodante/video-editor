import type { BlendMode } from './blend-modes'

export const BLEND_MODE_CSS: Record<BlendMode, React.CSSProperties['mixBlendMode']> = {
  normal: 'normal',
  dissolve: 'normal',
  darken: 'darken',
  multiply: 'multiply',
  'color-burn': 'color-burn',
  'linear-burn': 'color-burn',
  lighten: 'lighten',
  screen: 'screen',
  'color-dodge': 'color-dodge',
  'linear-dodge': 'color-dodge',
  overlay: 'overlay',
  'soft-light': 'soft-light',
  'hard-light': 'hard-light',
  'vivid-light': 'hard-light',
  'linear-light': 'hard-light',
  'pin-light': 'hard-light',
  'hard-mix': 'hard-light',
  difference: 'difference',
  exclusion: 'exclusion',
  subtract: 'exclusion',
  divide: 'normal',
  hue: 'hue',
  saturation: 'saturation',
  color: 'color',
  luminosity: 'luminosity',
}

const BLEND_MODE_COMPOSITE_OP: Record<BlendMode, GlobalCompositeOperation> = {
  normal: 'source-over',
  dissolve: 'source-over',
  darken: 'darken',
  multiply: 'multiply',
  'color-burn': 'color-over' as GlobalCompositeOperation,
  'linear-burn': 'source-over',
  lighten: 'lighten',
  screen: 'screen',
  'color-dodge': 'source-over',
  'linear-dodge': 'lighter',
  overlay: 'overlay',
  'soft-light': 'source-over',
  'hard-light': 'hard-light',
  'vivid-light': 'source-over',
  'linear-light': 'source-over',
  'pin-light': 'source-over',
  'hard-mix': 'source-over',
  difference: 'difference',
  exclusion: 'exclusion',
  subtract: 'source-over',
  divide: 'source-over',
  hue: 'hue',
  saturation: 'saturation',
  color: 'color',
  luminosity: 'luminosity',
}

export function getCompositeOperation(mode: BlendMode): GlobalCompositeOperation {
  const op = BLEND_MODE_COMPOSITE_OP[mode]
  if (op === ('color-over' as GlobalCompositeOperation)) return 'source-over'
  return op
}
