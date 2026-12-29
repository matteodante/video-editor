import { memo, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import type React from 'react'
import { useTranslation } from 'react-i18next'
import { Pipette, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { KeyframeToggle } from '@/features/effects/deps/keyframes-contract'
import { KeyedField } from '@/features/effects/deps/timeline-contract'
import {
  AppEyedropperOverlay,
  PropertyRow,
  SliderInput,
} from '@/shared/ui/property-controls'
import { cn } from '@/shared/ui/cn'
import { attachWindowDragListeners } from '@/shared/utils/window-drag-listeners'
import { getEffectDefinitionName, getEffectParamLabel } from '@/features/effects/utils/effect-i18n'
import { hexToRgb01 } from '@/features/effects/utils/wheel-pickers'
import {
  evaluateHueCurve,
  getHueCurvePointsParamKey,
  HUE_CURVE_KINDS,
  HUE_CURVES_MAX_POINTS,
  HUE_CURVES_MIN_GAP,
  isHueCurveNeutral,
  isPeriodicHueCurve,
  readAllHueCurves,
  rgbToHueLumaSat,
  sanitizeHueCurvePoints,
  serializeHueCurvePoints,
  type HueCurveKind,
  type HueCurvePoint,
} from '@/features/effects/utils/hue-curves'
import { EffectPanelHeaderRow } from './effect-panel-header-actions'
import { ParamResetButton } from './param-reset-button'
import type { GpuKeyframePanelProps, GpuParamUpdates } from './panel-props'

interface GpuHueCurvesPanelProps extends GpuKeyframePanelProps {
  layout?: 'sidebar' | 'dock'
  onParamsBatchChange: (effectId: string, updates: GpuParamUpdates) => void
  onParamsBatchLiveChange: (effectId: string, updates: GpuParamUpdates) => void
}

type CurvesDraft = Record<HueCurveKind, HueCurvePoint[]>

interface DragState {
  kind: HueCurveKind
  index: number
}

interface EyedropperSample {
  hex: string
  hue: number
  luma: number
  sat: number
}

const CANVAS_WIDTH = 240
const CANVAS_HEIGHT = 156
const CURVE_SAMPLE_STEPS = 72

const CURVE_TABS: ReadonlyArray<{
  kind: HueCurveKind
  labelKey: string
  shortLabelKey: string
  stroke: string
}> = [
  {
    kind: 'hueVsSat',
    labelKey: 'effects.hueCurves.hueVsSat',
    shortLabelKey: 'effects.hueCurves.hueVsSatShort',
    stroke: '#f472b6',
  },
  {
    kind: 'hueVsHue',
    labelKey: 'effects.hueCurves.hueVsHue',
    shortLabelKey: 'effects.hueCurves.hueVsHueShort',
    stroke: '#38bdf8',
  },
  {
    kind: 'hueVsLuma',
    labelKey: 'effects.hueCurves.hueVsLuma',
    shortLabelKey: 'effects.hueCurves.hueVsLumaShort',
    stroke: '#facc15',
  },
  {
    kind: 'lumaVsSat',
    labelKey: 'effects.hueCurves.lumaVsSat',
    shortLabelKey: 'effects.hueCurves.lumaVsSatShort',
    stroke: '#e5e7eb',
  },
  {
    kind: 'satVsSat',
    labelKey: 'effects.hueCurves.satVsSat',
    shortLabelKey: 'effects.hueCurves.satVsSatShort',
    stroke: '#a78bfa',
  },
]

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value))
}

function buildSampledPath(kind: HueCurveKind, points: readonly HueCurvePoint[]): string {
  const segments: string[] = []
  for (let i = 0; i <= CURVE_SAMPLE_STEPS; i += 1) {
    const x = i / CURVE_SAMPLE_STEPS
    const evalX = isPeriodicHueCurve(kind) && i === CURVE_SAMPLE_STEPS ? 0 : x
    const y = evaluateHueCurve(kind, points, evalX)
    const cmd = i === 0 ? 'M' : 'L'
    segments.push(`${cmd} ${(x * CANVAS_WIDTH).toFixed(2)} ${((1 - y) * CANVAS_HEIGHT).toFixed(2)}`)
  }
  return segments.join(' ')
}

