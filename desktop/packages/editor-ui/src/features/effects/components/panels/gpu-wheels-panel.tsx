import { memo, useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import type React from 'react'
import { useTranslation } from 'react-i18next'
import { Pipette, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { KeyframeToggle } from '@/features/effects/deps/keyframes-contract'
import { KeyedField } from '@/features/effects/deps/timeline-contract'
import { AppEyedropperOverlay, PropertyRow, SliderInput } from '@/shared/ui/property-controls'
import { cn } from '@/shared/ui/cn'
import { clamp } from '@/shared/utils/math'
import { getEffectDefinitionName, getEffectParamLabel } from '@/features/effects/utils/effect-i18n'
import {
  hueAmountFromWheelChannels,
  wheelChannelsFromHueAmount,
  type WheelChannels,
} from '@/features/effects/utils/wheel-channels'
import {
  autoBalanceFromFrame,
  blackPointFromPick,
  hexToRgb01,
  luma601,
  whiteBalanceFromPick,
  whitePointFromPick,
} from '@/features/effects/utils/wheel-pickers'
import { EffectPanelHeaderRow } from './effect-panel-header-actions'
import { WheelControl } from './gpu-wheel-control'
import { ParamResetButton } from './param-reset-button'
import type { GpuKeyframePanelProps, GpuParamUpdates } from './panel-props'
import type { GpuEffectDefinition } from '@/infrastructure/gpu-effects'
import type { ItemEffect } from '@/types/effects'
import { getGpuEffectKeyframeProperty } from '@/features/effects/utils/effect-keyframes'

interface GpuWheelsPanelProps extends GpuKeyframePanelProps {
  /** The first clip that has the effect may not be the one on show. */
  keyedOn?: { itemIds: string[]; effect: ItemEffect }
  layout?: 'sidebar' | 'dock'
  onParamsBatchChange: (effectId: string, updates: GpuParamUpdates) => void
  onParamsBatchLiveChange: (effectId: string, updates: GpuParamUpdates) => void
}

const MAX_WHEEL_SIZE = 100
const MAX_DOCK_WHEEL_SIZE = 200
const MIN_WHEEL_SIZE = 64
const MIN_DOCK_WHEEL_SIZE = 44
const GRID_GAP_PX = 4
const DOCK_WHEEL_GRID_GAP_PX = 8
const DOCK_WHEEL_EXTRAS_PX = 76
function readNumberParam(
  definition: GpuEffectDefinition,
  params: Record<string, number | boolean | string>,
  key: string,
  fallback = 0,
) {
  const value = params[key]
  const defaultValue = definition.params[key]?.default
  if (typeof value === 'number') return value
  if (typeof defaultValue === 'number') return defaultValue
  return fallback
}

function clampParamValue(param: GpuEffectDefinition['params'][string] | undefined, value: number) {
  const min = typeof param?.min === 'number' ? param.min : value
  const max = typeof param?.max === 'number' ? param.max : value
  return clamp(value, min, max)
}

const WHEEL_DESCRIPTORS = [
  { labelKey: 'effects.params.lift', hueKey: 'shadowsHue', amountKey: 'shadowsAmount' },
  { labelKey: 'effects.params.gamma', hueKey: 'midtonesHue', amountKey: 'midtonesAmount' },
  { labelKey: 'effects.params.gain', hueKey: 'highlightsHue', amountKey: 'highlightsAmount' },
] as const

interface WheelDisplay {
  scale: number
  bias: number
  step: number
  decimals?: number
}

function toWheelDisplay(display: WheelDisplay, value: number): number {
  return value * display.scale + display.bias
}

function fromWheelDisplay(display: WheelDisplay, value: number): number {
  return (value - display.bias) / display.scale
}

function formatWheelDisplayValue(display: WheelDisplay, value: number): string {
  return value.toFixed(display.decimals ?? getParamDecimals(display.step))
}

const DOCK_PARAM_DISPLAY: Record<string, WheelDisplay> = {
  temperature: { scale: 40, bias: 0, step: 10, decimals: 1 },
  tint: { scale: 1, bias: 0, step: 0.1, decimals: 2 },
  contrast: { scale: 1, bias: 0, step: 0.005, decimals: 3 },
  pivot: { scale: 1, bias: 0, step: 0.005, decimals: 3 },
  midDetail: { scale: 1, bias: 0, step: 0.5, decimals: 2 },
  colorBoost: { scale: 1, bias: 0, step: 0.5, decimals: 2 },
  shadows: { scale: 1, bias: 0, step: 0.5, decimals: 2 },
  highlights: { scale: 1, bias: 0, step: 0.5, decimals: 2 },
  saturation: { scale: 0.5, bias: 50, step: 0.5, decimals: 2 },
  hue: { scale: 1, bias: 0, step: 0.5, decimals: 2 },
  lumMix: { scale: 1, bias: 0, step: 0.5, decimals: 2 },
}

const DOCK_WHEEL_DESCRIPTORS = [
  {
    labelKey: 'effects.params.lift',
    hueKey: 'shadowsHue',
    amountKey: 'shadowsAmount',
    levelKey: 'lift',
    masterChip: true,
    display: { scale: 1, bias: 0, step: 0.01 },
    ring: { min: -2, max: 2, fromDeg: 0 },
  },
  {
    labelKey: 'effects.params.gamma',
    hueKey: 'midtonesHue',
    amountKey: 'midtonesAmount',
    levelKey: 'gamma',
    masterChip: true,
    display: { scale: 1, bias: -1, step: 0.01 },
    ring: { min: 0, max: 2, fromDeg: 0 },
  },
  {
    labelKey: 'effects.params.gain',
    hueKey: 'highlightsHue',
    amountKey: 'highlightsAmount',
    levelKey: 'gain',
    masterChip: true,
    display: { scale: 1, bias: 0, step: 0.01 },
    ring: { min: 0, max: 2, fromDeg: 180 },
  },
  {
    labelKey: 'effects.params.offset',
    hueKey: 'offsetHue',
    amountKey: 'offsetAmount',
    levelKey: 'offset',
    masterChip: false,
    display: { scale: 100, bias: 25, step: 0.25 },
    ring: { min: -2, max: 2, fromDeg: 0 },
  },
] as const

type DockWheelDescriptor = (typeof DOCK_WHEEL_DESCRIPTORS)[number]

const DOCK_TOP_PARAMS = ['temperature', 'tint', 'contrast', 'pivot', 'midDetail'] as const
const DOCK_BOTTOM_PARAMS = [
  'colorBoost',
  'shadows',
  'highlights',
  'saturation',
  'hue',
  'lumMix',
] as const

const PRIMARY_PARAMS = [
  'exposure',
  'contrast',
  'pivot',
  'lift',
  'gamma',
  'gain',
  'offset',
  'blackPoint',
  'whitePoint',
] as const

const TONAL_PARAMS = ['temperature', 'tint', 'saturation'] as const

function getParamDecimals(step: unknown): number {
  if (typeof step !== 'number') return 2
  if (step >= 1) return 0
  if (step >= 0.01) return 2
  return 3
}

function formatParamValue(value: number, step: unknown): string {
  return value.toFixed(getParamDecimals(step))
}

function getDockParamAccent(key: string): string {
  if (key === 'temperature' || key === 'contrast' || key === 'pivot' || key === 'lumMix') {
    return 'from-zinc-200 via-zinc-500 to-zinc-900'
  }
  if (key === 'tint' || key === 'hue') return 'from-cyan-400 via-fuchsia-500 to-amber-300'
  if (key === 'saturation' || key === 'colorBoost') {
    return 'from-red-500 via-green-500 to-blue-500'
  }
  return 'from-zinc-300 via-red-500 to-blue-500'
}

const WHEEL_CHANNEL_INDICES = [0, 1, 2] as const
const WHEEL_CHANNEL_LABELS = ['Red', 'Green', 'Blue'] as const
const WHEEL_CHANNEL_ACCENTS = ['bg-red-500', 'bg-green-500', 'bg-blue-500'] as const

const THUMB_WHEEL_CLASS =
  'mt-1 h-3 w-full cursor-ew-resize appearance-none rounded-full border border-black/80 bg-[repeating-linear-gradient(90deg,rgba(255,255,255,0.22)_0_1px,rgba(0,0,0,0.65)_1px_5px)] shadow-inner disabled:cursor-not-allowed disabled:opacity-60 [&::-moz-range-thumb]:h-3 [&::-moz-range-thumb]:w-3 [&::-moz-range-thumb]:rounded-full [&::-moz-range-thumb]:border [&::-moz-range-thumb]:border-black/80 [&::-moz-range-thumb]:bg-zinc-200 [&::-webkit-slider-thumb]:h-3 [&::-webkit-slider-thumb]:w-3 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:border [&::-webkit-slider-thumb]:border-black/80 [&::-webkit-slider-thumb]:bg-zinc-200'

const DockThumbWheel = memo(function DockThumbWheel({
  ariaLabel,
  name,
  value,
  min,
  max,
  step,
  disabled,
  onLive,
  onCommit,
}: {
  ariaLabel: string
  name: string
  value: number
  min?: number
  max?: number
  step?: number
  disabled: boolean
  onLive: (value: string) => void
  onCommit: (value: string) => void
}) {
  const [dragValue, setDragValue] = useState<string | null>(null)

  const commit = (raw: string) => {
    setDragValue(null)
    onCommit(raw)
  }

  return (
    <input
      aria-label={ariaLabel}
      type="range"
      name={name}
      value={dragValue ?? value}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      onChange={(event) => {
        const raw = event.currentTarget.value
        setDragValue(raw)
        onLive(raw)
      }}
      onPointerUp={(event) => commit(event.currentTarget.value)}
      onPointerCancel={(event) => commit(event.currentTarget.value)}
      onKeyDown={(event) => event.stopPropagation()}
      onKeyUp={(event) => {
        if (dragValue !== null) commit(event.currentTarget.value)
      }}
      onBlur={(event) => {
        if (dragValue !== null) commit(event.currentTarget.value)
      }}
      className={THUMB_WHEEL_CLASS}
    />
  )
})

const SCRUB_THRESHOLD_PX = 3

const DockNumberInput = memo(function DockNumberInput({
  ariaLabel,
  name,
  value,
  min,
  max,
  step = 1,
  decimals: decimalsProp,
  disabled,
  className,
  onLive,
  onCommit,
}: {
  ariaLabel?: string
  name: string
  value: string
  min?: number
  max?: number
  step?: number
  decimals?: number
  disabled: boolean
  className: string
  onLive: (raw: string) => void
  onCommit: (raw: string) => void
}) {
  const inputRef = useRef<HTMLInputElement>(null)
  const [draft, setDraft] = useState<string | null>(null)
  const draftRef = useRef<string | null>(null)
  const dragRef = useRef<{ startX: number; startValue: number; scrubbed: boolean } | null>(null)

  const updateDraft = (raw: string | null) => {
    draftRef.current = raw
    setDraft(raw)
  }

  const decimals = decimalsProp ?? getParamDecimals(step)

  const clampValue = (next: number) => {
    let result = next
    if (min !== undefined) result = Math.max(min, result)
    if (max !== undefined) result = Math.min(max, result)
    return result
  }

  const commit = (raw: string) => {
    updateDraft(null)
    onCommit(raw)
  }

  const revert = () => {
    updateDraft(null)
    onLive(value)
  }

  const handlePointerDown = (event: React.PointerEvent<HTMLInputElement>) => {
    if (disabled || event.button !== 0) return
    if (document.activeElement === inputRef.current) return
    event.preventDefault()
    event.currentTarget.setPointerCapture?.(event.pointerId)
    const parsed = Number(value)
    dragRef.current = {
      startX: event.clientX,
      startValue: Number.isFinite(parsed) ? parsed : 0,
      scrubbed: false,
    }
  }

  const handlePointerMove = (event: React.PointerEvent<HTMLInputElement>) => {
    const drag = dragRef.current
    if (!drag) return
    const dx = event.clientX - drag.startX
    if (!drag.scrubbed && Math.abs(dx) < SCRUB_THRESHOLD_PX) return
    drag.scrubbed = true
    const sensitivity = event.shiftKey ? 0.1 : 1
    const raw = clampValue(drag.startValue + dx * sensitivity * step).toFixed(decimals)
    updateDraft(raw)
    onLive(raw)
  }

  const handlePointerUp = (event: React.PointerEvent<HTMLInputElement>) => {
    const drag = dragRef.current
    dragRef.current = null
    if (!drag) return
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId)
    }
    if (drag.scrubbed) {
      commit(draftRef.current ?? value)
    } else {
      inputRef.current?.focus()
      inputRef.current?.select()
    }
  }

  const handlePointerCancel = () => {
    const drag = dragRef.current
    dragRef.current = null
    if (drag?.scrubbed) revert()
  }

  const stepByKey = (direction: number, fine: boolean) => {
    const parsed = Number(draftRef.current ?? value)
    const current = Number.isFinite(parsed) ? parsed : 0
    const raw = clampValue(current + direction * step * (fine ? 10 : 1)).toFixed(decimals)
    updateDraft(raw)
    onLive(raw)
  }

  return (
    <input
      ref={inputRef}
      aria-label={ariaLabel}
      type="text"
      name={name}
      autoComplete="off"
      inputMode="decimal"
      value={draft ?? value}
      disabled={disabled}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
      onChange={(event) => {
        const raw = event.currentTarget.value
        updateDraft(raw)
        onLive(raw)
      }}
      onKeyDown={(event) => {
        event.stopPropagation()
        if (event.key === 'Enter') {
          if (draftRef.current !== null) commit(event.currentTarget.value)
          event.currentTarget.blur()
        } else if (event.key === 'Escape') {
          if (draftRef.current !== null) revert()
          event.currentTarget.blur()
        } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
          event.preventDefault()
          stepByKey(event.key === 'ArrowUp' ? 1 : -1, event.shiftKey)
        }
      }}
      onKeyUp={(event) => {
        if ((event.key === 'ArrowUp' || event.key === 'ArrowDown') && draftRef.current !== null) {
          commit(event.currentTarget.value)
        }
      }}
      onBlur={(event) => {
        if (draftRef.current !== null) commit(event.currentTarget.value)
      }}
      style={{ touchAction: 'none' }}
      className={cn('cursor-ew-resize select-none focus:cursor-text focus:select-auto', className)}
    />
  )
})

