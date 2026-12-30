import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { ShapeModifierInspector } from './shape-modifier-inspector'
import {
  SHAPE_MODIFIER_KINDS,
  addShapeModifier,
  createDefaultShapeModifier,
  moveShapeModifier,
  normalizeShapeModifier,
  removeShapeModifier,
  toggleShapeModifier,
  updateShapeModifier,
  type ShapeModifierEntry,
} from './types'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, options?: Record<string, unknown>) =>
    options?.defaultValue ? String(options.defaultValue) : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

describe('ShapeModifierInspector & stack helpers', () => {
  it('supports adding, reordering, toggling, normalizing, and removing all 6 operators', () => {
    let stack: ShapeModifierEntry[] = []
    for (const kind of SHAPE_MODIFIER_KINDS) {
      stack = addShapeModifier(stack, kind, `id-${kind}`)
    }
    expect(stack.map((m) => m.kind)).toEqual([...SHAPE_MODIFIER_KINDS])

    stack = moveShapeModifier(stack, 'id-mergePaths', 'up')
    expect(stack[4]?.id).toBe('id-mergePaths')
    expect(stack[5]?.id).toBe('id-offsetPaths')

    stack = toggleShapeModifier(stack, 'id-repeater', false)
    expect(stack[0]?.enabled).toBe(false)

    stack = updateShapeModifier(stack, 'id-repeater', (entry) => ({
      ...(entry as Extract<ShapeModifierEntry, { kind: 'repeater' }>),
      copies: 9999,
      startOpacity: 140,
      endOpacity: -10,
    }))
    const rep = stack[0] as Extract<ShapeModifierEntry, { kind: 'repeater' }>
    expect(rep.copies).toBe(512)
    expect(rep.startOpacity).toBe(100)
    expect(rep.endOpacity).toBe(0)

    const clampedOffset = normalizeShapeModifier({
      ...createDefaultShapeModifier('offsetPaths', 'off-1'),
      miterLimit: 0.1,
    } as Extract<ShapeModifierEntry, { kind: 'offsetPaths' }>) as Extract<
      ShapeModifierEntry,
      { kind: 'offsetPaths' }
    >
    expect(clampedOffset.miterLimit).toBe(1)

    stack = removeShapeModifier(stack, 'id-zigZag')
    expect(stack.some((m) => m.id === 'id-zigZag')).toBe(false)
  })

  it('keeps the operator picker closed until Add Modifier is pressed', () => {
    const html = renderToStaticMarkup(
      <ShapeModifierInspector
        modifiers={[]}
        onModifiersChange={() => {}}
      />,
    )
    expect(html).toContain('data-testid="shape-modifier-inspector"')
    expect(html).toContain('data-testid="shape-modifiers-empty"')
    for (const kind of SHAPE_MODIFIER_KINDS) {
      expect(html).not.toContain(`data-testid="add-modifier-${kind}"`)
    }
  })

  it('renders controls for every stacked operator card', () => {
    const stack = SHAPE_MODIFIER_KINDS.map((kind) => createDefaultShapeModifier(kind, `m-${kind}`))
    const html = renderToStaticMarkup(
      <ShapeModifierInspector
        modifiers={stack}
        onModifiersChange={() => {}}
      />,
    )
    expect(html).toContain('data-testid="shape-modifiers-list"')
    expect(html).toContain('data-testid="repeater-copies-m-repeater"')
    expect(html).toMatch(/<input [^>]*data-testid="repeater-copies-m-repeater-value"[^>]*value="3"/)
    const disabled = renderToStaticMarkup(
      <ShapeModifierInspector modifiers={toggleShapeModifier(stack, 'm-repeater', false)} onModifiersChange={() => {}} />,
    )
    expect(disabled).toMatch(/<input [^>]*data-testid="repeater-copies-m-repeater-value"[^>]*disabled/)
    expect(html).toContain('data-testid="wiggle-correlation-m-wigglePaths"')
    expect(html).toContain('data-testid="zigzag-ridges-m-zigZag"')
    expect(html).toContain('data-testid="round-corners-radius-m-roundCorners"')
    expect(html).toContain('data-testid="offset-amount-m-offsetPaths"')
    expect(html).toContain('data-testid="merge-mode-m-mergePaths-subtract"')
  })
})
