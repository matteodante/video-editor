import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronDown } from 'lucide-react'

import { usePropertyDrag } from '@/shared/ui/property-controls/use-property-drag'
import { Input } from '@/components/ui/input'
import { Slider } from '@/components/ui/slider'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { applyEasingConfig } from '@/shared/utils/easing'
import {
  DEFAULT_SPRING_PARAMS,
  type BezierControlPoints,
  type EasingConfig,
  type EasingType,
  type SpringParameters,
} from '@/types/keyframe'

import { effectiveBezier } from './easings-dev-presets'

/**
 * The easing editor, adapted from easings.dev: a curve canvas on the left, and
 * parameter slider+number rows plus a `Duration` row and a moving-dot Position
 * Preview on the right. For a cubic-bezier easing the rows are `x1 / y1 / x2 /
 * y2`; for a spring they are `tension / friction / mass`. Both the canvas and
 * the preview evaluate the real `EasingConfig`, so a spring shows its actual
 * bounce (not the linear diagonal a spring collapses to as a bezier).
 *
 * `Duration` drives only the preview playback (it is not stored on the keyframe
 * — a segment's real duration is the gap between its two keyframes).
 */

type BezierKey = keyof BezierControlPoints

const BEZIER_INPUT_KEYS = ['x1', 'y1', 'x2', 'y2'] as const
const SPRING_INPUT_KEYS = ['tension', 'friction', 'mass'] as const
type SpringKey = (typeof SPRING_INPUT_KEYS)[number]

const SPRING_LABEL: Record<SpringKey, { key: string; fallback: string }> = {
  tension: { key: 'timeline.keyframeEditor.springTension', fallback: 'Tension' },
  friction: { key: 'timeline.keyframeEditor.springFriction', fallback: 'Friction' },
  mass: { key: 'timeline.keyframeEditor.springMass', fallback: 'Mass' },
}

const SIZE = 176
const PAD = 16
const PLOT = SIZE - PAD * 2
const Y_MIN = -0.7
const Y_MAX = 1.7

const xToPx = (x: number) => PAD + x * PLOT
const yToPx = (y: number) => PAD + ((Y_MAX - y) / (Y_MAX - Y_MIN)) * PLOT

const FIELD_RANGE: Record<BezierKey, { min: number; max: number }> = {
  x1: { min: 0, max: 1 },
  y1: { min: -1, max: 2 },
  x2: { min: 0, max: 1 },
  y2: { min: -1, max: 2 },
}

const SPRING_FIELD_RANGE: Record<
  SpringKey,
  { min: number; max: number; step: number; decimals: number }
> = {
  tension: { min: 1, max: 1000, step: 1, decimals: 1 },
  friction: { min: 1, max: 100, step: 1, decimals: 1 },
  mass: { min: 0.1, max: 10, step: 0.1, decimals: 2 },
}

function clampField(key: BezierKey, value: number): number {
  const { min, max } = FIELD_RANGE[key]
  return Math.max(min, Math.min(max, value))
}

function clampSpringField(key: SpringKey, value: number): number {
  const { min, max } = SPRING_FIELD_RANGE[key]
  return Math.max(min, Math.min(max, value))
}

const BEZIER_PREVIEW_DURATION = 1
function springPreviewDuration({ mass, friction }: SpringParameters): number {
  const decay = friction / (2 * mass)
  const seconds = decay > 0 ? Math.log(100) / decay : BEZIER_PREVIEW_DURATION
  return Math.max(0.15, Math.min(4, seconds))
}

function curvePath(config: EasingConfig): string {
  if (config.type === 'cubic-bezier' && config.bezier) {
    const { x1, y1, x2, y2 } = config.bezier
    const steps = 48
    let d = `M ${xToPx(0)} ${yToPx(0)}`
    for (let i = 1; i <= steps; i++) {
      const t = i / steps
      const mt = 1 - t
      const x = 3 * mt * mt * t * x1 + 3 * mt * t * t * x2 + t * t * t
      const y = 3 * mt * mt * t * y1 + 3 * mt * t * t * y2 + t * t * t
      d += ` L ${xToPx(x)} ${yToPx(y)}`
    }
    return d
  }

  const steps = 64
  let d = `M ${xToPx(0)} ${yToPx(applyEasingConfig(0, config))}`
  for (let i = 1; i <= steps; i++) {
    const t = i / steps
    d += ` L ${xToPx(t)} ${yToPx(applyEasingConfig(t, config))}`
  }
  return d
}