function PointPipette({ className }: { className: string }) {
  return (
    <span className="relative">
      <Pipette className="h-3.5 w-3.5" />
      <span
        aria-hidden="true"
        className={cn('absolute -bottom-0.5 -right-0.5 h-1.5 w-1.5 rounded-full border', className)}
      />
    </span>
  )
}

export const GpuWheelsPanel = memo(function GpuWheelsPanel({
  itemIds,
  effect,
  keyedOn = { itemIds, effect },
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
}: GpuWheelsPanelProps) {
  const { t } = useTranslation()
  const wheelGridRef = useRef<HTMLDivElement>(null)
  const [wheelSize, setWheelSize] = useState(MAX_WHEEL_SIZE)
  const isDock = layout === 'dock'
  const allowCollapse = collapsible && !isDock
  const [collapsed, setCollapsed] = useState(allowCollapse)
  const showBody = !(allowCollapse && collapsed)

  const paramEntries = Object.entries(definition.params)
  const isDefault = paramEntries.every(([key, param]) => gpuEffect.params[key] === param.default)

  const [liveOverlay, setLiveOverlay] = useState<GpuParamUpdates | null>(null)
  useEffect(() => setLiveOverlay(null), [effect.id])
  const displayParams = liveOverlay ? { ...gpuEffect.params, ...liveOverlay } : gpuEffect.params

  const emitLiveParam = (key: string, value: number | boolean | string) => {
    setLiveOverlay((current) => ({ ...current, [key]: value }))
    onParamLiveChange(effect.id, key, value)
  }
  const emitCommitParam = (key: string, value: number | boolean | string) => {
    setLiveOverlay(null)
    onParamChange(effect.id, key, value)
  }
  const emitLiveBatch = (updates: GpuParamUpdates) => {
    setLiveOverlay((current) => ({ ...current, ...updates }))
    onParamsBatchLiveChange(effect.id, updates)
  }
  const emitCommitBatch = (updates: GpuParamUpdates) => {
    setLiveOverlay(null)
    onParamsBatchChange(effect.id, updates)
  }

  useEffect(() => {
    const el = wheelGridRef.current
    if (!el) return

    const updateSize = () => {
      const styles = getComputedStyle(el)
      const paddingX =
        (parseFloat(styles.paddingLeft) || 0) + (parseFloat(styles.paddingRight) || 0)
      const paddingY =
        (parseFloat(styles.paddingTop) || 0) + (parseFloat(styles.paddingBottom) || 0)
      const width = el.clientWidth - paddingX
      const wheelCount = isDock ? DOCK_WHEEL_DESCRIPTORS.length : WHEEL_DESCRIPTORS.length
      const maxSize = isDock ? MAX_DOCK_WHEEL_SIZE : MAX_WHEEL_SIZE
      const minSize = isDock ? MIN_DOCK_WHEEL_SIZE : MIN_WHEEL_SIZE
      const gridGap = isDock ? DOCK_WHEEL_GRID_GAP_PX : GRID_GAP_PX
      const slotWidth = (width - gridGap * (wheelCount - 1)) / wheelCount
      const slotHeight = isDock
        ? el.clientHeight - paddingY - DOCK_WHEEL_EXTRAS_PX
        : Number.POSITIVE_INFINITY
      setWheelSize(clamp(Math.floor(Math.min(slotWidth, slotHeight)), minSize, maxSize))
    }

    updateSize()

    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => updateSize())
    observer.observe(el)
    return () => observer.disconnect()
  }, [isDock])

  const getMasterRingFill = (desc: DockWheelDescriptor) => {
    const level = readNumberParam(definition, displayParams, desc.levelKey)
    const range = desc.ring.max - desc.ring.min
    return range > 0 ? clamp((level - desc.ring.min) / range, 0, 1) : 0
  }

  const [picking, setPicking] = useState(false)
  const pickResolverRef = useRef<((hex: string | null) => void) | null>(null)
  const handlePicked = useCallback((hex: string | null) => {
    setPicking(false)
    const resolve = pickResolverRef.current
    pickResolverRef.current = null
    resolve?.(hex)
  }, [])
  const pickScreenColor = useCallback(
    () =>
      new Promise<{ r: number; g: number; b: number } | null>((resolve) => {
        pickResolverRef.current = (hex) => resolve(hex ? hexToRgb01(hex) : null)
        setPicking(true)
      }),
    [],
  )
  const readCurrent = (key: string) => readNumberParam(definition, displayParams, key)

  const handlePickWhiteBalance = async () => {
    const picked = await pickScreenColor()
    if (!picked) return
    const wb = whiteBalanceFromPick(picked, readCurrent('temperature'), readCurrent('tint'))
    emitCommitBatch({ temperature: wb.temperature, tint: wb.tint })
  }

  const handlePickBlackPoint = async () => {
    const picked = await pickScreenColor()
    if (!picked) return
    emitCommitParam('lift', blackPointFromPick(luma601(picked), readCurrent('lift')))
  }

  const handlePickWhitePoint = async () => {
    const picked = await pickScreenColor()
    if (!picked) return
    emitCommitParam('gain', whitePointFromPick(luma601(picked), readCurrent('gain')))
  }

  const handleAutoBalance = async () => {
    const capture = usePreviewBridgeStore.getState().captureFrameImageData
    if (!capture) return
    const imageData = await capture({ width: 96, height: 54 })
    if (!imageData) return
    const updates = autoBalanceFromFrame(imageData, {
      lift: readCurrent('lift'),
      gain: readCurrent('gain'),
      temperature: readCurrent('temperature'),
      tint: readCurrent('tint'),
    })
    emitCommitBatch({ ...updates })
  }

  const updateParamFromDisplay = (
    key: string,
    display: WheelDisplay,
    rawValue: string,
    mode: 'live' | 'commit',
  ) => {
    const param = definition.params[key]
    if (!param || param.type !== 'number') return
    const next = Number(rawValue)
    if (!Number.isFinite(next)) return
    const clamped = clampParamValue(param, fromWheelDisplay(display, next))
    if (mode === 'live') emitLiveParam(key, clamped)
    else emitCommitParam(key, clamped)
  }

  /** The names of the lanes a control writes to. */
  const lanesOf = (keys: readonly string[]) =>
    keys.flatMap((key) => getGpuEffectKeyframeProperty(keyedOn.effect, key) ?? [])

  const renderDockTool = (
    label: string,
    keys: readonly string[],
    run: () => Promise<void>,
    icon: ReactNode,
  ) => (
    <KeyedField itemIds={keyedOn.itemIds} property={lanesOf(keys)} outerClassName="shrink-0">
      <Button
        variant="ghost"
        size="icon"
        className="h-6 w-6 text-muted-foreground hover:text-foreground"
        disabled={!effect.enabled}
        onClick={() => void run()}
        title={label}
        aria-label={label}
      >
        {icon}
      </Button>
    </KeyedField>
  )

  const renderDockNumberControl = (key: string) => {
    const param = definition.params[key]
    if (!param || param.type !== 'number') return null
    const display = DOCK_PARAM_DISPLAY[key] ?? { scale: 1, bias: 0, step: param.step ?? 1 }
    const value = (displayParams[key] as number) ?? param.default
    const label = getEffectParamLabel(t, definition, key)
    const resetLabel = t('effects.panel.resetParameterToDefault', {
      parameter: label,
      defaultValue: `Reset ${label} to default`,
    })

    return (
      <KeyedField
        key={key}
        itemIds={keyedOn.itemIds}
        property={lanesOf([key])}
        className="flex min-w-[3.5rem] flex-col gap-0.5 overflow-hidden"
      >
        <span
          className="block w-full truncate text-center text-[10px] leading-tight text-muted-foreground"
          title={label}
        >
          {label}
        </span>
        <div className="flex min-w-0 items-center gap-0.5">
          <span className="flex min-w-0 flex-1 flex-col items-center">
            <DockNumberInput
              ariaLabel={label}
              name={`dock-${key}`}
              value={formatWheelDisplayValue(display, toWheelDisplay(display, value))}
              min={typeof param.min === 'number' ? toWheelDisplay(display, param.min) : undefined}
              max={typeof param.max === 'number' ? toWheelDisplay(display, param.max) : undefined}
              step={display.step}
              decimals={display.decimals}
              disabled={!effect.enabled}
              onLive={(raw) => updateParamFromDisplay(key, display, raw, 'live')}
              onCommit={(raw) => updateParamFromDisplay(key, display, raw, 'commit')}
              className="h-5 w-full min-w-0 rounded-[2px] border border-black/80 bg-black/75 px-1 text-center font-mono text-[10px] tabular-nums text-foreground shadow-inner focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
            />
            <span
              aria-hidden="true"
              className={cn(
                'mt-0.5 h-0.5 w-7 rounded-full bg-gradient-to-r',
                getDockParamAccent(key),
              )}
            />
          </span>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="h-4 w-4 shrink-0 text-muted-foreground hover:text-foreground"
            onClick={() => emitCommitParam(key, param.default)}
            disabled={!effect.enabled || Object.is(value, param.default)}
            title={resetLabel}
            aria-label={resetLabel}
          >
            <RotateCcw className="h-2.5 w-2.5" />
          </Button>
        </div>
      </KeyedField>
    )
  }

  const renderDockWheelFields = (desc: DockWheelDescriptor, wheelLabel: string) => {
    const { levelKey, hueKey, amountKey, masterChip, display } = desc
    const levelParam = definition.params[levelKey]
    const amountParam = definition.params[amountKey]
    const levelValue = readNumberParam(definition, displayParams, levelKey)
    const hue = readNumberParam(definition, displayParams, hueKey)
    const amount = readNumberParam(definition, displayParams, amountKey)
    const deviations = wheelChannelsFromHueAmount(hue, amount)
    const levelDisplay = toWheelDisplay(display, levelValue)
    const channels = deviations.map(
      (deviation) => levelDisplay + deviation * display.scale,
    ) as WheelChannels
    const displayMin = toWheelDisplay(display, levelParam?.min ?? 0)
    const displayMax = toWheelDisplay(display, levelParam?.max ?? 0)
    const chipMin = displayMin - display.scale
    const chipMax = displayMax + display.scale
    const chipClass =
      'h-5 w-full min-w-0 rounded-[2px] border border-black/80 bg-black/75 px-0.5 text-center font-mono text-[9px] leading-5 tabular-nums text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'

    const updateLevelFromDisplay = (rawValue: string, mode: 'live' | 'commit') => {
      const next = Number(rawValue)
      if (!Number.isFinite(next)) return
      const clamped = clampParamValue(levelParam, fromWheelDisplay(display, next))
      if (mode === 'live') emitLiveParam(levelKey, clamped)
      else emitCommitParam(levelKey, clamped)
    }

    const updateChannel = (index: 0 | 1 | 2, rawValue: string, mode: 'live' | 'commit') => {
      const next = Number(rawValue)
      if (!Number.isFinite(next)) return
      const edited: WheelChannels = [channels[0], channels[1], channels[2]]
      edited[index] = clamp(next, chipMin, chipMax)
      const mean = (edited[0] + edited[1] + edited[2]) / 3
      const wheel = hueAmountFromWheelChannels([
        (edited[0] - mean) / display.scale,
        (edited[1] - mean) / display.scale,
        (edited[2] - mean) / display.scale,
      ])
      const meanParam = fromWheelDisplay(display, mean)
      const updates = {
        [levelKey]: clampParamValue(levelParam, Math.round(meanParam * 10000) / 10000),
        [hueKey]: Math.round(wheel.hue * 10) / 10,
        [amountKey]: clampParamValue(amountParam, Math.round(wheel.amount * 1000) / 1000),
      }
      if (mode === 'live') emitLiveBatch(updates)
      else emitCommitBatch(updates)
    }

    // A channel is the level and the colour of the wheel together.
    const all = { itemIds: keyedOn.itemIds, property: lanesOf([levelKey, hueKey, amountKey]) }
    const level = { itemIds: keyedOn.itemIds, property: lanesOf([levelKey]) }

    return (
      <div className="w-full max-w-[14rem] px-0.5">
        <div className={cn('grid gap-0.5', masterChip ? 'grid-cols-4' : 'grid-cols-3')}>
          {masterChip && (
            <KeyedField {...level} className="flex min-w-0 flex-col items-center">
              <DockNumberInput
                ariaLabel={wheelLabel}
                name={`dock-${levelKey}`}
                value={formatParamValue(levelDisplay, display.step)}
                min={displayMin}
                max={displayMax}
                step={display.step}
                disabled={!effect.enabled}
                onLive={(raw) => updateLevelFromDisplay(raw, 'live')}
                onCommit={(raw) => updateLevelFromDisplay(raw, 'commit')}
                className={chipClass}
              />
              <span aria-hidden="true" className="mt-0.5 h-0.5 w-7 rounded-full bg-zinc-200" />
            </KeyedField>
          )}
          {WHEEL_CHANNEL_INDICES.map((index) => (
            <KeyedField
              key={WHEEL_CHANNEL_LABELS[index]}
              {...all}
              className="flex min-w-0 flex-col items-center"
            >
              <DockNumberInput
                ariaLabel={`${wheelLabel} ${WHEEL_CHANNEL_LABELS[index]}`}
                name={`dock-${levelKey}-${WHEEL_CHANNEL_LABELS[index].toLowerCase()}`}
                value={formatParamValue(channels[index], display.step)}
                min={chipMin}
                max={chipMax}
                step={display.step}
                disabled={!effect.enabled}
                onLive={(raw) => updateChannel(index, raw, 'live')}
                onCommit={(raw) => updateChannel(index, raw, 'commit')}
                className={chipClass}
              />
              <span
                aria-hidden="true"
                className={cn('mt-0.5 h-0.5 w-7 rounded-full', WHEEL_CHANNEL_ACCENTS[index])}
              />
            </KeyedField>
          ))}
        </div>
        <KeyedField {...level} className="w-full">
          <DockThumbWheel
            ariaLabel={`${wheelLabel} thumb wheel`}
            name={`dock-${levelKey}-thumb`}
            value={levelDisplay}
            min={displayMin}
            max={displayMax}
            step={display.step}
            disabled={!effect.enabled}
            onLive={(raw) => updateLevelFromDisplay(raw, 'live')}
            onCommit={(raw) => updateLevelFromDisplay(raw, 'commit')}
          />
        </KeyedField>
      </div>
    )
  }

  const renderParamRows = (keys: readonly string[]) =>
    keys.map((key) => {
      const param = definition.params[key]
      if (!param) return null
      const value = (displayParams[key] as number) ?? param.default
      const keyframeProperty = getKeyframeProperty(effect.id, key)
      const label = getEffectParamLabel(t, definition, key)
      return (
        <PropertyRow key={key} label={label} className="px-2 [&>span]:w-[84px] [&>span]:min-w-[84px]">
          <KeyedField itemIds={keyedOn.itemIds} property={lanesOf([key])}>
            <SliderInput
              value={value}
              onChange={(v) => emitCommitParam(key, v)}
              onLiveChange={(v) => emitLiveParam(key, v)}
              min={param.min ?? -100}
              max={param.max ?? 100}
              step={param.step ?? 1}
              disabled={!effect.enabled}
              className="flex-1 min-w-0"
            />
            {keyframeProperty ? (
              <KeyframeToggle
                itemIds={itemIds}
                property={keyframeProperty}
                currentValue={value}
                disabled={!effect.enabled}
              />
            ) : null}
            <ParamResetButton
              effectId={effect.id}
              paramKey={key}
              label={label}
              value={value}
              defaultValue={param.default}
              onParamChange={onParamChange}
            />
          </KeyedField>
        </PropertyRow>
      )
    })

  return (
    <div className={cn('space-y-0', isDock && 'flex h-full min-h-0 flex-col overflow-hidden')}>
      {picking && <AppEyedropperOverlay onResolve={handlePicked} previewOnly />}
      <EffectPanelHeaderRow
        label={
          isDock ? t('effects.wheels.primariesColorWheels') : getEffectDefinitionName(t, definition)
        }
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
        onToggleCollapsed={allowCollapse ? () => setCollapsed((value) => !value) : undefined}
        onEditInColor={onEditInColor}
      />

      {showBody &&
        (isDock ? (
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
            <div
              className="grid shrink-0 items-center gap-x-1.5 overflow-x-auto border-b border-border/70 px-2 py-0.5"
              style={{
                gridTemplateColumns: `auto repeat(${DOCK_TOP_PARAMS.length}, minmax(3.5rem, 1fr))`,
              }}
            >
              <div className="flex items-center gap-0.5 pr-1">
                {renderDockTool(
                  t('effects.wheels.autoBalance'),
                  ['lift', 'gain', 'temperature', 'tint'],
                  handleAutoBalance,
                  <span className="flex h-3.5 w-3.5 items-center justify-center rounded-full border border-current text-[8px] font-semibold leading-none">
                    A
                  </span>,
                )}
                {renderDockTool(
                  t('effects.wheels.pickWhiteBalance'),
                  ['temperature', 'tint'],
                  handlePickWhiteBalance,
                  <Pipette className="h-3.5 w-3.5" />,
                )}
                {renderDockTool(
                  t('effects.wheels.pickBlackPoint'),
                  ['lift'],
                  handlePickBlackPoint,
                  <PointPipette className="border-zinc-500 bg-black" />,
                )}
                {renderDockTool(
                  t('effects.wheels.pickWhitePoint'),
                  ['gain'],
                  handlePickWhitePoint,
                  <PointPipette className="border-zinc-600 bg-white" />,
                )}
              </div>
              {DOCK_TOP_PARAMS.map(renderDockNumberControl)}
            </div>
            <div ref={wheelGridRef} className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden px-2 py-1">
              <div className="grid min-h-full grid-cols-[repeat(4,minmax(2.75rem,1fr))] items-center gap-2">
                {DOCK_WHEEL_DESCRIPTORS.map((desc) => (
                  <WheelControl
                    key={desc.labelKey}
                    itemIds={keyedOn.itemIds}
                    discLanes={lanesOf([desc.hueKey, desc.amountKey])}
                    resetLanes={lanesOf([desc.hueKey, desc.amountKey, desc.levelKey])}
                    label={t(desc.labelKey)}
                    hue={(displayParams[desc.hueKey] as number) ?? 0}
                    amount={(displayParams[desc.amountKey] as number) ?? 0}
                    size={wheelSize}
                    disabled={!effect.enabled}
                    dock
                    masterRingFill={getMasterRingFill(desc)}
                    masterRingFromDeg={desc.ring.fromDeg}
                    dockFields={renderDockWheelFields(desc, t(desc.labelKey))}
                    onLiveChange={(hue, amount) => {
                      emitLiveBatch({
                        [desc.hueKey]: hue,
                        [desc.amountKey]: amount,
                      })
                    }}
                    onCommit={(hue, amount) => {
                      emitCommitBatch({
                        [desc.hueKey]: hue,
                        [desc.amountKey]: amount,
                      })
                    }}
                    onReset={() => {
                      emitCommitBatch({
                        [desc.hueKey]: definition.params[desc.hueKey]?.default ?? 0,
                        [desc.amountKey]: definition.params[desc.amountKey]?.default ?? 0,
                        [desc.levelKey]: (definition.params[desc.levelKey]?.default as number) ?? 0,
                      })
                    }}
                  />
                ))}
              </div>
            </div>
            <div
              className="grid shrink-0 items-center gap-x-1.5 overflow-x-auto border-t border-border/70 px-2 py-0.5"
              style={{
                gridTemplateColumns: `repeat(${DOCK_BOTTOM_PARAMS.length}, minmax(3.5rem, 1fr))`,
              }}
            >
              {DOCK_BOTTOM_PARAMS.map(renderDockNumberControl)}
            </div>
          </div>
        ) : (
          <div className="p-2">
            <div ref={wheelGridRef} className="grid grid-cols-3 gap-1">
              {WHEEL_DESCRIPTORS.map((desc) => (
                <WheelControl
                  key={desc.labelKey}
                  itemIds={keyedOn.itemIds}
                  discLanes={lanesOf([desc.hueKey, desc.amountKey])}
                  resetLanes={lanesOf([desc.hueKey, desc.amountKey])}
                  label={t(desc.labelKey)}
                  hue={(displayParams[desc.hueKey] as number) ?? 0}
                  amount={(displayParams[desc.amountKey] as number) ?? 0}
                  size={wheelSize}
                  disabled={!effect.enabled}
                  onLiveChange={(hue, amount) => {
                    emitLiveBatch({
                      [desc.hueKey]: hue,
                      [desc.amountKey]: amount,
                    })
                  }}
                  onCommit={(hue, amount) => {
                    emitCommitBatch({
                      [desc.hueKey]: hue,
                      [desc.amountKey]: amount,
                    })
                  }}
                  onReset={() => {
                    emitCommitBatch({
                      [desc.hueKey]: definition.params[desc.hueKey]?.default ?? 0,
                      [desc.amountKey]: definition.params[desc.amountKey]?.default ?? 0,
                    })
                  }}
                />
              ))}
            </div>
          </div>
        ))}

      {showBody && !isDock && (
        <div className="pb-1.5">
          <div className="px-2 pb-1 pt-1 text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
            {t('effects.wheels.primaries', { defaultValue: 'Primaries' })}
          </div>
          {renderParamRows(PRIMARY_PARAMS)}

          <div className="px-2 pb-1 pt-2 text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
            {t('effects.wheels.balance', { defaultValue: 'Balance' })}
          </div>
          {renderParamRows(TONAL_PARAMS)}
        </div>
      )}
    </div>
  )
})
