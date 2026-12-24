import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  MERGE_PATHS_MODES,
  OFFSET_LINE_JOINS,
  PATH_POINT_KINDS,
  REPEATER_COMPOSITE_ORDERS,
  SHAPE_MODIFIER_KINDS,
} from './types'

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/shapes.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function shapesPartial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) => path.endsWith(`/partials/${lang}/shapes.json`))?.[1]
    .default
}

const KEYS = [
  'shapes.autoOrient.title',
  'shapes.autoOrient.off',
  'shapes.autoOrient.alongPath',
  'shapes.autoOrient.towardsCamera',
  'shapes.autoOrient.towardsPointOfInterest',
  'shapes.modifiers.title',
  'shapes.modifiers.add',
  'shapes.modifiers.empty',
  'shapes.modifiers.toggle',
  'shapes.modifiers.moveUp',
  'shapes.modifiers.moveDown',
  'shapes.modifiers.remove',
  ...SHAPE_MODIFIER_KINDS.map((k) => `shapes.modifiers.kinds.${k}`),
  'shapes.common.points',
  ...PATH_POINT_KINDS.map((k) => `shapes.common.pointKinds.${k}`),
  'shapes.repeater.copies',
  'shapes.repeater.offset',
  'shapes.repeater.positionX',
  'shapes.repeater.positionY',
  'shapes.repeater.scale',
  'shapes.repeater.rotation',
  'shapes.repeater.startOpacity',
  'shapes.repeater.endOpacity',
  'shapes.repeater.composite',
  ...REPEATER_COMPOSITE_ORDERS.map((k) => `shapes.repeater.composites.${k}`),
  'shapes.wigglePaths.size',
  'shapes.wigglePaths.detail',
  'shapes.wigglePaths.wigglesPerSecond',
  'shapes.wigglePaths.correlation',
  'shapes.wigglePaths.temporalPhase',
  'shapes.wigglePaths.spatialPhase',
  'shapes.wigglePaths.seed',
  'shapes.zigZag.size',
  'shapes.zigZag.ridgesPerSegment',
  'shapes.roundCorners.radius',
  'shapes.offsetPaths.amount',
  'shapes.offsetPaths.lineJoin',
  'shapes.offsetPaths.miterLimit',
  ...OFFSET_LINE_JOINS.map((k) => `shapes.offsetPaths.joins.${k}`),
  'shapes.mergePaths.mode',
  ...MERGE_PATHS_MODES.map((k) => `shapes.mergePaths.modes.${k}`),
  'shapes.graph.graphMode',
  'shapes.graph.valueGraph',
  'shapes.graph.speedGraph',
  'shapes.graph.inSpeed',
  'shapes.graph.inInfluence',
  'shapes.graph.outSpeed',
  'shapes.graph.outInfluence',
  'shapes.graph.breakHandles',
  'shapes.graph.lockHandles',
  'shapes.graph.handlesLocked',
  'shapes.graph.handlesBroken',
  'shapes.graph.copyEase',
  'shapes.graph.pasteEase',
  'shapes.graph.easeCopied',
  'shapes.graph.easePasted',
  'shapes.graph.emptySpeedState',
]

describe('shape operators and graph parity locales', () => {
  it('every supported language ships a shapes.json matching the English key tree', () => {
    const english = keyPaths(shapesPartial('en'))
    expect(english.length).toBeGreaterThanOrEqual(KEYS.length)
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(shapesPartial(lang), lang).toBeDefined()
      expect(keyPaths(shapesPartial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s translates every shape operator and graph key', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
  })
})
