import { describe, expect, it } from 'vitest'
import { motionCompositionToOpen } from './motion-entry'

const entry = {
  motionIds: ['first', 'title', 'last'],
  activeCompositionId: null,
  items: [
    { id: 'clip', compositionId: 'title' },
    { id: 'cut', compositionId: 'sequence' },
  ],
  selectedItemIds: [] as string[],
  lastOpenedCompositionId: 'last',
}

describe('motionCompositionToOpen', () => {
  it('stays in the composition the person is editing', () => {
    expect(
      motionCompositionToOpen({ ...entry, activeCompositionId: 'title', selectedItemIds: ['cut'] }),
    ).toBe('title')
  })

  it('opens the composition of the selected clip', () => {
    expect(motionCompositionToOpen({ ...entry, selectedItemIds: ['cut', 'clip'] })).toBe('title')
  })

  it('falls back to the last one opened, then to the first', () => {
    expect(motionCompositionToOpen({ ...entry, selectedItemIds: ['cut'] })).toBe('last')
    expect(motionCompositionToOpen({ ...entry, lastOpenedCompositionId: 'deleted' })).toBe('first')
    expect(motionCompositionToOpen({ ...entry, motionIds: [] })).toBeUndefined()
  })
})
