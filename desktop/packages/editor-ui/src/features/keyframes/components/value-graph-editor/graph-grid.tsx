import { memo, useMemo } from 'react'
import type { GraphViewport } from './types'

interface GraphGridProps {
  viewport: GraphViewport
  padding: { top: number; right: number; bottom: number; left: number }
  labelVisibility?: 'both' | 'y-only'
  xMajorInterval?: number
  yMajorInterval?: number
  rulerUnit?: 'frames' | 'seconds'
  fps?: number
}

export const GraphGrid = memo(function GraphGrid({
  viewport,
  padding,
  labelVisibility = 'both',
  xMajorInterval: xMajorProp,
  yMajorInterval: yMajorProp,
  rulerUnit = 'frames',
  fps = 30,
}: GraphGridProps) {
  const showXLabels = labelVisibility === 'both'
  const showYLabels = labelVisibility === 'both' || labelVisibility === 'y-only'
  const { width, height, startFrame, endFrame, minValue, maxValue } = viewport

  const graphLeft = padding.left
  const graphTop = padding.top
  const graphWidth = width - padding.left - padding.right
  const graphHeight = height - padding.top - padding.bottom

  const frameRange = endFrame - startFrame
  const valueRange = maxValue - minValue

  const xMajorInterval = useMemo(() => {
    if (xMajorProp) return xMajorProp
    const pixelsPerFrame = graphWidth / frameRange
    const targetSpacing = 80
    const roughInterval = targetSpacing / pixelsPerFrame
    const magnitude = Math.pow(10, Math.floor(Math.log10(roughInterval)))
    const normalized = roughInterval / magnitude
    if (normalized < 2) return magnitude
    if (normalized < 5) return 2 * magnitude
    return 5 * magnitude
  }, [xMajorProp, graphWidth, frameRange])

  const yMajorInterval = useMemo(() => {
    if (yMajorProp) return yMajorProp
    const niceIntervals = [0.1, 0.25, 0.5, 1, 2, 5, 10, 25, 45, 50, 90, 100, 180, 250, 500, 1000]
    const targetLines = 5
    const idealInterval = valueRange / targetLines
    let bestInterval = niceIntervals[niceIntervals.length - 1]
    for (const interval of niceIntervals) {
      if (interval >= idealInterval) {
        bestInterval = interval
        break
      }
    }
    return bestInterval
  }, [yMajorProp, valueRange])

  const xLines = useMemo(() => {
    const lines: Array<{ x: number; frame: number; isMajor: boolean }> = []
    const minorInterval = Math.max(1, xMajorInterval / 5)
    const firstFrame = Math.ceil(startFrame / minorInterval) * minorInterval

    for (let frame = firstFrame; frame <= endFrame; frame += minorInterval) {
      const x = Math.round(graphLeft + ((frame - startFrame) / frameRange) * graphWidth)
      const isMajor = Math.abs(frame % xMajorInterval) < 0.01
      lines.push({ x, frame, isMajor })
    }
    return lines
  }, [startFrame, endFrame, xMajorInterval, graphLeft, frameRange, graphWidth])

  const yLines = useMemo(() => {
    if (!yMajorInterval) return []
    const lines: Array<{ y: number; value: number; isMajor: boolean }> = []
    const useMinorLines = yMajorInterval >= 1
    const minorInterval = useMinorLines ? yMajorInterval / 5 : yMajorInterval

    const firstValue = Math.floor(minValue / minorInterval) * minorInterval
    const epsilon = minorInterval * 0.001

    for (let value = firstValue; value <= maxValue + epsilon; value += minorInterval) {
      const snappedValue = Math.round(value / minorInterval) * minorInterval
      if (snappedValue < minValue - epsilon || snappedValue > maxValue + epsilon) continue

      const y = Math.round(graphTop + (1 - (snappedValue - minValue) / valueRange) * graphHeight)
      const isMajor =
        Math.abs(Math.round(snappedValue / yMajorInterval) * yMajorInterval - snappedValue) <
        epsilon
      lines.push({ y, value: snappedValue, isMajor })
    }
    return lines
  }, [minValue, maxValue, yMajorInterval, graphTop, valueRange, graphHeight])

  return (
    <g className="graph-grid" style={{ pointerEvents: 'none' }}>
      {/* Graph background */}
      <rect
        x={graphLeft}
        y={graphTop}
        width={graphWidth}
        height={graphHeight}
        fill="hsl(var(--muted) / 0.3)"
        rx={4}
      />

      {/* Vertical grid lines */}
      {xLines.map(({ x, frame, isMajor }) => (
        <line
          key={`x-${frame}`}
          x1={x}
          y1={graphTop}
          x2={x}
          y2={graphTop + graphHeight}
          stroke="currentColor"
          strokeOpacity={isMajor ? 0.15 : 0.05}
          strokeWidth={isMajor ? 1 : 0.5}
        />
      ))}

      {/* Horizontal grid lines */}
      {yLines.map(({ y, value, isMajor }) => (
        <line
          key={`y-${value}`}
          x1={graphLeft}
          y1={y}
          x2={graphLeft + graphWidth}
          y2={y}
          stroke="currentColor"
          strokeOpacity={isMajor ? 0.15 : 0.05}
          strokeWidth={isMajor ? 1 : 0.5}
        />
      ))}

      {/* Zero line (if visible) */}
      {minValue <= 0 && maxValue >= 0 && (
        <line
          x1={graphLeft}
          y1={graphTop + (1 - (0 - minValue) / valueRange) * graphHeight}
          x2={graphLeft + graphWidth}
          y2={graphTop + (1 - (0 - minValue) / valueRange) * graphHeight}
          stroke="currentColor"
          strokeOpacity={0.3}
          strokeWidth={1}
        />
      )}

      {/* X axis labels (hidden when external ruler provides them) */}
      {showXLabels &&
        xLines
          .filter((l) => l.isMajor)
          .map(({ x, frame }) => (
            <text
              key={`x-label-${frame}`}
              x={x}
              y={height - padding.bottom / 3}
              textAnchor="middle"
              fill="currentColor"
              fillOpacity={0.6}
              fontSize={9}
              fontFamily="monospace"
            >
              {formatFrameLabel(frame, rulerUnit, fps)}
            </text>
          ))}

      {/* Y axis labels (values) — rendered inside the graph area */}
      {showYLabels &&
        yLines
          .filter((l) => l.isMajor)
          .map(({ y, value }) => (
            <text
              key={`y-label-${value}`}
              x={graphLeft + 4}
              y={y - 4}
              textAnchor="start"
              dominantBaseline="auto"
              fill="currentColor"
              fillOpacity={0.4}
              fontSize={9}
              fontFamily="monospace"
            >
              {formatValue(value)}
            </text>
          ))}

      {/* Graph border */}
      <rect
        x={graphLeft}
        y={graphTop}
        width={graphWidth}
        height={graphHeight}
        fill="none"
        stroke="currentColor"
        strokeOpacity={0.2}
        strokeWidth={1}
        rx={4}
      />
    </g>
  )
})

function formatFrameLabel(frame: number, rulerUnit: 'frames' | 'seconds', fps: number): string {
  if (rulerUnit === 'frames' || fps <= 0) {
    return String(Math.round(frame))
  }

  const seconds = frame / fps
  if (seconds >= 60) {
    const minutes = Math.floor(seconds / 60)
    const remainder = seconds - minutes * 60
    return `${minutes}:${remainder.toFixed(1).padStart(4, '0')}`
  }

  return `${seconds.toFixed(seconds < 10 ? 2 : 1)}s`
}

function formatValue(value: number): string {
  if (Math.abs(value) >= 1000) {
    return value.toFixed(0)
  }
  if (Math.abs(value) >= 100) {
    return value.toFixed(0)
  }
  if (Math.abs(value) >= 10) {
    return value.toFixed(1)
  }
  if (Math.abs(value) >= 1) {
    return value.toFixed(1)
  }
  return value.toFixed(2)
}
