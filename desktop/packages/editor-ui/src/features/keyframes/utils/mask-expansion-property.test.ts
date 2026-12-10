import { describe, expect, it } from 'vitest'
import i18next from 'i18next'
import type { ShapeItem } from '@/types/timeline'
import { isLinkableAnimatableProperty } from '@/types/keyframe'
import { PROPERTY_VALUE_RANGES } from '../property-value-ranges'
import { getPropertyDisplayGroups } from '../components/dopesheet-editor/property-groups'
import { getAnimatablePropertiesForItem } from './animatable-properties'
import { getAnimatablePropertyBaseValue } from './animatable-property-base-value'
import { getKeyframeGroupLabel, getKeyframePropertyLabel } from './property-i18n'

const CANVAS = { width: 1920, height: 1080, fps: 30 }

const box: ShapeItem = {
  id: 's1',
  type: 'shape',
  trackId: 't1',
  from: 0,
  durationInFrames: 60,
  label: 'Box',
  shapeType: 'rectangle',
  fillColor: '#ffffff',
}
const mask: ShapeItem = { ...box, id: 'm1', isMask: true, maskExpansion: 7 }

describe('mask expansion lane', () => {
  it('is offered on masks only', () => {
    expect(getAnimatablePropertiesForItem(mask)).toContain('maskExpansion')
    expect(getAnimatablePropertiesForItem(box)).not.toContain('maskExpansion')
    expect(getAnimatablePropertiesForItem({ ...box, isMask: false })).not.toContain('maskExpansion')
  })

  it('starts from the stored expansion, 0 when absent, and links like the other shape lanes', () => {
    expect(getAnimatablePropertyBaseValue(mask, 'maskExpansion', CANVAS)).toBe(7)
    expect(getAnimatablePropertyBaseValue({ ...mask, maskExpansion: undefined }, 'maskExpansion', CANVAS)).toBe(0)
    expect(isLinkableAnimatableProperty('maskExpansion')).toBe(true)
  })

  it('is bounded in pixels on both sides of zero', () => {
    expect(PROPERTY_VALUE_RANGES.maskExpansion).toMatchObject({ min: -500, max: 500, unit: 'px' })
  })

  it('sits in its own Mask group with its own label', () => {
    const groups = getPropertyDisplayGroups(['opacity', 'maskExpansion', 'trimPathStart'])
    expect(groups.map((group) => [group.id, group.properties])).toEqual([
      ['composite', ['opacity']],
      ['shape', ['trimPathStart']],
      ['mask', ['maskExpansion']],
    ])

    const instance = i18next.createInstance()
    void instance.init({ lng: 'en', initAsync: false, resources: { en: { translation: {} } } })
    expect(getKeyframePropertyLabel(instance.t, 'maskExpansion')).toBe('Mask Expansion')
    expect(getKeyframeGroupLabel(instance.t, 'mask', 'Mask')).toBe('Mask')
  })
})
