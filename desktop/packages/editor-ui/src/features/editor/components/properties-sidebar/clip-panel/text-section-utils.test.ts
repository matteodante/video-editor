import { describe, expect, it } from 'vitest'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TextItem } from '@/types/timeline'
import { editTextLine, fillPresetWithOwnText, getSharedTextLine } from './text-section-utils'

function title(text: string, overrides: Partial<TextItem> = {}): TextItem {
  return {
    id: text,
    type: 'text',
    trackId: 't1',
    from: 0,
    durationInFrames: 30,
    label: text,
    text,
    fontSize: 40,
    textSpans: text.split('\n').map((line) => ({ text: line, color: '#ffffff' })),
    ...overrides,
  } as TextItem
}

describe('editing one line of several titles', () => {
  it('changes one field and leaves each title its own text and styles', () => {
    const red = title('SMOOTH.', { textSpans: [{ text: 'SMOOTH.', color: '#ff0000' }] })
    expect(editTextLine(red, 0, { fontFamily: 'Anton' })).toEqual({
      text: 'SMOOTH.',
      textSpans: [{ text: 'SMOOTH.', color: '#ff0000', fontFamily: 'Anton' }],
    })
  })

  it('stores the size of a one-line title on the title', () => {
    const sized = title('SMOOTH.', { textSpans: [{ text: 'SMOOTH.', fontSize: 30 }] })
    const updates = editTextLine(sized, 0, { fontSize: 90 })
    expect(updates?.fontSize).toBe(90)
    expect(updates?.textSpans?.[0]?.fontSize).toBeUndefined()
    expect(editTextLine(title('ONE\nTWO'), 1, { fontSize: 90 })?.textSpans?.[1]?.fontSize).toBe(90)
  })

  it('leaves the size on the only line when it hides the animated size of the title', () => {
    const animated = {
      itemId: 'SMOOTH.',
      properties: [{ property: 'fontSize', keyframes: [{ id: 'k', frame: 0, value: 40 }] }],
    } as unknown as ItemKeyframes
    const sized = title('SMOOTH.', { textSpans: [{ text: 'SMOOTH.', fontSize: 30 }] })
    const updates = editTextLine(sized, 0, { fontSize: 90 }, animated)
    expect(updates?.textSpans?.[0]?.fontSize).toBe(90)
    expect(updates).not.toHaveProperty('fontSize')
  })

  it('changes nothing in a title without that line or that already looks like that', () => {
    expect(editTextLine(title('ONE'), 1, { color: '#000000' })).toBeNull()
    expect(editTextLine(title('ONE'), 0, { color: '#ffffff' })).toBeNull()
    expect(editTextLine(title('ONE'), 0, { fontSize: 40 })).toBeNull()
    expect(editTextLine(title('ONE'), 0, {})).toBeNull()
  })

  it('leaves label sync to Rust so custom user names are preserved', () => {
    const named = title('ONE', { label: 'Opening' })
    expect(editTextLine(named, 0, { color: '#000000' })).not.toHaveProperty('label')
    expect(editTextLine(named, 0, { text: 'TWO' })).not.toHaveProperty('label')
  })

  it('shows a value only where the titles agree', () => {
    const line = getSharedTextLine([title('ONE'), title('TWO', { fontSize: 60 })], 0)
    expect(line).toMatchObject({ text: undefined, fontSize: undefined, fontWeight: 'normal' })
    const black = title('B', { textSpans: [{ text: 'B', color: '#000000' }] })
    const styled = getSharedTextLine([title('A', { underline: true }), black], 0)
    expect(styled).toMatchObject({ color: undefined, isUnderline: undefined, isItalic: false })
  })
})

describe('fillPresetWithOwnText', () => {
  it('keeps the words of the title in every layout', () => {
    const lines = (...texts: string[]) => ({ textSpans: texts.map((text) => ({ text })) })
    expect(fillPresetWithOwnText(title('MINE'), { text: 'Sample' }).text).toBe('MINE')
    expect(fillPresetWithOwnText(title('MINE'), lines('Name', 'Role')).text).toBe('MINE\nRole')
    expect(fillPresetWithOwnText(title('MINE'), lines('Tag', 'Title', 'Sub')).text).toBe('Tag\nMINE\nSub')
    expect(fillPresetWithOwnText(title('A\nB\nC'), lines('Name', 'Role')).text).toBe('A\nB\nC')
  })
})
