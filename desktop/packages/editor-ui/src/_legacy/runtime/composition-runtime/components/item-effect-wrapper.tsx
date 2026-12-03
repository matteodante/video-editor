import React from 'react'
import { useSequenceContext } from '@/_legacy/runtime/composition-runtime/deps/player'
import type { AdjustmentItem } from '@/types/timeline'

export interface AdjustmentLayerWithTrackOrder {
  layer: AdjustmentItem
  trackOrder: number
}

interface ItemEffectWrapperProps {
  itemTrackOrder: number
  adjustmentLayers: AdjustmentLayerWithTrackOrder[]
  sequenceFrom: number
  children: React.ReactNode
}

interface ItemEffectWrapperInternalProps extends ItemEffectWrapperProps {
  frame: number
}

const ItemEffectWrapperInternal = React.memo<ItemEffectWrapperInternalProps>(({ children }) => {
  return (
    <div
      style={{
        width: '100%',
        height: '100%',
        position: 'relative',
      }}
    >
      {children}
    </div>
  )
})

export const ItemEffectWrapper: React.FC<ItemEffectWrapperProps> = (props) => {
  const sequenceContext = useSequenceContext()
  const frame = sequenceContext?.localFrame ?? 0
  return <ItemEffectWrapperInternal {...props} frame={frame} />
}