interface EasingCurveEditorProps {
  easing: EasingType
  config: EasingConfig | undefined
  onChangeBezier: (bezier: BezierControlPoints, commit: boolean) => void
  onChangeSpring: (spring: SpringParameters, commit: boolean) => void
  onDragStart?: () => void
  onDragEnd?: () => void
}

export function EasingCurveEditor({
  easing,
  config,
  onChangeBezier,
  onChangeSpring,
  onDragStart,
  onDragEnd,
}: EasingCurveEditorProps) {
  const { t } = useTranslation()
  const [duration, setDuration] = useState(BEZIER_PREVIEW_DURATION)

  const [digitPreview, setDigitPreview] = useState<EasingConfig | null>(null)
  const isSpring = easing === 'spring'
  const bezier = effectiveBezier(easing, digitPreview ?? config)
  const current = digitPreview ?? config
  const spring = current?.type === 'spring' && current.spring ? current.spring : DEFAULT_SPRING_PARAMS
  const previewConfig: EasingConfig = isSpring
    ? { type: 'spring', spring }
    : { type: 'cubic-bezier', bezier }
  const previewDuration = isSpring ? springPreviewDuration(spring) : duration

  const setBezierField = useCallback(
    (key: BezierKey, raw: number, commit: boolean) => {
      onChangeBezier({ ...bezier, [key]: clampField(key, raw) }, commit)
    },
    [onChangeBezier, bezier],
  )

  const setSpringField = useCallback(
    (key: SpringKey, raw: number, commit: boolean) => {
      onChangeSpring({ ...spring, [key]: clampSpringField(key, raw) }, commit)
    },
    [onChangeSpring, spring],
  )

  const setBezierPoint = useCallback(
    (point: 'p1' | 'p2', x: number, y: number, commit: boolean) => {
      const next =
        point === 'p1'
          ? { ...bezier, x1: clampField('x1', x), y1: clampField('y1', y) }
          : { ...bezier, x2: clampField('x2', x), y2: clampField('y2', y) }
      onChangeBezier(next, commit)
    },
    [onChangeBezier, bezier],
  )

  return (
    <div className="flex items-stretch gap-3">
      {/* Square canvas, capped so the sliders keep a usable width; centered
          vertically against the taller controls column. */}
      <div className="aspect-square w-48 shrink-0 self-center">
        <CurveCanvas
          config={previewConfig}
          editableBezier={isSpring ? undefined : bezier}
          onBezierPointChange={isSpring ? undefined : setBezierPoint}
          onDragStart={onDragStart}
          onDragEnd={onDragEnd}
        />
      </div>

      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        {isSpring
          ? SPRING_INPUT_KEYS.map((key) => (
              <SliderRow
                key={key}
                label={t(SPRING_LABEL[key].key, { defaultValue: SPRING_LABEL[key].fallback })}
                value={spring[key]}
                min={SPRING_FIELD_RANGE[key].min}
                max={SPRING_FIELD_RANGE[key].max}
                step={SPRING_FIELD_RANGE[key].step}
                decimals={SPRING_FIELD_RANGE[key].decimals}
                previewDigit={v => setDigitPreview(v === null ? null : { type: 'spring', spring: { ...spring, [key]: v } })}
                onLive={(v) => setSpringField(key, v, false)}
                onCommit={(v) => setSpringField(key, v, true)}
                onDragStart={onDragStart}
                onDragEnd={onDragEnd}
              />
            ))
          : BEZIER_INPUT_KEYS.map((key) => (
              <SliderRow
                key={key}
                label={key}
                value={bezier[key]}
                min={FIELD_RANGE[key].min}
                max={FIELD_RANGE[key].max}
                step={0.01}
                previewDigit={v => setDigitPreview(v === null ? null : { type: 'cubic-bezier', bezier: { ...bezier, [key]: v } })}
                onLive={(v) => setBezierField(key, v, false)}
                onCommit={(v) => setBezierField(key, v, true)}
                onDragStart={onDragStart}
                onDragEnd={onDragEnd}
              />
            ))}
        {!isSpring && (
          <SliderRow
            label={t('timeline.keyframeEditor.duration', { defaultValue: 'Duration' })}
            value={duration}
            min={0.1}
            max={2}
            step={0.05}
            decimals={2}
            onLive={setDuration}
            onCommit={setDuration}
          />
        )}
        <PositionPreview config={previewConfig} duration={previewDuration} />
      </div>
    </div>
  )
}

