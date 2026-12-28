import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { ClipboardCopy, ClipboardPaste, Gauge, Link2, RotateCcw, Unlink2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { sampleVectorSpeedGraph } from '@/features/timeline/deps/keyframes'
import {
  DEFAULT_TEMPORAL_INFLUENCE,
  copyVectorEase,
  inferTemporalHandleLinkMode,
  pasteEaseToVectorKeyframes,
  updateTemporalEaseHandle,
  type GraphEditorMode,
  type HandleLinkMode,
  type NormalizedEaseCurve,
} from '@/features/keyframes'
import type {
  TemporalEase,
  TemporalEaseHandle,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'

const GRAPH_WIDTH = 1000
const GRAPH_HEIGHT = 360
const GRAPH_PADDING_X = 28
const GRAPH_PADDING_Y = 24

function vectorDistance(left: VectorKeyframe, right: VectorKeyframe): number {
  return Math.hypot(right.value.x - left.value.x, right.value.y - left.value.y)
}

function averageSegmentSpeed(
  left: VectorKeyframe | undefined,
  right: VectorKeyframe | undefined,
  fps: number,
): number {
  if (!left || !right || right.frame <= left.frame) return 0
  return vectorDistance(left, right) / ((right.frame - left.frame) / Math.max(1, fps))
}

function NumberField({
  label,
  value,
  suffix,
  disabled,
  onCommit,
}: {
  label: string
  value: number
  suffix: string
  disabled?: boolean
  onCommit: (value: number) => void
}) {
  const [draft, setDraft] = useState(() => value.toFixed(1))
  const inputRef = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (document.activeElement !== inputRef.current) setDraft(value.toFixed(1))
  }, [value])

  const commit = () => {
    const parsed = Number(draft)
    if (Number.isFinite(parsed)) onCommit(parsed)
    else setDraft(value.toFixed(1))
  }

  return (
    <label className="flex h-6 min-w-[116px] items-center rounded border border-border/60 bg-background/80 px-1.5 text-[9px]">
      <span className="mr-1 shrink-0 text-muted-foreground">{label}</span>
      <input
        ref={inputRef}
        aria-label={label}
        className="min-w-0 flex-1 bg-transparent text-right font-mono text-[10px] tabular-nums outline-none disabled:opacity-40"
        disabled={disabled}
        inputMode="decimal"
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === 'Enter') event.currentTarget.blur()
          if (event.key === 'Escape') {
            setDraft(value.toFixed(1))
            event.currentTarget.blur()
          }
        }}
      />
      <span className="ml-0.5 shrink-0 text-muted-foreground">{suffix}</span>
    </label>
  )
}