function clampDraggedPoint(
  kind: HueCurveKind,
  points: readonly HueCurvePoint[],
  index: number,
  position: HueCurvePoint,
): HueCurvePoint | null {
  if (index < 0 || index >= points.length) return null
  const y = clamp(position.y, 0, 1)
  const periodic = isPeriodicHueCurve(kind)
  const prev = index > 0 ? points[index - 1] : undefined
  const next = index < points.length - 1 ? points[index + 1] : undefined
  const minX = prev ? prev.x + HUE_CURVES_MIN_GAP : 0
  const maxX = next ? next.x - HUE_CURVES_MIN_GAP : periodic ? 0.995 : 1
  const x = minX > maxX ? (minX + maxX) * 0.5 : clamp(position.x, minX, maxX)
  return { x, y }
}

function findInsertIndex(
  kind: HueCurveKind,
  points: readonly HueCurvePoint[],
  position: HueCurvePoint,
): number | null {
  if (points.length >= HUE_CURVES_MAX_POINTS) return null
  const periodic = isPeriodicHueCurve(kind)
  const x = periodic ? clamp(position.x, 0, 0.995) : clamp(position.x, 0, 1)
  for (const pt of points) {
    if (Math.abs(pt.x - x) < HUE_CURVES_MIN_GAP) return null
    if (periodic && 1 - Math.abs(pt.x - x) < HUE_CURVES_MIN_GAP) return null
  }
  const idx = points.findIndex((pt) => x < pt.x)
  return idx === -1 ? points.length : idx
}

function getIndicatorX(kind: HueCurveKind, sample: EyedropperSample | null): number | null {
  if (!sample) return null
  if (kind === 'lumaVsSat') return sample.luma
  if (kind === 'satVsSat') return sample.sat
  return sample.hue
}

function getKeyboardDelta(event: React.KeyboardEvent<SVGElement>): HueCurvePoint | null {
  const step = event.shiftKey ? 0.05 : 0.01
  if (event.key === 'ArrowLeft') return { x: -step, y: 0 }
  if (event.key === 'ArrowRight') return { x: step, y: 0 }
  if (event.key === 'ArrowDown') return { x: 0, y: -step }
  if (event.key === 'ArrowUp') return { x: 0, y: step }
  return null
}

