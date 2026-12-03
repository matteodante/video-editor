import { memo, useCallback } from 'react'
import type { GraphKeyframePoint } from './types'

interface GraphKeyframeProps {
  point: GraphKeyframePoint
  size?: number
  previewValue?: { frame: number; value: number } | null
  onPointerDown?: (point: GraphKeyframePoint, event: React.PointerEvent) => void
  onClick?: (point: GraphKeyframePoint, event: React.MouseEvent) => void
  onDoubleClick?: (point: GraphKeyframePoint, event: React.MouseEvent) => void
  rulerUnit?: 'frames' | 'seconds'
  fps?: number
  disabled?: boolean
}

const GraphKeyframe = memo(function GraphKeyframe({
  point,
  size = 10,
  previewValue,
  onPointerDown,
  onClick,
  onDoubleClick,
  rulerUnit = 'frames',
  fps = 30,
  disabled = false,
}: GraphKeyframeProps) {
  const handlePointerDown = useCallback(
    (e: React.PointerEvent) => {
      if (disabled) return
      onPointerDown?.(point, e)
    },
    [disabled, onPointerDown, point],
  )

  const handleClick = useCallback(
    (e: React.MouseEvent) => {
      if (disabled) return
      e.stopPropagation()
      onClick?.(point, e)
    },
    [disabled, onClick, point],
  )

  const handleDoubleClick = useCallback(
    (e: React.MouseEvent) => {
      if (disabled) return
      e.stopPropagation()
      onDoubleClick?.(point, e)
    },
    [disabled, onDoubleClick, point],
  )

  const halfSize = size / 2
  const showDragPreview = point.isDragging || previewValue !== null

  const displayFrame = previewValue ? previewValue.frame : point.keyframe.frame
  const displayValue = previewValue ? previewValue.value : point.keyframe.value

  const cursorStyle = disabled ? 'default' : 'pointer'

  return (
    <g className="graph-keyframe" style={{ touchAction: 'none' }}>
      {/* Hit area (larger invisible target) - uses pointer events */}
      <circle
        cx={point.x}
        cy={point.y}
        r={size}
        fill="transparent"
        onPointerDown={handlePointerDown}
        onClick={handleClick}
        onDoubleClick={handleDoubleClick}
        style={{ touchAction: 'none', cursor: cursorStyle }}
      />

      {/* Selection ring */}
      {point.isSelected && (
        <circle
          cx={point.x}
          cy={point.y}
          r={halfSize + 4}
          fill="none"
          stroke="hsl(var(--primary))"
          strokeWidth={2}
          strokeOpacity={0.5}
        />
      )}

      {/* Diamond shape */}
      <path
        d={`
          M ${point.x} ${point.y - halfSize}
          L ${point.x + halfSize} ${point.y}
          L ${point.x} ${point.y + halfSize}
          L ${point.x - halfSize} ${point.y}
          Z
        `}
        fill={showDragPreview ? '#3b82f6' : point.isSelected ? '#3b82f6' : '#e5e5e5'}
        stroke="#1a1a1a"
        strokeWidth={2}
        style={{ pointerEvents: 'none' }}
      />

      {/* Value tooltip when dragging - shows TARGET values */}
      {showDragPreview && (
        <g
          data-testid={`graph-keyframe-tooltip-${point.keyframe.id}`}
          style={{ pointerEvents: 'none' }}
        >
          <rect
            x={point.x + 12}
            y={point.y - 24}
            width={90}
            height={20}
            rx={4}
            fill="#1c1c1c"
            stroke="#3a3a3a"
            strokeWidth={1}
          />
          <text
            x={point.x + 57}
            y={point.y - 10}
            textAnchor="middle"
            fill="#e5e5e5"
            fontSize={11}
            fontFamily="monospace"
          >
            {formatDragTooltip(displayFrame, displayValue, rulerUnit, fps)}
          </text>
        </g>
      )}
    </g>
  )
})

export const GraphKeyframes = memo(function GraphKeyframes({
  points,
  size = 10,
  previewValuesById,
  onPointerDown,
  onClick,
  onDoubleClick,
  rulerUnit,
  fps,
  disabled = false,
}: {
  points: GraphKeyframePoint[]
  size?: number
  previewValuesById?: Record<string, { frame: number; value: number }> | null
  onPointerDown?: (point: GraphKeyframePoint, event: React.PointerEvent) => void
  onClick?: (point: GraphKeyframePoint, event: React.MouseEvent) => void
  onDoubleClick?: (point: GraphKeyframePoint, event: React.MouseEvent) => void
  rulerUnit?: 'frames' | 'seconds'
  fps?: number
  disabled?: boolean
}) {
  return (
    <g className="graph-keyframes">
      {points.map((point) => (
        <GraphKeyframe
          key={point.keyframe.id}
          point={point}
          size={size}
          previewValue={point.isDragging ? (previewValuesById?.[point.keyframe.id] ?? null) : null}
          onPointerDown={onPointerDown}
          onClick={onClick}
          onDoubleClick={onDoubleClick}
          rulerUnit={rulerUnit}
          fps={fps}
          disabled={disabled}
        />
      ))}
    </g>
  )
})

function formatDragTooltip(
  frame: number,
  value: number,
  rulerUnit: 'frames' | 'seconds',
  fps: number,
): string {
  const timePart = rulerUnit === 'seconds' && fps > 0 ? `${(frame / fps).toFixed(2)}s` : `${frame}`

  return `${timePart}  ${formatKeyframeValue(value)}`
}

function formatKeyframeValue(value: number): string {
  if (Math.abs(value) >= 100) {
    return value.toFixed(0)
  }
  if (Math.abs(value) >= 10) {
    return value.toFixed(1)
  }
  return value.toFixed(2)
}