export function VectorSpeedGraph({
  property,
  label,
  keyframes,
  currentKeyframeId,
  fps,
  resetLabel,
  onTemporalEaseCommit,
  onSelectKeyframe,
  graphMode = 'speed',
  onGraphModeChange,
  copiedEase,
  onCopyEase,
}: {
  property: VectorAnimatableProperty
  label: string
  keyframes: VectorKeyframe[]
  currentKeyframeId?: string
  fps: number
  resetLabel: string
  onTemporalEaseCommit: (keyframeId: string, temporalEase: TemporalEase | undefined) => void
  onSelectKeyframe?: (keyframe: VectorKeyframe) => void
  graphMode?: GraphEditorMode
  onGraphModeChange?: (mode: GraphEditorMode) => void
  copiedEase?: NormalizedEaseCurve | null
  onCopyEase?: (curve: NormalizedEaseCurve) => void
}) {
  const { t } = useTranslation()
  const svgRef = useRef<SVGSVGElement | null>(null)
  const [draggingSide, setDraggingSide] = useState<'in' | 'out' | null>(null)
  const [localCopiedEase, setLocalCopiedEase] = useState<NormalizedEaseCurve | null>(null)

  const currentIndex = Math.max(
    0,
    keyframes.findIndex((keyframe) => keyframe.id === currentKeyframeId),
  )
  const current = keyframes[currentIndex]
  const previous = keyframes[currentIndex - 1]
  const next = keyframes[currentIndex + 1]

  const incomingFallbackSpeed = averageSegmentSpeed(previous, current, fps)
  const outgoingFallbackSpeed = averageSegmentSpeed(current, next, fps)
  const incomingFallback: TemporalEaseHandle = {
    speed: incomingFallbackSpeed,
    influence: DEFAULT_TEMPORAL_INFLUENCE,
  }
  const outgoingFallback: TemporalEaseHandle = {
    speed: outgoingFallbackSpeed,
    influence: DEFAULT_TEMPORAL_INFLUENCE,
  }
  const incoming: TemporalEaseHandle = current?.temporalEase?.in ?? incomingFallback
  const outgoing: TemporalEaseHandle = current?.temporalEase?.out ?? outgoingFallback

  const [linkMode, setLinkMode] = useState<HandleLinkMode>(() =>
    inferTemporalHandleLinkMode(incoming, outgoing, Boolean(previous), Boolean(next)),
  )

  useEffect(() => {
    setLinkMode(inferTemporalHandleLinkMode(incoming, outgoing, Boolean(previous), Boolean(next)))
  }, [current?.id]) // eslint-disable-line react-hooks/exhaustive-deps

  const activeCopiedEase = copiedEase ?? localCopiedEase

  const commitHandle = useCallback(
    (side: 'in' | 'out', field: keyof TemporalEaseHandle, value: number, altKey = false) => {
      if (!current) return
      const result = updateTemporalEaseHandle({
        current: current.temporalEase,
        incomingFallback,
        outgoingFallback,
        side,
        field,
        value,
        hasPrevious: Boolean(previous),
        hasNext: Boolean(next),
        linkMode,
        altKey,
      })
      if (result.linkMode !== linkMode) setLinkMode(result.linkMode)
      onTemporalEaseCommit(current.id, result.temporalEase)
    },
    [current, incomingFallback, linkMode, next, onTemporalEaseCommit, outgoingFallback, previous],
  )

  const handleCopyEase = useCallback(() => {
    if (!current) return
    const curve = copyVectorEase(keyframes, current.id, fps, linkMode)
    if (!curve) return
    setLocalCopiedEase(curve)
    onCopyEase?.(curve)
  }, [current, fps, keyframes, linkMode, onCopyEase])

  const handlePasteEase = useCallback(() => {
    if (!current || !activeCopiedEase) return
    const updates = pasteEaseToVectorKeyframes(
      keyframes,
      new Set([current.id]),
      activeCopiedEase,
      fps,
    )
    for (const update of updates) {
      onTemporalEaseCommit(update.keyframeId, update.temporalEase)
    }
    setLinkMode(activeCopiedEase.linkMode)
  }, [activeCopiedEase, current, fps, keyframes, onTemporalEaseCommit])

  if (keyframes.length < 2 || !current) {
    return (
      <div
        className="flex h-full min-h-0 items-center justify-center bg-[radial-gradient(circle_at_center,rgba(56,189,248,0.05),transparent_48%)]"
        data-testid="vector-speed-graph"
      >
        <div className="max-w-sm text-center">
          <Gauge className="mx-auto mb-2 h-5 w-5 text-muted-foreground/60" />
          <div className="text-xs font-medium text-foreground">{label}</div>
          <div className="mt-1 text-[10px] leading-relaxed text-muted-foreground">
            {t('shapes.graph.emptySpeedState', {
              defaultValue: 'Add at least two keyframes to shape velocity and influence over time.',
            })}
          </div>
        </div>
      </div>
    )
  }

  const samples = sampleVectorSpeedGraph(property, keyframes, fps)
  const firstFrame = keyframes[0]!.frame
  const lastFrame = keyframes.at(-1)!.frame
  const frameRange = Math.max(1, lastFrame - firstFrame)
  const maxSpeed = Math.max(
    1,
    incoming.speed,
    outgoing.speed,
    ...samples.map((sample) => sample.speed),
  )
  const xForFrame = (frame: number) =>
    GRAPH_PADDING_X + ((frame - firstFrame) / frameRange) * (GRAPH_WIDTH - GRAPH_PADDING_X * 2)
  const yForSpeed = (speed: number) =>
    GRAPH_HEIGHT -
    GRAPH_PADDING_Y -
    (Math.max(0, speed) / maxSpeed) * (GRAPH_HEIGHT - GRAPH_PADDING_Y * 2)
  const speedForY = (svgY: number) => {
    const usable = GRAPH_HEIGHT - GRAPH_PADDING_Y * 2
    const norm = (GRAPH_HEIGHT - GRAPH_PADDING_Y - svgY) / Math.max(1, usable)
    return Math.max(0, norm * maxSpeed)
  }

  const speedPath = samples
    .map(
      (sample, index) =>
        `${index === 0 ? 'M' : 'L'} ${xForFrame(sample.frame)} ${yForSpeed(sample.speed)}`,
    )
    .join(' ')
  const currentX = xForFrame(current.frame)
  const incomingHandleX = previous
    ? currentX - (currentX - xForFrame(previous.frame)) * (incoming.influence / 100)
    : currentX
  const outgoingHandleX = next
    ? currentX + (xForFrame(next.frame) - currentX) * (outgoing.influence / 100)
    : currentX

  const clientToSvg = (event: ReactPointerEvent<SVGElement>) => {
    const svg = svgRef.current
    if (!svg) return null
    const rect = svg.getBoundingClientRect()
    if (rect.width <= 0 || rect.height <= 0) return null
    return {
      x: ((event.clientX - rect.left) / rect.width) * GRAPH_WIDTH,
      y: ((event.clientY - rect.top) / rect.height) * GRAPH_HEIGHT,
    }
  }

  const applyHandleDrag = (side: 'in' | 'out', event: ReactPointerEvent<SVGElement>) => {
    const pt = clientToSvg(event)
    if (!pt) return
    const nextSpeed = speedForY(pt.y)
    let nextInfluence = side === 'in' ? incoming.influence : outgoing.influence
    if (side === 'in' && previous) {
      const span = Math.max(1, currentX - xForFrame(previous.frame))
      nextInfluence = Math.max(0.1, Math.min(100, ((currentX - pt.x) / span) * 100))
    } else if (side === 'out' && next) {
      const span = Math.max(1, xForFrame(next.frame) - currentX)
      nextInfluence = Math.max(0.1, Math.min(100, ((pt.x - currentX) / span) * 100))
    }
    const afterSpeed = updateTemporalEaseHandle({
      current: current.temporalEase,
      incomingFallback,
      outgoingFallback,
      side,
      field: 'speed',
      value: nextSpeed,
      hasPrevious: Boolean(previous),
      hasNext: Boolean(next),
      linkMode,
      altKey: event.altKey,
    })
    const finalResult = updateTemporalEaseHandle({
      current: afterSpeed.temporalEase,
      incomingFallback,
      outgoingFallback,
      side,
      field: 'influence',
      value: nextInfluence,
      hasPrevious: Boolean(previous),
      hasNext: Boolean(next),
      linkMode: afterSpeed.linkMode,
      altKey: event.altKey,
    })
    if (finalResult.linkMode !== linkMode) setLinkMode(finalResult.linkMode)
    onTemporalEaseCommit(current.id, finalResult.temporalEase)
  }

  return (
    <div className="flex h-full min-h-0 flex-col bg-background/20" data-testid="vector-speed-graph">
      <div className="flex min-h-9 flex-wrap items-center gap-1 border-b border-border/60 bg-background/75 px-2 py-1">
        <div className="mr-1 flex min-w-20 items-center gap-1.5 text-[10px] font-medium text-foreground">
          <Gauge className="h-3 w-3 text-sky-400" />
          {label}
          <span className="text-muted-foreground tabular-nums">{current.frame}f</span>
        </div>
        {onGraphModeChange && (
          <div className="mr-1 flex items-center rounded border border-border/60 bg-background/80 p-0.5 text-[9px]">
            <button
              type="button"
              data-testid="speed-graph-mode-value"
              aria-pressed={graphMode === 'value'}
              className={`rounded px-1.5 py-0.5 ${graphMode === 'value' ? 'bg-muted text-foreground' : 'text-muted-foreground hover:text-foreground'}`}
              onClick={() => onGraphModeChange('value')}
            >
              {t('shapes.graph.valueGraph', { defaultValue: 'Value' })}
            </button>
            <button
              type="button"
              data-testid="speed-graph-mode-speed"
              aria-pressed={graphMode === 'speed'}
              className={`rounded px-1.5 py-0.5 ${graphMode === 'speed' ? 'bg-muted text-foreground' : 'text-muted-foreground hover:text-foreground'}`}
              onClick={() => onGraphModeChange('speed')}
            >
              {t('shapes.graph.speedGraph', { defaultValue: 'Speed' })}
            </button>
          </div>
        )}
        <NumberField
          label={t('shapes.graph.inSpeed', { defaultValue: 'In speed' })}
          value={incoming.speed}
          suffix="/s"
          disabled={!previous}
          onCommit={(value) => commitHandle('in', 'speed', value)}
        />
        <NumberField
          label={t('shapes.graph.inInfluence', { defaultValue: 'In influence' })}
          value={incoming.influence}
          suffix="%"
          disabled={!previous}
          onCommit={(value) => commitHandle('in', 'influence', value)}
        />
        <NumberField
          label={t('shapes.graph.outSpeed', { defaultValue: 'Out speed' })}
          value={outgoing.speed}
          suffix="/s"
          disabled={!next}
          onCommit={(value) => commitHandle('out', 'speed', value)}
        />
        <NumberField
          label={t('shapes.graph.outInfluence', { defaultValue: 'Out influence' })}
          value={outgoing.influence}
          suffix="%"
          disabled={!next}
          onCommit={(value) => commitHandle('out', 'influence', value)}
        />
        <button
          type="button"
          data-testid="speed-graph-link-toggle"
          aria-pressed={linkMode === 'broken'}
          aria-label={t(
            linkMode === 'locked' ? 'shapes.graph.breakHandles' : 'shapes.graph.lockHandles',
            {
              defaultValue:
                linkMode === 'locked'
                  ? 'Break incoming/outgoing handles (Alt-drag)'
                  : 'Lock incoming/outgoing handle continuity',
            },
          )}
          title={t(
            linkMode === 'locked' ? 'shapes.graph.breakHandles' : 'shapes.graph.lockHandles',
            {
              defaultValue:
                linkMode === 'locked'
                  ? 'Break incoming/outgoing handles (Alt-drag)'
                  : 'Lock incoming/outgoing handle continuity',
            },
          )}
          className={`flex h-6 w-6 items-center justify-center rounded border border-border/60 text-muted-foreground hover:bg-muted hover:text-foreground ${linkMode === 'broken' ? 'bg-amber-500/20 text-amber-300 border-amber-500/50' : ''}`}
          disabled={!previous || !next}
          onClick={() => setLinkMode((prev) => (prev === 'locked' ? 'broken' : 'locked'))}
        >
          {linkMode === 'locked' ? <Link2 className="h-3 w-3" /> : <Unlink2 className="h-3 w-3" />}
        </button>
        <button
          type="button"
          data-testid="speed-graph-copy-ease"
          aria-label={t('shapes.graph.copyEase', { defaultValue: 'Copy Ease' })}
          title={t('shapes.graph.copyEase', { defaultValue: 'Copy Ease' })}
          className="flex h-6 w-6 items-center justify-center rounded border border-border/60 text-muted-foreground hover:bg-muted hover:text-foreground"
          onClick={handleCopyEase}
        >
          <ClipboardCopy className="h-3 w-3" />
        </button>
        <button
          type="button"
          data-testid="speed-graph-paste-ease"
          aria-label={t('shapes.graph.pasteEase', { defaultValue: 'Paste Ease' })}
          title={t('shapes.graph.pasteEase', { defaultValue: 'Paste Ease' })}
          className="flex h-6 w-6 items-center justify-center rounded border border-border/60 text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-40"
          disabled={!activeCopiedEase}
          onClick={handlePasteEase}
        >
          <ClipboardPaste className="h-3 w-3" />
        </button>
        <button
          type="button"
          aria-label={resetLabel}
          className="flex h-6 w-6 items-center justify-center rounded border border-border/60 text-muted-foreground hover:bg-muted hover:text-foreground active:scale-[0.97] disabled:opacity-40"
          disabled={!current.temporalEase}
          title={resetLabel}
          onClick={() => onTemporalEaseCommit(current.id, undefined)}
        >
          <RotateCcw className="h-3 w-3" />
        </button>
      </div>
      <div className="relative min-h-0 flex-1 overflow-hidden bg-slate-950/45">
        <svg
          ref={svgRef}
          aria-label={`${label} speed graph`}
          className="h-full w-full select-none"
          preserveAspectRatio="none"
          viewBox={`0 0 ${GRAPH_WIDTH} ${GRAPH_HEIGHT}`}
          onPointerMove={(event) => {
            if (!draggingSide) return
            applyHandleDrag(draggingSide, event)
          }}
          onPointerUp={() => setDraggingSide(null)}
          onPointerCancel={() => setDraggingSide(null)}
        >
          {[0, 0.25, 0.5, 0.75, 1].map((ratio) => {
            const y = GRAPH_PADDING_Y + ratio * (GRAPH_HEIGHT - GRAPH_PADDING_Y * 2)
            return (
              <line
                key={ratio}
                x1={GRAPH_PADDING_X}
                x2={GRAPH_WIDTH - GRAPH_PADDING_X}
                y1={y}
                y2={y}
                stroke="rgba(148, 163, 184, 0.12)"
                vectorEffect="non-scaling-stroke"
              />
            )
          })}
          {keyframes.map((keyframe) => (
            <line
              key={`grid:${keyframe.id}`}
              x1={xForFrame(keyframe.frame)}
              x2={xForFrame(keyframe.frame)}
              y1={GRAPH_PADDING_Y}
              y2={GRAPH_HEIGHT - GRAPH_PADDING_Y}
              stroke="rgba(148, 163, 184, 0.12)"
              vectorEffect="non-scaling-stroke"
            />
          ))}
          <path
            d={`${speedPath} L ${xForFrame(lastFrame)} ${GRAPH_HEIGHT - GRAPH_PADDING_Y} L ${xForFrame(firstFrame)} ${GRAPH_HEIGHT - GRAPH_PADDING_Y} Z`}
            fill="rgba(56, 189, 248, 0.08)"
          />
          <path
            d={speedPath}
            fill="none"
            stroke="rgb(56 189 248)"
            strokeWidth={2}
            vectorEffect="non-scaling-stroke"
          />
          <line
            x1={currentX}
            x2={currentX}
            y1={GRAPH_PADDING_Y}
            y2={GRAPH_HEIGHT - GRAPH_PADDING_Y}
            stroke="rgba(250, 204, 21, 0.75)"
            strokeDasharray="3 3"
            vectorEffect="non-scaling-stroke"
          />
          {previous && (
            <>
              <line
                x1={incomingHandleX}
                x2={currentX}
                y1={yForSpeed(incoming.speed)}
                y2={yForSpeed(incoming.speed)}
                stroke="rgb(250 204 21)"
                vectorEffect="non-scaling-stroke"
              />
              <circle
                data-testid="speed-handle-in"
                cx={incomingHandleX}
                cy={yForSpeed(incoming.speed)}
                r={draggingSide === 'in' ? 6 : 5}
                fill="rgb(250 204 21)"
                className="cursor-ew-resize"
                onPointerDown={(event) => {
                  event.stopPropagation()
                  event.currentTarget.setPointerCapture(event.pointerId)
                  setDraggingSide('in')
                  applyHandleDrag('in', event)
                }}
              />
            </>
          )}
          {next && (
            <>
              <line
                x1={currentX}
                x2={outgoingHandleX}
                y1={yForSpeed(outgoing.speed)}
                y2={yForSpeed(outgoing.speed)}
                stroke="rgb(250 204 21)"
                vectorEffect="non-scaling-stroke"
              />
              <circle
                data-testid="speed-handle-out"
                cx={outgoingHandleX}
                cy={yForSpeed(outgoing.speed)}
                r={draggingSide === 'out' ? 6 : 5}
                fill="rgb(250 204 21)"
                className="cursor-ew-resize"
                onPointerDown={(event) => {
                  event.stopPropagation()
                  event.currentTarget.setPointerCapture(event.pointerId)
                  setDraggingSide('out')
                  applyHandleDrag('out', event)
                }}
              />
            </>
          )}
          {keyframes.map((keyframe) => {
            const nearest = samples.reduce((best, sample) =>
              Math.abs(sample.frame - keyframe.frame) < Math.abs(best.frame - keyframe.frame)
                ? sample
                : best,
            )
            const selected = keyframe.id === current.id
            return (
              <circle
                key={keyframe.id}
                cx={xForFrame(keyframe.frame)}
                cy={yForSpeed(nearest.speed)}
                r={selected ? 5 : 4}
                fill={selected ? 'rgb(250 204 21)' : 'rgb(226 232 240)'}
                stroke="rgb(15 23 42)"
                strokeWidth={2}
                className="cursor-pointer"
                onClick={() => onSelectKeyframe?.(keyframe)}
              />
            )
          })}
        </svg>
        <div className="pointer-events-none absolute bottom-1 left-2 text-[9px] text-muted-foreground">
          0 {property === 'scale' ? '%/s' : 'px/s'}
        </div>
        <div className="pointer-events-none absolute left-2 top-1 text-[9px] text-muted-foreground">
          {maxSpeed.toFixed(1)} {property === 'scale' ? '%/s' : 'px/s'}
        </div>
      </div>
    </div>
  )
}
