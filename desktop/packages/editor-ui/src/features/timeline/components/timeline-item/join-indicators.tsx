import { createContext, memo, useContext, useDeferredValue, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/shared/ui/cn'
import { useZoomStore } from '../../stores/zoom-store'
import { getDemotionAwarePixelsPerSecond } from '../../utils/timeline-dom-density'

const JOIN_INDICATOR_MIN_ZOOM_PPS = 30
const TimelineJoinIndicatorsEnabledContext = createContext(true)

export function TimelineJoinIndicatorsZoomGate({ children }: { children: ReactNode }) {
  const enabledAtRenderZoom = useZoomStore((state) => {
    return (
      getDemotionAwarePixelsPerSecond(
        state.contentPixelsPerSecond,
        state.pixelsPerSecond,
        state.isZoomInteracting,
      ) >= JOIN_INDICATOR_MIN_ZOOM_PPS
    )
  })
  const deferredEnabled = useDeferredValue(enabledAtRenderZoom)
  const enabled = enabledAtRenderZoom && deferredEnabled

  return (
    <TimelineJoinIndicatorsEnabledContext.Provider value={enabled}>
      {children}
    </TimelineJoinIndicatorsEnabledContext.Provider>
  )
}

interface JoinIndicatorsProps {
  hasJoinableLeft: boolean
  hasJoinableRight: boolean
  trackLocked: boolean
  dragAffectsJoin: { left: boolean; right: boolean }
  hoveredEdge: 'start' | 'end' | null
  isTrimming: boolean
  isStretching: boolean
  isBeingDragged: boolean
}

export const ZoomGatedJoinIndicators = memo(function ZoomGatedJoinIndicators(
  props: JoinIndicatorsProps,
) {
  const enabled = useContext(TimelineJoinIndicatorsEnabledContext)
  return enabled ? <JoinIndicators {...props} /> : null
})

const JoinIndicators = memo(function JoinIndicators({
  hasJoinableLeft,
  hasJoinableRight,
  trackLocked,
  dragAffectsJoin,
  hoveredEdge,
  isTrimming,
  isStretching,
  isBeingDragged,
}: JoinIndicatorsProps) {
  const { t } = useTranslation()
  const showLeft =
    hasJoinableLeft &&
    !trackLocked &&
    !dragAffectsJoin.left &&
    !isBeingDragged &&
    hoveredEdge !== 'start' &&
    !isTrimming &&
    !isStretching

  const showRight =
    hasJoinableRight &&
    !trackLocked &&
    !dragAffectsJoin.right &&
    !isBeingDragged &&
    hoveredEdge !== 'end' &&
    !isTrimming &&
    !isStretching

  const joinIndicatorStyle = {
    backgroundColor: 'var(--color-timeline-join)',
    boxShadow: '0 0 3px 0 var(--color-timeline-join)',
  } as const

  return (
    <>
      <div
        className={cn(
          'absolute left-0 top-0 bottom-0 w-px pointer-events-none transition-opacity duration-75',
          showLeft ? 'opacity-100' : 'opacity-0',
        )}
        style={joinIndicatorStyle}
        title={t('timeline.joinIndicators.canJoinPrevious')}
      />
      <div
        className={cn(
          'absolute right-0 top-0 bottom-0 w-px pointer-events-none transition-opacity duration-75',
          showRight ? 'opacity-100' : 'opacity-0',
        )}
        style={joinIndicatorStyle}
        title={t('timeline.joinIndicators.canJoinNext')}
      />
    </>
  )
})
