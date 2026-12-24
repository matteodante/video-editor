import { beforeEach, describe, expect, it } from 'vitest'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TextItem } from '@/types/timeline'
import { useItemsStore } from '@/features/editor/deps/timeline-store'
import { buildSpanLayout } from './text-section-utils'
import { addTextLine, changeTextLines, getLineSizeState, moveTextLine, removeTextLine } from './text-lines'

function title(id: string, lines: Array<[string, number?]>, overrides: Partial<TextItem> = {}): TextItem {
  return {
    id,
    type: 'text',
    trackId: 't1',
    from: 0,
    durationInFrames: 30,
    label: lines[0]?.[0] ?? '',
    text: lines.map(([text]) => text).join('\n'),
    fontSize: 40,
    color: '#ffffff',
    textSpans: lines.map(([text, fontSize]) => ({ text, ...(fontSize ? { fontSize } : {}) })),
    ...overrides,
  } as TextItem
}

const animatedSize = (itemId: string): ItemKeyframes =>
  ({
    itemId,
    properties: [{ property: 'fontSize', keyframes: [{ id: 'k', frame: 0, value: 40 }] }],
  }) as unknown as ItemKeyframes

describe('the lines of a title', () => {
  const three = title('a', [['ONE'], ['TWO', 90], ['THREE']])

  it('adds a line that looks like the last one, past three', () => {
    const updates = addTextLine(title('a', [['ONE'], ['TWO'], ['THREE', 20]]), 'FOUR')
    expect(updates.textSpans).toHaveLength(4)
    expect(updates.textSpans?.at(-1)).toEqual({ text: 'FOUR', fontSize: 20 })
    expect(updates.text).toBe('ONE\nTWO\nTHREE\nFOUR')
    expect(updates).not.toHaveProperty('label')
  })

  it('gives a plain title a second line without fixing the size of the first', () => {
    const plain = title('a', [], { text: 'ONE', textSpans: undefined })
    expect(addTextLine(plain, 'TWO').textSpans).toEqual([{ text: 'ONE' }, { text: 'TWO' }])
  })

  it('moves a line with its style, and names the clip after the new first line', () => {
    expect(moveTextLine(three, 1, 0)).toEqual({
      text: 'TWO\nONE\nTHREE',
      textSpans: [{ text: 'TWO', fontSize: 90 }, { text: 'ONE' }, { text: 'THREE' }],
      label: 'TWO',
    })
    expect(moveTextLine(three, 2, 3)).toBeNull()
  })

  it('removes a line, but never the only one', () => {
    expect(removeTextLine(three, 1)?.text).toBe('ONE\nTHREE')
    expect(removeTextLine(title('a', [['ONE']]), 0)).toBeNull()
    expect(removeTextLine(three, 5)).toBeNull()
  })
})

describe('changing the lines of the selected titles', () => {
  beforeEach(() => {
    useItemsStore.getState().setItems([title('a', [['ONE'], ['TWO']]), title('b', [['ALONE']])])
  })

  it('leaves out a title without that line', () => {
    changeTextLines(['a', 'b'], (item) => removeTextLine(item, 1))
    const texts = useItemsStore.getState().items.map((item) => (item as TextItem).text)
    expect(texts).toEqual(['ONE', 'ALONE'])
  })
})

describe('a line of a title whose size is animated', () => {
  const keys = new Map([['a', animatedSize('a')]])

  it('follows the title until it has a size of its own', () => {
    const items = [title('a', [['ONE'], ['TWO', 90]])]
    expect(getLineSizeState(items, 0, keys)).toBe('follows')
    expect(getLineSizeState(items, 1, keys)).toBe('fixed')
  })

  it('says nothing for a title without that animation or with one line', () => {
    expect(getLineSizeState([title('b', [['ONE'], ['TWO', 90]])], 1, keys)).toBeNull()
    expect(getLineSizeState([title('a', [['ONE']])], 0, keys)).toBeNull()
  })
})

describe('laying a title out in lines', () => {
  const plain = title('a', [], { text: 'MINE', textSpans: undefined })

  it('keeps the words of a plain title as the headline, which follows the size of the title', () => {
    expect(buildSpanLayout([{ text: 'MINE' }], plain, 2)[0]).toEqual({ text: 'MINE' })
    const three = buildSpanLayout([{ text: 'MINE' }], plain, 3)
    expect(three.map((line) => line.text)).toEqual(['Tag', 'MINE', 'Subtitle'])
    expect(three[1]?.fontSize).toBeUndefined()
  })

  it('gives back every line of a layout with more than three', () => {
    const lines = ['A', 'B', 'C', 'D', 'E'].map((text) => ({ text }))
    expect(buildSpanLayout(lines, plain, 3).map((line) => line.text)).toEqual(['A', 'B', 'C', 'D', 'E'])
  })
})