export const GpuHueCurvesPanel = memo(function GpuHueCurvesPanel({
  itemIds,
  effect,
  gpuEffect,
  definition,
  layout = 'sidebar',
  collapsible = false,
  onEditInColor,
  getKeyframeProperty,
  onParamChange,
  onParamLiveChange,
  onParamsBatchChange,
  onParamsBatchLiveChange,
  onReset,
  onToggle,
  onRemove,
  onMove,
  canMoveUp,
  canMoveDown,
}: GpuHueCurvesPanelProps) {
  const { t } = useTranslation()
  const gradientPrefix = useId().replace(/[^a-zA-Z0-9_-]/g, '')
  const isDock = layout === 'dock'
  const allowCollapse = collapsible && !isDock
  const [collapsed, setCollapsed] = useState(allowCollapse)
  const showBody = !(allowCollapse && collapsed)

  const svgRef = useRef<SVGSVGElement>(null)
  const [activeCurve, setActiveCurve] = useState<HueCurveKind>('hueVsSat')
  const [dragging, setDragging] = useState(false)
  const [picking, setPicking] = useState(false)
  const [eyedropperSample, setEyedropperSample] = useState<EyedropperSample | null>(null)
  const [draft, setDraft] = useState<CurvesDraft>(() => readAllHueCurves(gpuEffect.params))
  const draftRef = useRef(draft)
  const dragRef = useRef<DragState | null>(null)
  const rafRef = useRef<number | null>(null)
  const pendingPositionRef = useRef<HueCurvePoint | null>(null)

  const updateCurveDraft = useCallback((kind: HueCurveKind, points: HueCurvePoint[]) => {
    draftRef.current = { ...draftRef.current, [kind]: points }
    setDraft(draftRef.current)
  }, [])

  useEffect(() => {
    if (dragging) return
    const next = readAllHueCurves(gpuEffect.params)
    draftRef.current = next
    setDraft(next)
  }, [dragging, gpuEffect.params])

  const strengthParam = definition.params.strength
  const strengthDefault = typeof strengthParam?.default === 'number' ? strengthParam.default : 1
  const strengthValue =
    typeof gpuEffect.params.strength === 'number' ? gpuEffect.params.strength : strengthDefault

  const isDefault = useMemo(
    () =>
      Math.abs(strengthValue - strengthDefault) < 1e-4 &&
      HUE_CURVE_KINDS.every((kind) => isHueCurveNeutral(draft[kind])),
    [draft, strengthDefault, strengthValue],
  )

  const activeTab = CURVE_TABS.find((tab) => tab.kind === activeCurve) ?? CURVE_TABS[0]!
  const activeCurveLabel = t(activeTab.labelKey)
  const activePoints = draft[activeCurve]
  const activePath = useMemo(
    () => buildSampledPath(activeCurve, activePoints),
    [activeCurve, activePoints],
  )
  const indicatorX = getIndicatorX(activeCurve, eyedropperSample)

  const getNormalizedPointFromClient = useCallback((clientX: number, clientY: number) => {
    const svg = svgRef.current
    if (!svg) return null
    const rect = svg.getBoundingClientRect()
    if (rect.width <= 0 || rect.height <= 0) return null
    return {
      x: clamp((clientX - rect.left) / rect.width, 0, 1),
      y: clamp(1 - (clientY - rect.top) / rect.height, 0, 1),
    }
  }, [])

  const moveDraggedPoint = useCallback(
    (state: DragState, position: HueCurvePoint): HueCurvePoint[] | null => {
      const points = draftRef.current[state.kind]
      const moved = clampDraggedPoint(state.kind, points, state.index, position)
      if (!moved) return null
      return points.map((pt, idx) => (idx === state.index ? moved : pt))
    },
    [],
  )

  useEffect(() => {
    const flushDragFrame = () => {
      rafRef.current = null
      const state = dragRef.current
      const position = pendingPositionRef.current
      if (!state || !position) return
      const points = moveDraggedPoint(state, position)
      if (!points) return
      updateCurveDraft(state.kind, points)
      onParamsBatchLiveChange(effect.id, {
        [getHueCurvePointsParamKey(state.kind)]: serializeHueCurvePoints(
          points,
          isPeriodicHueCurve(state.kind),
        ),
      })
    }

    const handleMouseMove = (event: MouseEvent) => {
      if (!dragRef.current) return
      const position = getNormalizedPointFromClient(event.clientX, event.clientY)
      if (!position) return
      pendingPositionRef.current = position
      if (rafRef.current === null) {
        rafRef.current = requestAnimationFrame(flushDragFrame)
      }
    }

    const handleMouseUp = (event: MouseEvent) => {
      const state = dragRef.current
      if (!state) return
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current)
        rafRef.current = null
      }
      const position = getNormalizedPointFromClient(event.clientX, event.clientY)
      const moved = position ? moveDraggedPoint(state, position) : null
      const periodic = isPeriodicHueCurve(state.kind)
      const points = sanitizeHueCurvePoints(moved ?? draftRef.current[state.kind], periodic)
      updateCurveDraft(state.kind, points)
      onParamsBatchChange(effect.id, {
        [getHueCurvePointsParamKey(state.kind)]: serializeHueCurvePoints(points, periodic),
      })
      dragRef.current = null
      pendingPositionRef.current = null
      setDragging(false)
    }

    return attachWindowDragListeners(handleMouseMove, handleMouseUp, rafRef)
  }, [
    effect.id,
    getNormalizedPointFromClient,
    moveDraggedPoint,
    onParamsBatchChange,
    onParamsBatchLiveChange,
    updateCurveDraft,
  ])

  const commitPoints = useCallback(
    (kind: HueCurveKind, points: HueCurvePoint[]) => {
      const periodic = isPeriodicHueCurve(kind)
      const sanitized = sanitizeHueCurvePoints(points, periodic)
      updateCurveDraft(kind, sanitized)
      onParamsBatchChange(effect.id, {
        [getHueCurvePointsParamKey(kind)]: serializeHueCurvePoints(sanitized, periodic),
      })
    },
    [effect.id, onParamsBatchChange, updateCurveDraft],
  )

  const handleSvgMouseDown = useCallback(
    (event: React.MouseEvent) => {
      if (!effect.enabled || event.button !== 0 || dragRef.current) return
      const position = getNormalizedPointFromClient(event.clientX, event.clientY)
      if (!position) return

      const points = draftRef.current[activeCurve]
      const insertIndex = findInsertIndex(activeCurve, points, position)
      if (insertIndex === null) return

      event.preventDefault()
      const periodic = isPeriodicHueCurve(activeCurve)
      const newPoint: HueCurvePoint = {
        x: periodic ? clamp(position.x, 0, 0.995) : clamp(position.x, 0, 1),
        y: clamp(position.y, 0, 1),
      }
      const nextPoints = [...points.slice(0, insertIndex), newPoint, ...points.slice(insertIndex)]
      updateCurveDraft(activeCurve, nextPoints)
      onParamsBatchLiveChange(effect.id, {
        [getHueCurvePointsParamKey(activeCurve)]: serializeHueCurvePoints(nextPoints, periodic),
      })
      dragRef.current = { kind: activeCurve, index: insertIndex }
      setDragging(true)
    },
    [
      activeCurve,
      effect.enabled,
      effect.id,
      getNormalizedPointFromClient,
      onParamsBatchLiveChange,
      updateCurveDraft,
    ],
  )

  const handlePointMouseDown = useCallback(
    (event: React.MouseEvent, index: number) => {
      if (!effect.enabled || event.button !== 0) return
      event.preventDefault()
      event.stopPropagation()

      const points = draftRef.current[activeCurve]
      if (event.detail >= 2) {
        const nextPoints = points.filter((_, idx) => idx !== index)
        commitPoints(activeCurve, nextPoints)
        return
      }
      dragRef.current = { kind: activeCurve, index }
      setDragging(true)
    },
    [activeCurve, commitPoints, effect.enabled],
  )

  const handlePointKeyDown = useCallback(
    (event: React.KeyboardEvent<SVGCircleElement>, index: number) => {
      if (!effect.enabled) return
      const points = draftRef.current[activeCurve]
      const point = points[index]
      if (!point) return

      if (event.key === 'Delete' || event.key === 'Backspace') {
        event.preventDefault()
        commitPoints(
          activeCurve,
          points.filter((_, idx) => idx !== index),
        )
        return
      }

      const delta = getKeyboardDelta(event)
      if (!delta) return
      event.preventDefault()
      const moved = clampDraggedPoint(activeCurve, points, index, {
        x: point.x + delta.x,
        y: point.y + delta.y,
      })
      if (!moved) return
      commitPoints(
        activeCurve,
        points.map((pt, idx) => (idx === index ? moved : pt)),
      )
    },
    [activeCurve, commitPoints, effect.enabled],
  )

  const handleResetActiveCurve = useCallback(() => {
    commitPoints(activeCurve, [])
  }, [activeCurve, commitPoints])

  const handlePickedColor = useCallback(
    (hex: string | null) => {
      setPicking(false)
      if (!hex) return
      const rgb = hexToRgb01(hex)
      if (!rgb) return
      const hls = rgbToHueLumaSat(rgb.r, rgb.g, rgb.b)
      const sample: EyedropperSample = { hex, ...hls }
      setEyedropperSample(sample)
      const x = getIndicatorX(activeCurve, sample)
      if (x === null) return
      const current = draftRef.current[activeCurve]
      const y = evaluateHueCurve(activeCurve, current, x)
      const insertIndex = findInsertIndex(activeCurve, current, { x, y })
      if (insertIndex !== null) {
        const next = [...current.slice(0, insertIndex), { x, y }, ...current.slice(insertIndex)]
        commitPoints(activeCurve, next)
      }
    },
    [activeCurve, commitPoints],
  )

  const strengthKeyframe = getKeyframeProperty(effect.id, 'strength')
  const strengthLabel = getEffectParamLabel(t, definition, 'strength')
  const bgGradientId = `${gradientPrefix}-bg-${activeCurve}`

  return (
    <div className="space-y-0">
      <EffectPanelHeaderRow
        label={getEffectDefinitionName(t, definition)}
        effectId={effect.id}
        enabled={effect.enabled}
        isDefault={isDefault}
        onReset={onReset}
        onToggle={onToggle}
        onRemove={onRemove}
        onMove={onMove}
        canMoveUp={canMoveUp}
        canMoveDown={canMoveDown}
        collapsed={allowCollapse ? collapsed : undefined}
        onToggleCollapsed={allowCollapse ? () => setCollapsed((v) => !v) : undefined}
        onEditInColor={onEditInColor}
      />

      {showBody && (
        <div className={cn('space-y-1.5 pb-1', !effect.enabled && 'opacity-50')}>
          {/* Curve tab switcher */}
          <div
            role="tablist"
            aria-label={t('effects.hueCurves.curveTabsAriaLabel')}
            className="grid grid-cols-5 gap-1 px-2 pt-1"
          >
            {CURVE_TABS.map((tab) => {
              const selected = activeCurve === tab.kind
              const modified = !isHueCurveNeutral(draft[tab.kind])
              return (
                <button
                  key={tab.kind}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  data-hue-curve-tab={tab.kind}
                  title={t(tab.labelKey)}
                  onClick={() => setActiveCurve(tab.kind)}
                  className={cn(
                    'relative h-7 rounded-sm border px-1 text-[10px] font-medium transition-colors',
                    selected
                      ? 'border-primary/70 bg-secondary text-foreground'
                      : 'border-border/60 bg-background/40 text-muted-foreground hover:bg-accent hover:text-foreground',
                  )}
                >
                  <span className="truncate">{t(tab.shortLabelKey)}</span>
                  {modified && (
                    <span
                      aria-hidden="true"
                      className="absolute right-0.5 top-0.5 h-1.5 w-1.5 rounded-full"
                      style={{ backgroundColor: tab.stroke }}
                    />
                  )}
                </button>
              )
            })}
          </div>

          {/* Active curve toolbar */}
          <div className="flex items-center justify-between gap-1 px-2">
            <span className="text-[11px] font-medium text-muted-foreground">
              {activeCurveLabel}
            </span>
            <div className="flex items-center gap-1">
              <Button
                variant={picking ? 'default' : 'outline'}
                size="sm"
                className="h-6 gap-1 px-1.5 text-[10px]"
                onClick={() => setPicking(true)}
                disabled={!effect.enabled}
                title={t('effects.hueCurves.pickHueTooltip')}
                aria-label={t('effects.hueCurves.pickHue')}
              >
                <Pipette className="h-3 w-3" />
                {eyedropperSample ? (
                  <span
                    className="h-2.5 w-2.5 rounded-full border border-white/60"
                    style={{ backgroundColor: eyedropperSample.hex }}
                  />
                ) : null}
                <span>{t('effects.hueCurves.pickHue')}</span>
              </Button>
              <Button
                variant="ghost"
                size="sm"
                className="h-6 gap-1 px-1.5 text-[10px]"
                onClick={handleResetActiveCurve}
                disabled={!effect.enabled || activePoints.length === 0}
                title={t('effects.hueCurves.resetCurve')}
                aria-label={t('effects.hueCurves.resetCurve')}
              >
                <RotateCcw className="h-3 w-3" />
                <span>{t('effects.hueCurves.resetCurve')}</span>
              </Button>
            </div>
          </div>

          {/* Interactive curve canvas */}
          <div className="px-2">
            <div className="relative overflow-hidden rounded border border-border/70 bg-black/65">
              <svg
                ref={svgRef}
                data-hue-curves-editor={activeCurve}
                aria-label={t('effects.hueCurves.editorAriaLabel', { curve: activeCurveLabel })}
                viewBox={`0 0 ${CANVAS_WIDTH} ${CANVAS_HEIGHT}`}
                className={cn(
                  'block w-full select-none',
                  effect.enabled ? 'cursor-crosshair' : 'cursor-default',
                )}
                onMouseDown={handleSvgMouseDown}
              >
                <defs>
                  {isPeriodicHueCurve(activeCurve) ? (
                    <linearGradient id={bgGradientId} x1="0%" y1="0%" x2="100%" y2="0%">
                      <stop offset="0%" stopColor="#ef4444" stopOpacity="0.28" />
                      <stop offset="16.67%" stopColor="#eab308" stopOpacity="0.28" />
                      <stop offset="33.33%" stopColor="#22c55e" stopOpacity="0.28" />
                      <stop offset="50%" stopColor="#06b6d4" stopOpacity="0.28" />
                      <stop offset="66.67%" stopColor="#3b82f6" stopOpacity="0.28" />
                      <stop offset="83.33%" stopColor="#d946ef" stopOpacity="0.28" />
                      <stop offset="100%" stopColor="#ef4444" stopOpacity="0.28" />
                    </linearGradient>
                  ) : activeCurve === 'lumaVsSat' ? (
                    <linearGradient id={bgGradientId} x1="0%" y1="0%" x2="100%" y2="0%">
                      <stop offset="0%" stopColor="#09090b" stopOpacity="0.85" />
                      <stop offset="50%" stopColor="#52525b" stopOpacity="0.45" />
                      <stop offset="100%" stopColor="#fafafa" stopOpacity="0.35" />
                    </linearGradient>
                  ) : (
                    <linearGradient id={bgGradientId} x1="0%" y1="0%" x2="100%" y2="0%">
                      <stop offset="0%" stopColor="#71717a" stopOpacity="0.28" />
                      <stop offset="50%" stopColor="#ec4899" stopOpacity="0.28" />
                      <stop offset="100%" stopColor="#f43f5e" stopOpacity="0.42" />
                    </linearGradient>
                  )}
                </defs>

                {/* Spectrum / luma / saturation background */}
                <rect
                  x={0}
                  y={0}
                  width={CANVAS_WIDTH}
                  height={CANVAS_HEIGHT}
                  fill={`url(#${bgGradientId})`}
                />

                {/* Gridlines */}
                {[0.25, 0.5, 0.75].map((grid) => (
                  <g key={grid}>
                    <line
                      x1={grid * CANVAS_WIDTH}
                      y1={0}
                      x2={grid * CANVAS_WIDTH}
                      y2={CANVAS_HEIGHT}
                      stroke="rgba(148,163,184,0.22)"
                      strokeWidth={1}
                    />
                    <line
                      x1={0}
                      y1={grid * CANVAS_HEIGHT}
                      x2={CANVAS_WIDTH}
                      y2={grid * CANVAS_HEIGHT}
                      stroke="rgba(148,163,184,0.22)"
                      strokeWidth={1}
                    />
                  </g>
                ))}

                {/* Neutral center line (y = 0.5) */}
                <line
                  x1={0}
                  y1={CANVAS_HEIGHT * 0.5}
                  x2={CANVAS_WIDTH}
                  y2={CANVAS_HEIGHT * 0.5}
                  stroke="rgba(226,232,240,0.45)"
                  strokeWidth={1}
                  strokeDasharray="4 4"
                />

                {/* Eyedropper hue / luma / sat indicator */}
                {indicatorX !== null && (
                  <line
                    data-eyedropper-indicator="true"
                    x1={indicatorX * CANVAS_WIDTH}
                    y1={0}
                    x2={indicatorX * CANVAS_WIDTH}
                    y2={CANVAS_HEIGHT}
                    stroke={eyedropperSample?.hex ?? '#ffffff'}
                    strokeWidth={1.5}
                    strokeDasharray="2 2"
                  />
                )}

                {/* Sampled vector curve path */}
                <path
                  d={activePath}
                  stroke={activeTab.stroke}
                  strokeWidth={2}
                  fill="none"
                />

                {/* Interactive control points */}
                {activePoints.map((pt, index) => {
                  const cx = pt.x * CANVAS_WIDTH
                  const cy = (1 - pt.y) * CANVAS_HEIGHT
                  return (
                    <g key={`${activeCurve}-${index}`}>
                      <line
                        x1={cx}
                        y1={CANVAS_HEIGHT * 0.5}
                        x2={cx}
                        y2={cy}
                        stroke={activeTab.stroke}
                        strokeWidth={1}
                        opacity={0.35}
                      />
                      <circle
                        data-hue-curve-point={index}
                        tabIndex={effect.enabled ? 0 : -1}
                        role="slider"
                        aria-label={t('effects.hueCurves.pointAriaLabel', {
                          curve: activeCurveLabel,
                          index: index + 1,
                        })}
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={Math.round(pt.y * 100)}
                        aria-valuetext={`${Math.round(pt.x * 100)}%, ${Math.round((pt.y - 0.5) * 200)}%`}
                        cx={cx}
                        cy={cy}
                        r={5}
                        fill={activeTab.stroke}
                        stroke="rgba(3,7,18,0.95)"
                        strokeWidth={1.5}
                        className={effect.enabled ? 'cursor-move' : 'pointer-events-none'}
                        onMouseDown={(event) => handlePointMouseDown(event, index)}
                        onKeyDown={(event) => handlePointKeyDown(event, index)}
                      />
                    </g>
                  )
                })}
              </svg>
            </div>
            <div className="mt-1 text-center text-[10px] text-muted-foreground">
              {t('effects.hueCurves.hint')}
            </div>
          </div>

          {/* Strength slider */}
          <div className="px-2 pb-1.5">
            <PropertyRow label={strengthLabel}>
              <KeyedField itemIds={itemIds} property={strengthKeyframe}>
                <SliderInput
                  value={strengthValue}
                  min={0}
                  max={1}
                  step={0.01}
                  onChange={(v) => onParamChange(effect.id, 'strength', v)}
                  onLiveChange={(v) => onParamLiveChange(effect.id, 'strength', v)}
                  disabled={!effect.enabled}
                  className="min-w-0 flex-1"
                />
                {strengthKeyframe ? (
                  <KeyframeToggle
                    itemIds={itemIds}
                    property={strengthKeyframe}
                    currentValue={strengthValue}
                    disabled={!effect.enabled}
                  />
                ) : null}
                <ParamResetButton
                  effectId={effect.id}
                  paramKey="strength"
                  label={strengthLabel}
                  value={strengthValue}
                  defaultValue={strengthDefault}
                  onParamChange={onParamChange}
                />
              </KeyedField>
            </PropertyRow>
          </div>
        </div>
      )}

      {picking ? <AppEyedropperOverlay onResolve={handlePickedColor} previewOnly /> : null}
    </div>
  )
})
