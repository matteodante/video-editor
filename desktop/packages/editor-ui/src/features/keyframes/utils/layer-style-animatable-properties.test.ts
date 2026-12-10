import { describe, expect, it } from 'vitest'
import i18next from 'i18next'
import type { AudioItem, CompositionItem, VideoItem } from '@/types/timeline'
import { applyLayerStyleUpdate, createLayerStyle } from '@/types/layer-style'
import { PROPERTY_LABELS, type ItemKeyframes } from '@/types/keyframe'
import { getGpuEffectDefaultParams } from '@/infrastructure/gpu-effects'
import { PROPERTY_VALUE_RANGES } from '../property-value-ranges'
import { getPropertyDisplayGroups } from '../components/dopesheet-editor/property-groups'
import { getAnimatablePropertiesForItem } from './animatable-properties'
import { getAnimatablePropertyBaseValue } from './animatable-property-base-value'
import { getAnimatableEffectPropertiesForItem } from './effect-animatable-properties'
import { getScalarPropertyDisplayValue } from './layer-style-animatable-properties'
import { getKeyframeGroupLabel, getKeyframePropertyLabel, getKeyframePropertyShortLabel } from './property-i18n'

const CANVAS = { width: 1920, height: 1080, fps: 30 }

const base = { trackId: 't1', from: 0, durationInFrames: 60, label: 'clip' }

const styled: VideoItem = {
  ...base,
  id: 'v1',
  type: 'video',
  src: 'blob:v',
  layerStyles: [
    applyLayerStyleUpdate(createLayerStyle('ds-1', 'dropShadow'), { distance: 12 }),
    applyLayerStyleUpdate(createLayerStyle('ig-1', 'innerGlow'), { choke: 30 }),
  ],
}

const remapped: CompositionItem = {
  ...base,
  id: 'c1',
  type: 'composition',
  compositionId: 'comp-1',
  compositionWidth: 1920,
  compositionHeight: 1080,
  timeRemap: 1.25,
}

describe('layer style and time remap lanes', () => {
  it('lists each style param as a lane, with choke for the inner kinds', () => {
    const properties = getAnimatablePropertiesForItem(styled)
    expect(properties.filter((property) => property.startsWith('layerStyle:'))).toEqual([
      'layerStyle:dropShadow:ds-1:opacity',
      'layerStyle:dropShadow:ds-1:angle',
      'layerStyle:dropShadow:ds-1:distance',
      'layerStyle:dropShadow:ds-1:spread',
      'layerStyle:dropShadow:ds-1:size',
      'layerStyle:innerGlow:ig-1:opacity',
      'layerStyle:innerGlow:ig-1:choke',
      'layerStyle:innerGlow:ig-1:size',
    ])
    expect(properties).not.toContain('timeRemap')
  })

  it('lists timeRemap only while a composition has it on', () => {
    expect(getAnimatablePropertiesForItem(remapped)).toContain('timeRemap')
    expect(getAnimatablePropertiesForItem({ ...remapped, timeRemap: undefined })).not.toContain(
      'timeRemap',
    )
  })

  it('never lists layer style lanes for audio clips', () => {
    const audio = { ...base, id: 'a1', type: 'audio', src: 'blob:a', layerStyles: styled.layerStyles }
    expect(getAnimatablePropertiesForItem(audio as AudioItem)).toEqual(['volume'])
  })

  it('reads the stored values as lane bases', () => {
    expect(getAnimatablePropertyBaseValue(styled, 'layerStyle:dropShadow:ds-1:distance', CANVAS)).toBe(12)
    expect(getAnimatablePropertyBaseValue(styled, 'layerStyle:innerGlow:ig-1:choke', CANVAS)).toBe(30)
    expect(getAnimatablePropertyBaseValue(styled, 'layerStyle:stroke:st-9:size', CANVAS)).toBe(0)
    expect(getAnimatablePropertyBaseValue(remapped, 'timeRemap', CANVAS)).toBe(1.25)
  })

  it('shows the keyframed value at the playhead when the lane has keys', () => {
    const keyframes: ItemKeyframes = {
      itemId: 'c1',
      properties: [
        {
          property: 'timeRemap',
          keyframes: [
            { id: 'k0', frame: 0, value: 0, easing: 'linear' },
            { id: 'k1', frame: 20, value: 2, easing: 'linear' },
          ],
        },
      ],
    }
    expect(getScalarPropertyDisplayValue(keyframes, 'timeRemap', 10, 1.25)).toBeCloseTo(1)
    expect(getScalarPropertyDisplayValue(null, 'timeRemap', 10, 1.25)).toBe(1.25)
  })

  it('bounds lanes with the slider ranges', () => {
    expect(PROPERTY_VALUE_RANGES['layerStyle:dropShadow:ds-1:opacity']).toMatchObject({ min: 0, max: 1, unit: '' })
    expect(PROPERTY_VALUE_RANGES['layerStyle:bevel:bv-1:altitude']).toMatchObject({ min: 0, max: 90, unit: '°' })
    expect(PROPERTY_VALUE_RANGES.timeRemap).toMatchObject({ min: 0, unit: 's', decimals: 2 })
  })

  it('labels lanes and groups them per style', () => {
    const instance = i18next.createInstance()
    void instance.init({ lng: 'en', initAsync: false, resources: { en: { translation: {} } } })
    const t = instance.t
    expect(getKeyframePropertyLabel(t, 'layerStyle:dropShadow:ds-1:distance')).toBe('Drop Shadow: Distance')
    expect(getKeyframePropertyShortLabel(t, 'layerStyle:innerGlow:ig-1:choke')).toBe('Choke')
    expect(getKeyframePropertyLabel(t, 'timeRemap')).toBe('Time Remap')
    expect(PROPERTY_LABELS['layerStyle:bevel:bv-1:depth']).toBe('Bevel Depth')

    const groups = getPropertyDisplayGroups([
      'opacity',
      'layerStyle:dropShadow:ds-1:distance',
      'timeRemap',
      'layerStyle:innerGlow:ig-1:size',
      'layerStyle:dropShadow:ds-1:size',
    ])
    expect(groups.map((group) => [group.id, group.properties])).toEqual([
      ['composite', ['opacity']],
      ['timeRemap', ['timeRemap']],
      ['layerStyle:dropShadow:ds-1', ['layerStyle:dropShadow:ds-1:distance', 'layerStyle:dropShadow:ds-1:size']],
      ['layerStyle:innerGlow:ig-1', ['layerStyle:innerGlow:ig-1:size']],
    ])
    expect(getKeyframeGroupLabel(t, 'layerStyle:innerGlow:ig-1', 'x')).toBe('Inner Glow')
  })

  it('animates the cross-layer effects number params only', () => {
    const item: VideoItem = {
      ...styled,
      layerStyles: undefined,
      effects: [
        {
          id: 'fx-1',
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: 'gpu-displacement-map',
            params: getGpuEffectDefaultParams('gpu-displacement-map'),
          },
        },
      ],
    }
    expect(getAnimatableEffectPropertiesForItem(item)).toEqual([
      'effect:gpu-displacement-map:fx-1:maxHorizontal',
      'effect:gpu-displacement-map:fx-1:maxVertical',
    ])
  })
})
