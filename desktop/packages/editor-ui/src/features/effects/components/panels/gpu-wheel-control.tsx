import { memo, useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import type React from 'react'
import { useTranslation } from 'react-i18next'
import { RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { KeyedField } from '@/features/effects/deps/timeline-contract'
import { cn } from '@/shared/ui/cn'
import { clamp } from '@/shared/utils/math'
import type { AnimatableProperty } from '@/types/keyframe'

const PUCK_RADIUS_PX = 4
const DOCK_RING_THICKNESS = 5
const DOCK_RING_GAP = 3
const DOCK_RING_INSET = DOCK_RING_THICKNESS + DOCK_RING_GAP
const DOCK_RING_COVER_COLOR = '#060607'
const DOCK_RING_METAL_GRADIENT = 'linear-gradient(180deg, #8b8b92 0%, #e4e4e9 55%, #f8f8fa 100%)'

const WHEEL_HUE_CONIC =
  'conic-gradient(from 90deg, #ff3b30, #ff9500, #ffcc00, #34c759, #00c7be, #007aff, #5856d6, #ff2d55, #ff3b30)'
const DOCK_DISC_BACKGROUND = `radial-gradient(circle closest-side, rgba(19,19,22,0.94) 0%, rgba(19,19,22,0.9) 62%, rgba(19,19,22,0.72) 80%, rgba(19,19,22,0.25) 88%, transparent 94%), ${WHEEL_HUE_CONIC}`
const SIDEBAR_DISC_BACKGROUND = `radial-gradient(circle at center, hsl(0 0% 18%) 0%, hsl(0 0% 10%) 26%, transparent 28%), ${WHEEL_HUE_CONIC}`

function getHueAmountFromClient(clientX: number, clientY: number, element: HTMLButtonElement) {
  const rect = element.getBoundingClientRect()
  const cx = rect.left + rect.width / 2
  const cy = rect.top + rect.height / 2
  const dx = clientX - cx
  const dy = clientY - cy
  const dist = Math.sqrt(dx * dx + dy * dy)
  const trackRadius = Math.max(1, rect.width / 2 - PUCK_RADIUS_PX - 1)
  const amount = clamp(dist / trackRadius, 0, 1)
  const hue = ((Math.atan2(dy, dx) * 180) / Math.PI + 360) % 360
  return { hue, amount }
}

interface WheelControlProps {
  itemIds: readonly string[]
  /** The lanes the disc writes to, and the ones its reset writes to. */
  discLanes: readonly AnimatableProperty[]
  resetLanes: readonly AnimatableProperty[]
  label: string
  hue: number
  amount: number
  size: number
  disabled: boolean
  compact?: boolean
  dock?: boolean
  dockFields?: React.ReactNode
  masterRingFill?: number
  masterRingFromDeg?: number
  onLiveChange: (hue: number, amount: number) => void
  onCommit: (hue: number, amount: number) => void
  onReset: () => void
}

function wrapHue(hue: number): number {
  return ((hue % 360) + 360) % 360
}

const KEYBOARD_WHEEL_ACTIONS = {
  ArrowLeft: (hue: number, amount: number) => [hue - 1, amount],
  ArrowRight: (hue: number, amount: number) => [hue + 1, amount],
  ArrowDown: (hue: number, amount: number) => [hue, amount - 0.01],
  ArrowUp: (hue: number, amount: number) => [hue, amount + 0.01],
  Home: (hue: number) => [hue, 0],
  End: (hue: number) => [hue, 1],
} satisfies Record<string, (hue: number, amount: number) => [number, number]>

function getKeyboardWheelTarget(key: string, hue: number, amount: number): [number, number] | null {
  return KEYBOARD_WHEEL_ACTIONS[key as keyof typeof KEYBOARD_WHEEL_ACTIONS]?.(hue, amount) ?? null
}

function DockWheelHeader({
  dock,
  label,
  resetLabel,
  disabled,
  onReset,
  keyed,
}: {
  keyed: (button: ReactNode) => ReactNode
  dock: boolean
  label: string
  resetLabel: string
  disabled: boolean
  onReset: () => void
}) {
  if (!dock) return null
  return (
    <div className="flex h-5 w-full items-center justify-center gap-1">
      <span className="truncate text-[11px] font-semibold text-foreground">{label}</span>
      {keyed(
      <Button
        variant="ghost"
        size="icon"
        className="h-5 w-5 text-muted-foreground"
        onClick={onReset}
        disabled={disabled}
        title={resetLabel}
        aria-label={resetLabel}
      >
        <RotateCcw className="h-3 w-3" />
      </Button>,
      )}
    </div>
  )
}

function DockWheelCrosshair({ dock }: { dock: boolean }) {
  if (!dock) return null
  return (
    <>
      <span className="absolute left-1/2 top-[3%] h-[94%] w-px -translate-x-1/2 bg-white/15" />
      <span className="absolute left-[3%] top-1/2 h-px w-[94%] -translate-y-1/2 bg-white/15" />
    </>
  )
}

function SidebarWheelReadout({
  dock,
  label,
  hue,
  amount,
}: {
  dock: boolean
  label: string
  hue: number
  amount: number
}) {
  if (dock) return null
  return (
    <>
      <div className="text-[10px] text-muted-foreground">{label}</div>
      <div className="text-[10px] font-mono text-muted-foreground">
        {Math.round(hue)} deg | {Math.round(amount * 100)}%
      </div>
    </>
  )
}

function SidebarResetButton({
  compact,
  dock,
  resetLabel,
  disabled,
  onReset,
}: {
  compact: boolean
  dock: boolean
  resetLabel: string
  disabled: boolean
  onReset: () => void
}) {
  if (compact || dock) return null
  return (
    <Button
      variant="ghost"
      size="icon"
      className="h-5 w-5"
      onClick={onReset}
      disabled={disabled}
      title={resetLabel}
      aria-label={resetLabel}
    >
      <RotateCcw className="w-3 h-3" />
    </Button>
  )
}

/** One colour wheel: a disc to drag or step with the keys, and in the dock the ring of its level. */
export const WheelControl = memo(function WheelControl({
  itemIds,
  discLanes,
  resetLanes,
  label,
  hue,
  amount,
  size,
  disabled,
  compact = false,
  dock = false,
  dockFields,
  masterRingFill = 0,
  masterRingFromDeg = 0,
  onLiveChange,
  onCommit,
  onReset,
}: WheelControlProps) {
  const { t } = useTranslation()
  const wheelRef = useRef<HTMLButtonElement>(null)
  const [dragging, setDragging] = useState(false)
  const [localHue, setLocalHue] = useState(hue)
  const [localAmount, setLocalAmount] = useState(clamp(amount, 0, 1))

  useEffect(() => {
    if (!dragging) {
      setLocalHue(hue)
      setLocalAmount(clamp(amount, 0, 1))
    }
  }, [amount, dragging, hue])

  const updateFromPointer = useCallback(
    (event: React.PointerEvent<HTMLButtonElement>) => {
      const el = wheelRef.current
      if (!el) return null
      const next = getHueAmountFromClient(event.clientX, event.clientY, el)
      setLocalHue(next.hue)
      setLocalAmount(next.amount)
      onLiveChange(next.hue, next.amount)
      return next
    },
    [onLiveChange],
  )

  const handlePointerDown = useCallback(
    (event: React.PointerEvent<HTMLButtonElement>) => {
      if (disabled) return
      const el = wheelRef.current
      if (!el) return
      el.setPointerCapture(event.pointerId)
      setDragging(true)
      updateFromPointer(event)
    },
    [disabled, updateFromPointer],
  )

  const handlePointerMove = useCallback(
    (event: React.PointerEvent<HTMLButtonElement>) => {
      if (disabled || !dragging) return
      updateFromPointer(event)
    },
    [disabled, dragging, updateFromPointer],
  )

  const handlePointerUp = useCallback(
    (event: React.PointerEvent<HTMLButtonElement>) => {
      if (disabled || !dragging) return
      const next = updateFromPointer(event)
      if (next) {
        onCommit(next.hue, next.amount)
      } else {
        onCommit(localHue, localAmount)
      }
      setDragging(false)
    },
    [disabled, dragging, localAmount, localHue, onCommit, updateFromPointer],
  )

  const handlePointerCancel = useCallback(() => {
    if (!dragging) return
    onCommit(localHue, localAmount)
    setDragging(false)
  }, [dragging, localAmount, localHue, onCommit])

  const commitKeyboardChange = useCallback(
    (nextHue: number, nextAmount: number) => {
      const normalizedHue = wrapHue(nextHue)
      const normalizedAmount = clamp(nextAmount, 0, 1)
      setLocalHue(normalizedHue)
      setLocalAmount(normalizedAmount)
      onLiveChange(normalizedHue, normalizedAmount)
      onCommit(normalizedHue, normalizedAmount)
    },
    [onCommit, onLiveChange],
  )

  const handleKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLButtonElement>) => {
      if (disabled) return
      const target = getKeyboardWheelTarget(event.key, localHue, localAmount)
      if (!target) return
      event.preventDefault()
      commitKeyboardChange(target[0], target[1])
    },
    [commitKeyboardChange, disabled, localAmount, localHue],
  )

  const discSize = dock ? size - DOCK_RING_INSET * 2 : size
  const displayTrackRadius = discSize / 2 - PUCK_RADIUS_PX - 1
  const puckX = Math.cos((localHue * Math.PI) / 180) * (displayTrackRadius * localAmount)
  const puckY = Math.sin((localHue * Math.PI) / 180) * (displayTrackRadius * localAmount)
  const resetLabel = t('effects.wheels.resetWheel', { name: label })

  const keyed = (lanes: readonly AnimatableProperty[], control: ReactNode) => (
    <KeyedField itemIds={itemIds} property={lanes} outerClassName="shrink-0" className="">
      {control}
    </KeyedField>
  )

  const wheelButton = keyed(
    discLanes,
    <button
      ref={wheelRef}
      type="button"
      disabled={disabled}
      aria-disabled={disabled}
      aria-label={t('effects.wheels.adjustWheel', {
        name: label,
        defaultValue: `Adjust ${label} wheel`,
      })}
      className={`relative rounded-full border border-border/70 ${disabled ? 'opacity-60 cursor-not-allowed' : 'cursor-crosshair'}`}
      style={{
        width: `${discSize}px`,
        height: `${discSize}px`,
        touchAction: 'none',
        boxShadow: dock ? 'inset 0 0 0 1px rgba(255,255,255,0.07)' : undefined,
        backgroundImage: dock ? DOCK_DISC_BACKGROUND : SIDEBAR_DISC_BACKGROUND,
      }}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
      onKeyDown={handleKeyDown}
    >
      <DockWheelCrosshair dock={dock} />
      <div
        className="absolute rounded-full border border-black/60 shadow-sm"
        style={{
          width: `${PUCK_RADIUS_PX * 2}px`,
          height: `${PUCK_RADIUS_PX * 2}px`,
          background: '#f8fafc',
          left: '50%',
          top: '50%',
          transform: `translate(-50%, -50%) translate(${puckX}px, ${puckY}px)`,
        }}
      />
    </button>,
  )

  const ringMask = `radial-gradient(closest-side, transparent calc(100% - ${DOCK_RING_THICKNESS}px), #000 calc(100% - ${DOCK_RING_THICKNESS - 1}px))`
  const revealDeg = clamp(masterRingFill, 0, 1) * 360

  return (
    <div
      className={cn(
        'flex min-w-0 flex-col items-center',
        dock ? 'gap-1' : 'gap-1',
        compact && 'gap-0.5',
      )}
    >
      <DockWheelHeader
        dock={dock}
        label={label}
        resetLabel={resetLabel}
        disabled={disabled}
        onReset={onReset}
        keyed={(button) => keyed(resetLanes, button)}
      />
      {dock ? (
        <div className="relative shrink-0" style={{ width: size, height: size }}>
          <div
            aria-hidden="true"
            className="absolute inset-0 rounded-full"
            style={{
              background: `conic-gradient(from ${masterRingFromDeg}deg, transparent 0deg ${Math.max(0, revealDeg - 2)}deg, ${DOCK_RING_COVER_COLOR} ${revealDeg}deg 360deg), ${DOCK_RING_METAL_GRADIENT}`,
              WebkitMask: ringMask,
              mask: ringMask,
            }}
          />
          <div className="absolute" style={{ left: DOCK_RING_INSET, top: DOCK_RING_INSET }}>
            {wheelButton}
          </div>
        </div>
      ) : (
        wheelButton
      )}
      <SidebarWheelReadout dock={dock} label={label} hue={localHue} amount={localAmount} />
      {dock && dockFields}
      {keyed(
        resetLanes,
        <SidebarResetButton
          compact={compact}
          dock={dock}
          resetLabel={resetLabel}
          disabled={disabled}
          onReset={onReset}
        />,
      )}
    </div>
  )
})
