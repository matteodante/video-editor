import { useSyncExternalStore } from 'react'
import { getMarqueeRect, type MarqueeController } from '@/shared/marquee/use-marquee-selection'

interface MarqueeOverlayProps {
  marquee: MarqueeController

  className?: string
}

export function MarqueeOverlay({ marquee, className }: MarqueeOverlayProps) {
  const state = useSyncExternalStore(marquee.subscribe, marquee.getSnapshot, marquee.getSnapshot)

  if (!state.active) return null

  const rect = getMarqueeRect(state.startX, state.startY, state.currentX, state.currentY)

  return (
    <div
      className={`
        absolute pointer-events-none z-50
        border-2 border-dashed border-primary bg-primary/10
        ${className || ''}
      `}
      style={{
        left: `${rect.left}px`,
        top: `${rect.top}px`,
        width: `${rect.width}px`,
        height: `${rect.height}px`,
      }}
    />
  )
}
