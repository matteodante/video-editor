import { useRef, type PointerEvent as ReactPointerEvent } from 'react'
import type { SpeedCurve } from '@/studio/speed'
import {
  SPEED_GRAPH_SOURCE_ROW_HEIGHT,
  clipFrameToPlotX,
  firstTickFrame,
  frameToPlotX,
  speedGraphHeight,
  speedToPlotY,
  tickStep,
} from './graph-geometry'
import { plottedCurvePoints } from './curve-on-item'
import type { SpeedKeyDragStart } from './use-speed-curve-key-drag'

interface SpeedCurveGraphProps {
  curve: SpeedCurve
  duration: number
  clipFrom: number
  playhead: number
  fps: number
  pixelsPerSecond: number
  scrollLeft: number
  viewportWidth: number
  sourceFramesByKey: readonly number[]
  sourceFrameAtPlayhead: number | null
  plotHeight: number
  draggingIndex: number | null
  onKeyPointerDown: (start: SpeedKeyDragStart) => void
  label: string
  sourceFramesLabel?: string
  sourceFramesTooltip?: string
  /** Set false when the enclosing panel renders the Source frames label in its left column gutter. */
  showSourceFramesLabel?: boolean
}

export function SpeedCurveGraph({
  curve,
  duration,
  clipFrom,
  playhead,
  fps,
  pixelsPerSecond,
  scrollLeft,
  viewportWidth,
  sourceFramesByKey,
  sourceFrameAtPlayhead,
  plotHeight,
  draggingIndex,
  onKeyPointerDown,
  label,
  sourceFramesLabel = 'Source frames',
  sourceFramesTooltip = 'Source frame at each speed key and at the playhead',
  showSourceFramesLabel = true,
}: SpeedCurveGraphProps) {
  const svgRef = useRef<SVGSVGElement>(null)
  const totalHeight = speedGraphHeight(plotHeight)
  const sourceLabelY = plotHeight + 12
  const tickLabelY = plotHeight + SPEED_GRAPH_SOURCE_ROW_HEIGHT + 11
  const xOfClipFrame = (frame: number) =>
    clipFrameToPlotX(frame, clipFrom, fps, pixelsPerSecond, scrollLeft)
  const yOfSpeed = (speed: number) => speedToPlotY(speed, plotHeight)
  const durationX = xOfClipFrame(duration)
  const playheadFrame = playhead - clipFrom
  const playheadVisible = playheadFrame >= 0 && playheadFrame <= duration
  const playheadX = xOfClipFrame(playheadFrame)

  const step = tickStep(pixelsPerSecond, fps)
  const firstFrame = firstTickFrame(
    (scrollLeft / Math.max(1, pixelsPerSecond)) * fps,
    step,
  )
  const ticks: number[] = []
  if (viewportWidth > 0) {
    for (
      let frame = firstFrame;
      frameToPlotX(frame, fps, pixelsPerSecond, scrollLeft) <= viewportWidth;
      frame += step
    ) {
      ticks.push(frame)
    }
  }

  const handlePointerDown = (index: number) => (event: ReactPointerEvent<SVGGElement>) => {
    const rect = svgRef.current?.getBoundingClientRect()
    if (!rect) return
    event.preventDefault()
    onKeyPointerDown({
      index,
      clientX: event.clientX,
      clientY: event.clientY,
      plotTop: rect.top,
      plotHeight,
    })
  }

  const curvePoints = plottedCurvePoints(curve)
    .map((point) => `${xOfClipFrame(point.frame)},${yOfSpeed(point.speed)}`)
    .join(' ')
  const areaPoints = `${xOfClipFrame(0)},${plotHeight} ${curvePoints} ${durationX},${plotHeight}`

  return (
    <svg
      ref={svgRef}
      data-testid="speed-curve-graph"
      data-plot-height={plotHeight}
      width="100%"
      height={totalHeight}
      className="block select-none"
      style={{ touchAction: 'none' }}
      role="img"
      aria-label={label}
    >
      {/* The clip's own span is the lit area; the timeline past its end is dimmed. */}
      <rect
        x={durationX}
        y={0}
        width={1_000_000}
        height={totalHeight}
        fill="var(--background)"
        opacity={0.6}
      />
      <polygon points={areaPoints} fill="var(--primary)" opacity={0.12} />

      {/* The speed axis: its floor and its ceiling. */}
      {[10, 0.1].map((speed) => (
        <line
          key={speed}
          x1={-1_000_000}
          x2={1_000_000}
          y1={yOfSpeed(speed)}
          y2={yOfSpeed(speed)}
          stroke="var(--border)"
          strokeWidth={1}
        />
      ))}
      <line
        x1={-1_000_000}
        x2={1_000_000}
        y1={yOfSpeed(1)}
        y2={yOfSpeed(1)}
        stroke="var(--muted-foreground)"
        strokeOpacity={0.5}
        strokeDasharray="3 3"
        strokeWidth={1}
      />
      {plotHeight >= 48 && (
        <text x={4} y={yOfSpeed(1) - 2} fill="var(--muted-foreground)" fontSize={9}>
          1×
        </text>
      )}
      <text x={4} y={Math.max(9, yOfSpeed(10) + 7)} fill="var(--muted-foreground)" fontSize={9}>
        10×
      </text>
      <text x={4} y={plotHeight - 2} fill="var(--muted-foreground)" fontSize={9}>
        0.1×
      </text>

      {/* The clip's own end, so the right edge that moves during a drag has a line. */}
      <line
        x1={durationX}
        x2={durationX}
        y1={0}
        y2={plotHeight}
        stroke="var(--border)"
        strokeWidth={1}
      />

      {/* The curve itself: a polyline through the keys, with samples inside an eased segment. */}
      <polyline
        points={curvePoints}
        fill="none"
        stroke="var(--primary)"
        strokeWidth={2}
        strokeLinejoin="round"
        data-testid="speed-curve-line"
      />

      {/* The playhead and its source frame. */}
      {playheadVisible && (
        <>
          <line
            x1={playheadX}
            x2={playheadX}
            y1={0}
            y2={totalHeight}
            stroke="var(--foreground)"
            strokeOpacity={0.7}
            strokeWidth={1}
          />
          <polygon
            points={`${playheadX - 4},0 ${playheadX + 4},0 ${playheadX},5`}
            fill="var(--foreground)"
            opacity={0.7}
          />
        </>
      )}

      {/* One handle per key; the endpoints are squares because they stay on the clip's ends. */}
      {curve.keys.map((key, index) => {
        const x = xOfClipFrame(key.frame)
        const y = yOfSpeed(key.speed)
        const pinned = index === 0 || index === curve.keys.length - 1
        const active = draggingIndex === index
        return (
          <g
            key={`${key.frame}-${index}`}
            data-testid={`speed-key-handle-${index}`}
            data-pinned={pinned ? 'true' : 'false'}
            className={pinned ? 'cursor-ns-resize' : 'cursor-move'}
            onPointerDown={handlePointerDown(index)}
          >
            <circle cx={x} cy={y} r={10} fill="transparent" />
            {pinned ? (
              <rect
                x={x - 4.5}
                y={y - 4.5}
                width={9}
                height={9}
                fill="var(--background)"
                stroke="var(--primary)"
                strokeWidth={2}
              />
            ) : (
              <circle
                cx={x}
                cy={y}
                r={active ? 6 : 5}
                fill="var(--background)"
                stroke="var(--primary)"
                strokeWidth={2}
              />
            )}
          </g>
        )
      })}

      {/* The source-frame row: the source frame at each key, and at the playhead. */}
      <line
        x1={-1_000_000}
        x2={1_000_000}
        y1={plotHeight + 1}
        y2={plotHeight + 1}
        stroke="var(--border)"
        strokeWidth={1}
      />
      {(() => {
        const labelPadLeft = 4
        const estimatedLabelWidth = showSourceFramesLabel
          ? Math.max(48, Math.ceil(sourceFramesLabel.length * 5.6) + 12)
          : 0
        const minKeyNumberX = showSourceFramesLabel ? labelPadLeft + estimatedLabelWidth + 6 : 4
        let prevOccupiedRight = minKeyNumberX - 4
        return (
          <>
            {curve.keys.map((key, index) => {
              const rawX = xOfClipFrame(key.frame)
              const textValue = String(sourceFramesByKey[index] ?? '')
              const estHalfWidth = Math.max(6, Math.ceil((textValue.length * 5.6) / 2))
              let x = rawX
              let anchor: 'start' | 'middle' = 'middle'
              if (x - estHalfWidth < minKeyNumberX) {
                x = Math.max(minKeyNumberX, prevOccupiedRight + 4)
                anchor = 'start'
              } else if (x - estHalfWidth < prevOccupiedRight + 4) {
                x = prevOccupiedRight + 4
                anchor = 'start'
              }
              prevOccupiedRight = anchor === 'start' ? x + estHalfWidth * 2 : x + estHalfWidth
              return (
                <text
                  key={`source-${key.frame}-${index}`}
                  data-testid={`speed-key-source-${index}`}
                  x={x}
                  y={sourceLabelY}
                  fill="var(--muted-foreground)"
                  fontSize={9}
                  textAnchor={anchor}
                >
                  {textValue}
                </text>
              )
            })}
            {playheadVisible &&
              sourceFrameAtPlayhead !== null &&
              playheadX >= minKeyNumberX + 6 && (
                <text
                  data-testid="speed-playhead-source"
                  x={playheadX}
                  y={sourceLabelY}
                  fill="var(--foreground)"
                  fontSize={9}
                  textAnchor="middle"
                >
                  {sourceFrameAtPlayhead}
                </text>
              )}
            {showSourceFramesLabel && (
              <g data-testid="speed-graph-source-label" className="cursor-help">
                <title>{sourceFramesTooltip}</title>
                <rect
                  x={0}
                  y={plotHeight + 2}
                  width={labelPadLeft + estimatedLabelWidth}
                  height={SPEED_GRAPH_SOURCE_ROW_HEIGHT - 2}
                  fill="var(--background)"
                />
                <text
                  x={labelPadLeft}
                  y={sourceLabelY}
                  fill="var(--muted-foreground)"
                  fontSize={9}
                  fontWeight={500}
                >
                  {sourceFramesLabel}
                </text>
              </g>
            )}
          </>
        )
      })()}

      {/* The timeline-frame ticks, numbered like the timeline's ruler. */}
      {ticks.map((frame) => {
        const x = frameToPlotX(frame, fps, pixelsPerSecond, scrollLeft)
        return (
          <g key={`tick-${frame}`} data-testid="speed-tick">
            <line
              x1={x}
              x2={x}
              y1={plotHeight + SPEED_GRAPH_SOURCE_ROW_HEIGHT}
              y2={plotHeight + SPEED_GRAPH_SOURCE_ROW_HEIGHT + 3}
              stroke="var(--border)"
              strokeWidth={1}
            />
            <text x={x} y={tickLabelY} fill="var(--muted-foreground)" fontSize={9} textAnchor="middle">
              {frame}
            </text>
          </g>
        )
      })}
      <line
        x1={-1_000_000}
        x2={1_000_000}
        y1={plotHeight + SPEED_GRAPH_SOURCE_ROW_HEIGHT}
        y2={plotHeight + SPEED_GRAPH_SOURCE_ROW_HEIGHT}
        stroke="var(--border)"
        strokeWidth={1}
      />
      <line
        x1={-1_000_000}
        x2={1_000_000}
        y1={totalHeight - 0.5}
        y2={totalHeight - 0.5}
        stroke="var(--border)"
        strokeWidth={1}
      />
    </svg>
  )
}
