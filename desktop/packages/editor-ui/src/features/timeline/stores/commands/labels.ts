import { i18n } from '@/i18n'
import type { TimelineCommand } from './types'

const TRANSFORM_LABELS: Record<string, string> = {
  move: 'move',
  resize: 'resize',
  rotate: 'rotate',
  opacity: 'opacity',
  corner_radius: 'cornerRadius',
}

/** The first pattern that fits names the edit; the order matters where one name holds two of the words. */
const LABEL_PATTERNS: ReadonlyArray<readonly [RegExp, string]> = [
  [/SILENCE|FILLER|TRANSCRIPT|PAUSES/, 'transcriptCut'],
  [/KEYFRAME|EASE_CURVE|PRESET|MOTION_MODIFIERS|EXPRESSION|PROPERTY_LINK/, 'animation'],
  [/MULTICAM/, 'multicam'],
  [/MARKER/, 'markers'],
  [/IN_POINT|OUT_POINT/, 'inOut'],
  [/CAMERA/, 'camera'],
  [/SCENE3D|LIGHT_3D|MATERIAL|EXTRUSION|AUTO_ORIENT/, 'scene3d'],
  [/POINT_TRACK|PLANAR_TRACK|MASK_TRACK/, 'tracking'],
  [/SPEED|RATE_STRETCH|TIME_REMAP|SMOOTH_EDIT|REVERSE|FREEZE/, 'speed'],
  [/TRANSITION/, 'transition'],
  [/TEXT/, 'text'],
  [/LOOK|GRADE|COLOR_PROFILE/, 'color'],
  [
    /AUDIO|MIXER|BUS|_EQ|_DB|VOLUME|MUTE|SOLO|COMPRESSOR|LIMITER|NOISE_GATE|DE_ESSER|VOICE|LOUDNESS|DSP|PULSE/,
    'audio',
  ],
  [/EFFECT|LAYER_STYLE|MOTION_BLUR|PARTICLE/, 'effects'],
  [/MASK|MATTE|SHAPE|VECTOR/, 'mask'],
  [/PROJECT_META|CANVAS/, 'projectSettings'],
  [/PRE_COMP|COMPOUND|COMPOSI|SEQUENCE/, 'composition'],
  [/SPLIT/, 'split'],
  [/JOIN/, 'join'],
  [/TRIM|ROLLING|RIPPLE_EDIT|SLIP|SLIDE/, 'trim'],
  [/^(UN)?LINK/, 'link'],
  [/CLOSE_GAP/, 'closeGap'],
  [/^(REMOVE|DELETE|RIPPLE_DELETE|CLEAR)/, 'delete'],
  [/DUPLICATE/, 'duplicate'],
  [/^(ADD|INSERT|IMPORT)/, 'add'],
  [/MOVE|TRANSFORM|BENTO/, 'move'],
  [/TRACK/, 'track'],
]

/** What an edit is called in "Undo: …", in the person's language. */
export function formatTimelineCommandLabel(command: TimelineCommand): string {
  const operation = command.payload?.operation
  const key =
    (typeof operation === 'string' && /^UPDATE_TRANSFORMS?$/.test(command.type)
      ? TRANSFORM_LABELS[operation]
      : undefined) ??
    LABEL_PATTERNS.find(([pattern]) => pattern.test(command.type))?.[1] ??
    'edit'
  return i18n.t(`timeline.undoLabels.${key}`)
}
