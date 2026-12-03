import { memo, type PointerEvent as ReactPointerEvent } from 'react'

import { cn } from '@/shared/ui/cn'
import { computeIoGripWidth, IO_HANDLE_COLOR, IO_HANDLE_WIDTH } from './io-range-geometry'

const DEFAULT_HIT_WIDTH = 18
const DEFAULT_HIT_HEIGHT_EXTRA = 6

function blockMouseDown(e: { preventDefault: () => void; stopPropagation: () => void }) {
  e.preventDefault()
  e.stopPropagation()
}

type PositionDataset = Record<`data-${string}`, string>

interface IoRangeStripProps {
  left: string
  width: string
  height: number
  onDragStart?: (e: ReactPointerEvent) => void
  title?: string
  testId?: string
  className?: string
  zIndex?: number
  dataset?: PositionDataset
}

export const IoRangeStrip = memo(function IoRangeStrip({
  left,
  width,
  height,
  onDragStart,
  title,
  testId,
  className,
  zIndex = 11,
  dataset,
}: IoRangeStripProps) {
  return (
    <div
      data-testid={testId}
      {...dataset}
      title={title}
      className={cn('absolute', onDragStart && 'cursor-grab active:cursor-grabbing', className)}
      style={{
        left,
        width,
        top: 0,
        height,
        minWidth: 2,
        background: 'color-mix(in oklch, var(--muted-foreground) 82%, black)',
        border: '1px solid color-mix(in oklch, var(--muted-foreground) 70%, transparent)',
        borderRadius: 5,
        zIndex,
        pointerEvents: onDragStart ? 'auto' : 'none',
      }}
      onPointerDown={onDragStart}
      onMouseDown={onDragStart ? blockMouseDown : undefined}
    />
  )
})

interface HandleProps {
  side: 'in' | 'out'
  left: string
  gripWidth: number
  laneHeight: number
  hitWidth: number
  hitHeightExtra: number
  zIndex: number
  onDragStart?: (e: ReactPointerEvent) => void
  title?: string
  testId?: string
  dataset?: PositionDataset
}

function Handle({
  side,
  left,
  gripWidth,
  laneHeight,
  hitWidth,
  hitHeightExtra,
  zIndex,
  onDragStart,
  title,
  testId,
  dataset,
}: HandleProps) {
  return (
    <div
      className="absolute top-0"
      title={title}
      {...dataset}
      style={{ left, width: 0, height: '100%', pointerEvents: 'none', zIndex }}
    >
      {/* Side grip — brighter blue pill, rounded outer corners, top sheen. Shrinks
          to half the range so the two grips meet rather than overlap when narrow. */}
      <div
        aria-hidden="true"
        data-testid={testId}
        data-motion-static-x
        className="absolute pointer-events-none"
        style={{
          top: 0,
          left: side === 'in' ? 0 : -gripWidth,
          width: gripWidth,
          height: laneHeight,
          borderRadius: side === 'in' ? '5px 1px 1px 5px' : '1px 5px 5px 1px',
          background: `linear-gradient(to bottom, color-mix(in oklch, ${IO_HANDLE_COLOR} 92%, white), color-mix(in oklch, ${IO_HANDLE_COLOR} 78%, black))`,
          boxShadow: `inset 0 1px 0 color-mix(in oklch, white 35%, transparent), 0 0 2px color-mix(in oklch, ${IO_HANDLE_COLOR} 45%, transparent)`,
        }}
      />

      {/* Wide invisible hit area, centered on the point, for easy grabbing. */}
      {onDragStart && (
        <div
          data-motion-static-x
          className="absolute pointer-events-auto"
          style={{
            top: 0,
            left: -hitWidth / 2,
            width: hitWidth,
            height: laneHeight + hitHeightExtra,
            cursor: 'col-resize',
            zIndex: 23,
          }}
          onPointerDown={onDragStart}
          onMouseDown={blockMouseDown}
        />
      )}
    </div>
  )
}

interface IoRangeHandlesProps {
  inLeft: string | null
  outLeft: string | null
  spanPx: number | null
  laneHeight: number
  handleWidth?: number
  hitWidth?: number
  hitHeightExtra?: number
  onInDragStart?: (e: ReactPointerEvent) => void
  onOutDragStart?: (e: ReactPointerEvent) => void
  inTitle?: string
  outTitle?: string
  testIdPrefix?: string
  inDataset?: PositionDataset
  outDataset?: PositionDataset
  zIndex?: number
}

export const IoRangeHandles = memo(function IoRangeHandles({
  inLeft,
  outLeft,
  spanPx,
  laneHeight,
  handleWidth = IO_HANDLE_WIDTH,
  hitWidth = DEFAULT_HIT_WIDTH,
  hitHeightExtra = DEFAULT_HIT_HEIGHT_EXTRA,
  onInDragStart,
  onOutDragStart,
  inTitle,
  outTitle,
  testIdPrefix,
  inDataset,
  outDataset,
  zIndex = 22,
}: IoRangeHandlesProps) {
  const gripWidth = computeIoGripWidth(spanPx, handleWidth)
  return (
    <>
      {inLeft !== null && (
        <Handle
          side="in"
          left={inLeft}
          gripWidth={gripWidth}
          laneHeight={laneHeight}
          hitWidth={hitWidth}
          hitHeightExtra={hitHeightExtra}
          zIndex={zIndex}
          onDragStart={onInDragStart}
          title={inTitle}
          testId={testIdPrefix ? `${testIdPrefix}-in-handle` : undefined}
          dataset={inDataset}
        />
      )}
      {outLeft !== null && (
        <Handle
          side="out"
          left={outLeft}
          gripWidth={gripWidth}
          laneHeight={laneHeight}
          hitWidth={hitWidth}
          hitHeightExtra={hitHeightExtra}
          zIndex={zIndex}
          onDragStart={onOutDragStart}
          title={outTitle}
          testId={testIdPrefix ? `${testIdPrefix}-out-handle` : undefined}
          dataset={outDataset}
        />
      )}
    </>
  )
})
