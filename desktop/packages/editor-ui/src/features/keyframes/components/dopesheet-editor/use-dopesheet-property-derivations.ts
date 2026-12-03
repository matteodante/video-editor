import { useMemo } from 'react'
import type { AnimatableProperty, Keyframe } from '@/types/keyframe'
import type { MotionModifier } from '@/types/motion'
import { isColorAnimatableProperty } from '@/features/keyframes/property-value-ranges'
import {
  getProceduralBands,
  type ProceduralBand,
} from '@/features/keyframes/utils/procedural-preview'
import { getPropertyAccordionGroups, type PropertyAccordionGroup } from './property-groups'

export interface UseDopesheetPropertyDerivationsOptions {
  keyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  hiddenPropertyRows: readonly AnimatableProperty[]
  inlinePropertyGroupIds: readonly string[]
  motionModifiers: readonly MotionModifier[] | undefined
  proceduralDurationInFrames: number
  proceduralFrameOffset: number
}

export interface DopesheetPropertyDerivations {
  availableProperties: AnimatableProperty[]
  hiddenPropertyRowSet: Set<AnimatableProperty>
  graphableProperties: AnimatableProperty[]
  allPropertyGroups: PropertyAccordionGroup[]
  inlinePropertyGroupIdSet: Set<string>
  propertyGroupIdByProperty: Map<AnimatableProperty, string>
  keyframedPropertyIds: Set<string>
  proceduralBandByProperty: Map<AnimatableProperty, ProceduralBand>
}

export function useDopesheetPropertyDerivations({
  keyframesByProperty,
  hiddenPropertyRows,
  inlinePropertyGroupIds,
  motionModifiers,
  proceduralDurationInFrames,
  proceduralFrameOffset,
}: UseDopesheetPropertyDerivationsOptions): DopesheetPropertyDerivations {
  const availableProperties = useMemo(
    () => Object.keys(keyframesByProperty) as AnimatableProperty[],
    [keyframesByProperty],
  )
  const hiddenPropertyRowSet = useMemo(
    () => new Set<AnimatableProperty>(hiddenPropertyRows),
    [hiddenPropertyRows],
  )
  const graphableProperties = useMemo(
    () =>
      availableProperties.filter(
        (property) =>
          !isColorAnimatableProperty(property) && (keyframesByProperty[property]?.length ?? 0) >= 2,
      ),
    [availableProperties, keyframesByProperty],
  )
  const allPropertyGroups = useMemo(
    () => getPropertyAccordionGroups(availableProperties),
    [availableProperties],
  )
  const inlinePropertyGroupIdSet = useMemo(
    () => new Set(inlinePropertyGroupIds),
    [inlinePropertyGroupIds],
  )
  const propertyGroupIdByProperty = useMemo(() => {
    const map = new Map<AnimatableProperty, string>()
    for (const group of allPropertyGroups) {
      for (const property of group.properties) {
        map.set(property, group.id)
      }
    }
    return map
  }, [allPropertyGroups])
  const keyframedPropertyIds = useMemo(
    () =>
      new Set(
        availableProperties.filter((property) => (keyframesByProperty[property] ?? []).length > 0),
      ),
    [availableProperties, keyframesByProperty],
  )
  const proceduralBandByProperty = useMemo(
    () => getProceduralBands(motionModifiers, proceduralDurationInFrames, proceduralFrameOffset),
    [motionModifiers, proceduralDurationInFrames, proceduralFrameOffset],
  )

  return {
    availableProperties,
    hiddenPropertyRowSet,
    graphableProperties,
    allPropertyGroups,
    inlinePropertyGroupIdSet,
    propertyGroupIdByProperty,
    keyframedPropertyIds,
    proceduralBandByProperty,
  }
}
