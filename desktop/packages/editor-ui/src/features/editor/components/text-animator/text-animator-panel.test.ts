import { describe, expect, it } from 'vitest'
import { getAnimatablePropertiesForItem } from '@/features/editor/deps/keyframes'
import { setTextSpanLayout } from '../properties-sidebar/clip-panel/text-lines'
import { clampTransitionBezier } from '../properties-sidebar/transition-panel/transition-bezier-popover'
import type { TextItem } from '@/types/timeline'
import deLocale from '@/i18n/locales/partials/de/text-animator.json'
import enLocale from '@/i18n/locales/partials/en/text-animator.json'
import esLocale from '@/i18n/locales/partials/es/text-animator.json'
import frLocale from '@/i18n/locales/partials/fr/text-animator.json'
import itLocale from '@/i18n/locales/partials/it/text-animator.json'
import jaLocale from '@/i18n/locales/partials/ja/text-animator.json'
import koLocale from '@/i18n/locales/partials/ko/text-animator.json'
import ptBrLocale from '@/i18n/locales/partials/pt-BR/text-animator.json'
import trLocale from '@/i18n/locales/partials/tr/text-animator.json'
import zhLocale from '@/i18n/locales/partials/zh/text-animator.json'
import {
  addAnimatorProperty,
  applyChangedFields,
  buildTextPathSvgD,
  collectAnimatorKeyframeProperties,
  createDefaultRangeSelector,
  createDefaultTextAnimator,
  createDefaultTextPath,
  createDefaultWigglySelector,
  insertTextPathMidpoint,
  moveAnimatorInList,
  removeAnimatorProperty,
  removeTextPathVertex,
  textAnimatorPropertyKey,
  textSelectorParamKey,
  updateSelectorInAnimator,
} from './text-animator-model'

function collectLeafKeys(obj: Record<string, unknown>, prefix = ''): string[] {
  const keys: string[] = []
  for (const [k, v] of Object.entries(obj)) {
    const path = prefix ? `${prefix}.${k}` : k
    if (typeof v === 'object' && v !== null && !Array.isArray(v)) {
      keys.push(...collectLeafKeys(v as Record<string, unknown>, path))
    } else {
      keys.push(path)
    }
  }
  return keys.sort()
}

function readLeaf(obj: Record<string, unknown>, dotted: string): unknown {
  return dotted.split('.').reduce<unknown>((acc, part) => {
    if (typeof acc === 'object' && acc !== null) {
      return (acc as Record<string, unknown>)[part]
    }
    return undefined
  }, obj)
}

