import type { GpuEffectDefinition } from '@/_legacy/infrastructure/gpu-effects'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import type { AnimatableProperty } from '@/types/keyframe'
import type { EffectMoveProps } from './effect-move-buttons'

export type GpuParamValue = number | boolean | string
export type GpuParamUpdates = Record<string, GpuParamValue>

export interface GpuPanelBaseProps extends EffectMoveProps {
  effect: ItemEffect
  gpuEffect: GpuEffect
  definition: GpuEffectDefinition
  onParamChange: (effectId: string, paramKey: string, value: GpuParamValue) => void
  onParamLiveChange: (effectId: string, paramKey: string, value: GpuParamValue) => void
  onReset: (effectId: string) => void
  onToggle: (effectId: string) => void
  onRemove: (effectId: string) => void
  collapsible?: boolean
  onEditInColor?: () => void
}

export interface GpuKeyframePanelProps extends GpuPanelBaseProps {
  itemIds: string[]
  getKeyframeProperty: (effectId: string, paramKey: string) => AnimatableProperty | null
}