function CurveCanvas({
  config,
  editableBezier,
  onBezierPointChange,
  onDragStart,
  onDragEnd,
}: {
  config: EasingConfig
  editableBezier?: BezierControlPoints
  onBezierPointChange?: (point: 'p1' | 'p2', x: number, y: number, commit: boolean) => void
  onDragStart?: () => void
  onDragEnd?: () => void
}) {
  const svgRef = useRef<SVGSVGElement>(null)
  const [drag, setDrag] = useState<'p1' | 'p2' | null>(null)
  const draggingRef = useRef(false)
  const onDragEndRef = useRef(onDragEnd)
  onDragEndRef.current = onDragEnd

  useEffect(
    () => () => {
      if (draggingRef.current) {
        draggingRef.current = false
        onDragEndRef.current?.()
      }
    },
    [],
  )

  useEffect(() => {
    if (!drag || !onBezierPointChange) return
    const toBezier = (clientX: number, clientY: number) => {
      const rect = svgRef.current?.getBoundingClientRect()
      if (!rect) return null
      const vx = ((clientX - rect.left) / rect.width) * SIZE
      const vy = ((clientY - rect.top) / rect.height) * SIZE
      return { x: (vx - PAD) / PLOT, y: Y_MAX - ((vy - PAD) / PLOT) * (Y_MAX - Y_MIN) }
    }
    const move = (e: PointerEvent) => {
      const b = toBezier(e.clientX, e.clientY)
      if (b) onBezierPointChange(drag, b.x, b.y, false)
    }
    const up = (e: PointerEvent) => {
      const b = toBezier(e.clientX, e.clientY)
      if (b) onBezierPointChange(drag, b.x, b.y, true)
      setDrag(null)
      if (draggingRef.current) {
        draggingRef.current = false
        onDragEndRef.current?.()
      }
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
    return () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
    }
  }, [drag, onBezierPointChange])

  const startDrag = (point: 'p1' | 'p2') => (e: ReactPointerEvent<SVGElement>) => {
    e.preventDefault()
    if (!draggingRef.current) {
      draggingRef.current = true
      onDragStart?.()
    }
    setDrag(point)
  }

  const dots: string[] = []
  for (let gx = 0; gx <= 8; gx++) {
    for (let gy = 0; gy <= 8; gy++) {
      dots.push(`${PAD + (gx / 8) * PLOT},${PAD + (gy / 8) * PLOT}`)
    }
  }

  const handles =
    editableBezier && onBezierPointChange
      ? ([
          { key: 'p1' as const, hx: editableBezier.x1, hy: editableBezier.y1, ax: 0, ay: 0 },
          { key: 'p2' as const, hx: editableBezier.x2, hy: editableBezier.y2, ax: 1, ay: 1 },
        ] as const)
      : []

  return (
    <svg
      ref={svgRef}
      viewBox={`0 0 ${SIZE} ${SIZE}`}
      className="block h-full w-full touch-none rounded-md border border-border/60 bg-black/40"
      aria-hidden
    >
      {dots.map((d) => {
        const [cx, cy] = d.split(',')
        return <circle key={d} cx={cx} cy={cy} r={0.7} className="fill-white/15" />
      })}
      <line
        x1={xToPx(0)}
        y1={yToPx(0)}
        x2={xToPx(1)}
        y2={yToPx(1)}
        className="stroke-white/10"
        strokeWidth={1}
      />
      <path
        d={curvePath(config)}
        className="fill-none stroke-white"
        strokeWidth={2}
        pointerEvents="none"
      />
      {/* Draggable cubic-bezier control handles + tangent lines (bezier only). */}
      {handles.map((h) => (
        <line
          key={`t-${h.key}`}
          x1={xToPx(h.ax)}
          y1={yToPx(h.ay)}
          x2={xToPx(h.hx)}
          y2={yToPx(h.hy)}
          className="stroke-blue-500"
          strokeWidth={1}
          pointerEvents="none"
        />
      ))}
      <circle cx={xToPx(0)} cy={yToPx(0)} r={2.5} className="fill-white/70" pointerEvents="none" />
      <circle cx={xToPx(1)} cy={yToPx(1)} r={2.5} className="fill-white/70" pointerEvents="none" />
      {handles.map((h) => (
        <g key={`h-${h.key}`} className="cursor-grab" onPointerDown={startDrag(h.key)}>
          {/* Larger transparent hit target for easier grabbing. */}
          <circle cx={xToPx(h.hx)} cy={yToPx(h.hy)} r={9} fill="transparent" />
          <circle
            cx={xToPx(h.hx)}
            cy={yToPx(h.hy)}
            r={drag === h.key ? 5 : 4}
            className="fill-blue-500"
          />
        </g>
      ))}
    </svg>
  )
}