describe('text-animator-model', () => {
  it('creates unique animator and selector ids and reorders stack cleanly', () => {
    const a1 = createDefaultTextAnimator([], 'Animator 1')
    const a2 = createDefaultTextAnimator([a1], 'Animator 2')
    const a3 = createDefaultTextAnimator([a1, a2], 'Animator 3')
    expect(new Set([a1.id, a2.id, a3.id]).size).toBe(3)
    expect(a1.selectors).toHaveLength(1)
    expect(a1.selectors[0]?.type).toBe('range')

    const movedDown = moveAnimatorInList([a1, a2, a3], 0, 1)
    expect(movedDown.map((a) => a.id)).toEqual([a2.id, a1.id, a3.id])

    const movedUp = moveAnimatorInList(movedDown, 2, -1)
    expect(movedUp.map((a) => a.id)).toEqual([a2.id, a3.id, a1.id])

    // Out-of-bounds move is a safe no-op
    expect(moveAnimatorInList([a1, a2], 0, -1).map((a) => a.id)).toEqual([a1.id, a2.id])
  })

  it('adds and removes animator properties and generates canonical keyframe keys', () => {
    let anim = createDefaultTextAnimator([], 'Bounce')
    anim = addAnimatorProperty(anim, 'blur')
    anim = addAnimatorProperty(anim, 'fillColor')
    expect(anim.properties.blur).toBe(8)
    expect(anim.properties.fillColor).toBe('#ff9500')

    anim = removeAnimatorProperty(anim, 'opacity')
    expect(anim.properties.opacity).toBeUndefined()

    const wiggly = createDefaultWigglySelector(anim.selectors.map((s) => s.id))
    const withWiggly = { ...anim, selectors: [...anim.selectors, wiggly] }
    const updated = updateSelectorInAnimator(withWiggly, wiggly.id, (sel) =>
      sel.type === 'wiggly' ? { ...sel, wigglesPerSecond: 4.5 } : sel,
    )
    const found = updated.selectors.find((s) => s.id === wiggly.id)
    expect(found?.type === 'wiggly' ? found.wigglesPerSecond : null).toBe(4.5)

    const keys = collectAnimatorKeyframeProperties(updated)
    expect(keys).toContain(textAnimatorPropertyKey(updated.id, 'blur'))
    expect(keys).toContain(textSelectorParamKey(updated.id, 'range-1', 'start'))
    expect(keys).toContain(textSelectorParamKey(updated.id, wiggly.id, 'wigglesPerSecond'))

    // Keyframe panel lists text animator & selector scalar lanes before any keyframe exists.
    const textClip: TextItem = {
      id: 'txt-1',
      type: 'text',
      trackId: 't1',
      from: 0,
      durationInFrames: 90,
      label: 'Title',
      text: 'Hello World',
      color: '#ffffff',
      textSpans: [{ text: 'Hello ' }, { text: 'World' }],
      textAnimators: [updated],
    }
    const animProps = getAnimatablePropertiesForItem(textClip)
    expect(animProps).toContain(textAnimatorPropertyKey(updated.id, 'opacity'))
    expect(animProps).toContain(textSelectorParamKey(updated.id, 'range-1', 'start'))
    expect(animProps).toContain(textSelectorParamKey(updated.id, wiggly.id, 'wigglesPerSecond'))
    expect(animProps).not.toContain(textAnimatorPropertyKey(updated.id, 'fillColor'))

    // Inline spanLayout joins parts without newlines.
    const inlineUpdate = setTextSpanLayout(textClip, 'inline')
    expect(inlineUpdate?.spanLayout).toBe('inline')
    expect(inlineUpdate?.text).toBe('Hello World')

    // Transition bezier clamps x1/x2 to 0..1.
    expect(clampTransitionBezier({ x1: -0.5, y1: 1.5, x2: 1.8, y2: -2 })).toEqual({
      x1: 0,
      y1: 1.5,
      x2: 1,
      y2: -1,
    })
  })

  it('subdivides and removes TextPath vertices and builds valid SVG cubic curves', () => {
    const base = createDefaultTextPath()
    expect(base.vertices).toHaveLength(2)

    const subdivided = insertTextPathMidpoint(base, 0)
    expect(subdivided.vertices).toHaveLength(3)
    // De Casteljau midpoint on symmetric arch sits at x = 0.5 and above y = 0.72
    const mid = subdivided.vertices[1]
    expect(mid?.position[0]).toBeCloseTo(0.5, 5)
    expect(mid?.position[1] ?? 1).toBeLessThan(0.5)

    const d = buildTextPathSvgD(subdivided.vertices, false, ([x, y]) => [x * 400, y * 200])
    expect(d.startsWith('M ')).toBe(true)
    expect(d.match(/C /g)?.length).toBe(2)

    const closedD = buildTextPathSvgD(subdivided.vertices, true, ([x, y]) => [x * 400, y * 200])
    expect(closedD.endsWith(' Z')).toBe(true)
    expect(closedD.match(/C /g)?.length).toBe(3)

    // Removing vertex brings count back to 2, and cannot drop below 2
    const trimmed = removeTextPathVertex(subdivided, 1)
    expect(trimmed.vertices).toHaveLength(2)
    expect(removeTextPathVertex(trimmed, 0).vertices).toHaveLength(2)

    // Default range selector sanity
    const r = createDefaultRangeSelector(['range-1'])
    expect(r.id).toBe('range-2')
  })

  it('keeps 100% key parity and non-empty translations across all 10 locales', () => {
    const locales: Record<string, Record<string, unknown>> = {
      de: deLocale,
      en: enLocale,
      es: esLocale,
      fr: frLocale,
      it: itLocale,
      ja: jaLocale,
      ko: koLocale,
      'pt-BR': ptBrLocale,
      tr: trLocale,
      zh: zhLocale,
    }
    const enKeys = collectLeafKeys(enLocale)
    expect(enKeys.length).toBeGreaterThan(50)

    for (const [lang, tree] of Object.entries(locales)) {
      const langKeys = collectLeafKeys(tree)
      expect(langKeys, `locale ${lang} key parity with en`).toEqual(enKeys)
      for (const key of enKeys) {
        const val = readLeaf(tree, key)
        expect(typeof val === 'string' && val.trim().length > 0, `${lang}:${key} non-empty`).toBe(
          true,
        )
      }
    }
  })
})

describe('applyChangedFields', () => {
  const animator = (...starts: number[]) => ({
    ...createDefaultTextAnimator([], 'Animator'),
    id: `animator-${starts.join('-')}`,
    selectors: starts.map((start) => ({ ...createDefaultRangeSelector(), id: `s${start}`, start })),
  })
  const starts = (value: { selectors: readonly unknown[] }) =>
    value.selectors.map((selector) => (selector as { start: number }).start)

  it('changes one field of another clip and keeps the rest of it', () => {
    const [mine, theirs] = [animator(0), animator(40)]
    const edited = { ...mine, properties: { ...mine.properties, blur: 8 } }
    const result = applyChangedFields(theirs, mine, edited)
    expect(result.id).toBe(theirs.id)
    expect(result.properties.blur).toBe(8)
    expect(starts(result)).toEqual([40])
  })

  it('adds and removes a selector without taking the ones only the other clip has', () => {
    const [mine, theirs] = [animator(0, 10), animator(40, 50, 60)]
    const added = { ...mine, selectors: [...mine.selectors, { ...createDefaultRangeSelector(), id: 's99', start: 99 }] }
    expect(starts(applyChangedFields(theirs, mine, added))).toEqual([40, 50, 60, 99])
    const removed = { ...mine, selectors: mine.selectors.slice(1) }
    expect(starts(applyChangedFields(theirs, mine, removed))).toEqual([50, 60])
  })

  it('renames an added selector when the other clip already has one of that name', () => {
    const list = (...ids: string[]) => ({
      ...animator(),
      selectors: ids.map((id) => ({ ...createDefaultRangeSelector(), id })),
    })
    const result = applyChangedFields(
      list('range-1', 'range-2'),
      list('range-1'),
      list('range-1', 'range-2'),
    )
    expect(result.selectors.map((selector) => selector.id)).toEqual(['range-1', 'range-2', 'range-3'])
    const twoAtOnce = applyChangedFields(
      list('range-1', 'range-2', 'range-3'),
      list('range-1'),
      list('range-1', 'range-2', 'range-3'),
    )
    expect(new Set(twoAtOnce.selectors.map((selector) => selector.id)).size).toBe(5)
  })
})
