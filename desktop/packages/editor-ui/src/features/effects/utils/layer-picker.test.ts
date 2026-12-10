import { describe, expect, it } from 'vitest'
import type { TimelineItem } from '@/types/timeline'
import {
  NO_LAYER_VALUE,
  fromLayerSelectValue,
  getLayerPickerOptions,
  toLayerSelectValue,
} from './layer-picker'

function item(id: string, type: TimelineItem['type'], label = id): TimelineItem {
  return { id, type, label, trackId: 't1', from: 0, durationInFrames: 30 } as TimelineItem
}

describe('layer picker', () => {
  const items = [
    item('self', 'video', 'Main'),
    item('title', 'text', 'Title'),
    item('logo', 'image', 'Logo'),
    item('music', 'audio', 'Music'),
    item('grade', 'adjustment', 'Grade'),
    item('nested', 'composition', 'Nested'),
    item('mask', 'shape', 'Mask'),
  ]

  it('lists the visual siblings and leaves out the item the effect sits on', () => {
    expect(getLayerPickerOptions(items, ['self'])).toEqual([
      { value: 'title', label: 'Title' },
      { value: 'logo', label: 'Logo' },
      { value: 'nested', label: 'Nested' },
      { value: 'mask', label: 'Mask' },
    ])
  })

  it('leaves out every item of a multi-selection', () => {
    expect(getLayerPickerOptions(items, ['self', 'title']).map((o) => o.value)).toEqual([
      'logo',
      'nested',
      'mask',
    ])
  })

  it('numbers repeated labels so each entry reads differently', () => {
    const options = getLayerPickerOptions(
      [item('a', 'video', 'clip.mp4'), item('b', 'video', 'clip.mp4'), item('c', 'text', 'Title')],
      [],
    )
    expect(options.map((o) => o.label)).toEqual(['clip.mp4 (1)', 'clip.mp4 (2)', 'Title'])
  })

  it('maps "" and ids no longer offered to None, and None back to ""', () => {
    const options = getLayerPickerOptions(items, ['self'])
    expect(toLayerSelectValue('logo', options)).toBe('logo')
    expect(toLayerSelectValue('', options)).toBe(NO_LAYER_VALUE)
    expect(toLayerSelectValue('deleted-item', options)).toBe(NO_LAYER_VALUE)
    expect(toLayerSelectValue('self', options)).toBe(NO_LAYER_VALUE)
    expect(fromLayerSelectValue(NO_LAYER_VALUE)).toBe('')
    expect(fromLayerSelectValue('logo')).toBe('logo')
  })
})