function SliderRow({
  label,
  value,
  min,
  max,
  step,
  decimals = 2,
  previewDigit,
  onLive,
  onCommit,
  onDragStart,
  onDragEnd,
}: {
  label: string
  value: number
  min: number
  max: number
  step: number
  decimals?: number
  previewDigit?: (value: number | null) => void
  onLive: (value: number) => void
  onCommit: (value: number) => void
  onDragStart?: () => void
  onDragEnd?: () => void
}) {
  const [draft, setDraft] = useState<string | null>(null)
  const input = useRef<HTMLInputElement>(null)
  const digits = usePropertyDrag({
    value, min, max, step,
    onClick: () => { input.current?.focus(); input.current?.select() },
    onLiveChange: previewDigit ?? onLive,
    onCancel: () => previewDigit ? previewDigit(null) : onLive(value),
    onCommit: next => {
      previewDigit?.(null)
      onCommit(next)
    },
  })
  const cancelingRef = useRef(false)
  const pointerDraggingRef = useRef(false)
  const onDragEndRef = useRef(onDragEnd)
  onDragEndRef.current = onDragEnd
  const endPointerDrag = useCallback(() => {
    if (!pointerDraggingRef.current) return
    pointerDraggingRef.current = false
    window.removeEventListener('pointerup', endPointerDrag)
    window.removeEventListener('pointercancel', endPointerDrag)
    onDragEndRef.current?.()
  }, [])

  useEffect(() => endPointerDrag, [endPointerDrag])

  const commitDraft = useCallback(() => {
    if (draft === null) return
    const parsed = Number(draft)
    setDraft(null)
    if (Number.isFinite(parsed)) onCommit(parsed)
  }, [draft, onCommit])

  return (
    <label className="flex items-center gap-2 text-[11px] text-muted-foreground">
      <span className="w-14 shrink-0">{label}</span>
      <Slider
        value={[value]}
        min={min}
        max={max}
        step={step}
        onPointerDown={() => {
          if (pointerDraggingRef.current) return
          pointerDraggingRef.current = true
          window.addEventListener('pointerup', endPointerDrag)
          window.addEventListener('pointercancel', endPointerDrag)
          onDragStart?.()
        }}
        onValueChange={(values) => {
          const next = values[0] ?? value
          if (pointerDraggingRef.current) onLive(next)
          else onCommit(next)
        }}
        onValueCommit={endPointerDrag}
        className="min-w-0 flex-1"
        aria-label={label}
      />
      <Input
        autoComplete="off"
        data-bwignore="true"
        ref={input}
        aria-label={label}
        onPointerDown={digits.onPointerDown}
        value={draft ?? (digits.draft ?? value).toFixed(decimals)}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => {
          if (!cancelingRef.current) commitDraft()
          cancelingRef.current = false
        }}
        onKeyDown={(event) => {
          if (event.key === 'Enter') {
            event.preventDefault()
            event.currentTarget.blur()
          }
          if (event.key === 'Escape') {
            event.stopPropagation()
            cancelingRef.current = true
            setDraft(null)
            event.currentTarget.blur()
          }
        }}
        className="h-6 w-14 shrink-0 touch-none cursor-ew-resize focus:cursor-text px-1.5 text-center text-[11px] tabular-nums"
        inputMode="decimal"
      />
    </label>
  )
}

type PreviewMode = 'position' | 'scale' | 'rotate' | 'opacity'
const PREVIEW_MODES: Array<{ mode: PreviewMode; labelKey: string; defaultValue: string }> = [
  {
    mode: 'position',
    labelKey: 'timeline.keyframeEditor.previewPosition',
    defaultValue: 'Position',
  },
  { mode: 'scale', labelKey: 'timeline.keyframeEditor.previewScale', defaultValue: 'Scale' },
  { mode: 'rotate', labelKey: 'timeline.keyframeEditor.previewRotate', defaultValue: 'Rotate' },
  { mode: 'opacity', labelKey: 'timeline.keyframeEditor.previewOpacity', defaultValue: 'Opacity' },
]

function PositionPreview({ config, duration }: { config: EasingConfig; duration: number }) {
  const { t } = useTranslation()
  const [playing, setPlaying] = useState(true)
  const [mode, setMode] = useState<PreviewMode>('position')
  const [pos, setPos] = useState(0)
  const configRef = useRef(config)
  configRef.current = config
  const durationRef = useRef(duration)
  durationRef.current = duration

  useEffect(() => {
    if (!playing) return
    let raf = 0
    const start = performance.now()
    const tick = (now: number) => {
      const dur = Math.max(0.05, durationRef.current)
      const cfg = configRef.current
      const phase = ((now - start) / 1000) % (2 * dur)
      const value =
        phase < dur
          ? applyEasingConfig(phase / dur, cfg)
          : 1 - applyEasingConfig((phase - dur) / dur, cfg)
      setPos(value)
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [playing])

  const active = PREVIEW_MODES.find((m) => m.mode === mode)
  const activeName = active ? t(active.labelKey, { defaultValue: active.defaultValue }) : ''

  return (
    <div className="mt-1 flex flex-col gap-1">
      <div className="flex items-center justify-between text-[10px] text-muted-foreground">
        <DropdownMenu>
          <DropdownMenuTrigger className="flex items-center gap-0.5 rounded hover:text-foreground">
            {activeName} {t('timeline.keyframeEditor.preview', { defaultValue: 'Preview' })}
            <ChevronDown className="size-3" />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="min-w-[7rem]">
            {PREVIEW_MODES.map((m) => (
              <DropdownMenuItem key={m.mode} onSelect={() => setMode(m.mode)}>
                {t(m.labelKey, { defaultValue: m.defaultValue })}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
        <button
          type="button"
          className="rounded px-1 hover:text-foreground"
          onClick={() => setPlaying((p) => !p)}
        >
          {playing
            ? t('timeline.keyframeEditor.pause', { defaultValue: 'Pause' })
            : t('timeline.keyframeEditor.play', { defaultValue: 'Play' })}
        </button>
      </div>
      <div className="relative flex h-20 items-center justify-center overflow-hidden rounded-md border border-border/60 bg-black/40">
        {mode === 'position' ? (
          <>
            <div className="absolute inset-x-3 top-1/2 border-t border-dashed border-white/20" />
            <div
              className="absolute top-1/2 h-3.5 w-3.5 -translate-y-1/2 rounded-full bg-orange-400"
              style={{
                left: `clamp(0px, calc(12px + (100% - 24px) * ${pos} - 7px), calc(100% - 14px))`,
              }}
            />
          </>
        ) : mode === 'rotate' ? (
          <div
            className="relative size-9 rounded-[5px] bg-orange-400"
            style={{ transform: `rotate(${pos * 180}deg)` }}
          >
            <span className="absolute left-1/2 top-1 size-1.5 -translate-x-1/2 rounded-full bg-black/40" />
          </div>
        ) : (
          <div
            className="size-9 rounded-full bg-orange-400"
            style={
              mode === 'scale'
                ? { transform: `scale(${Math.max(0, pos)})` }
                : { opacity: Math.max(0, Math.min(1, pos)) }
            }
          />
        )}
      </div>
    </div>
  )
}
