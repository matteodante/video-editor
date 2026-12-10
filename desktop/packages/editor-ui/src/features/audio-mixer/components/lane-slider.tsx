import { memo, useCallback, useEffect, useLayoutEffect, useRef, type KeyboardEvent, type PointerEvent } from 'react'
import { cn } from '@/shared/ui/cn'
import { useLaneControl } from '../hooks/use-lane-control'
import { clamp, type AutomationLane, type AutomationMode } from '../model/mixer-model'

/** A grab this close (px) to the knob drags it from where it is instead of jumping to the pointer. */
const KNOB_GRAB_PX = 10
/** A press this soon (ms) and this close (px) after the previous one is the second press of a double-click. */
const DOUBLE_PRESS_MS = 400
const DOUBLE_PRESS_PX = 4

interface LaneSliderProps {
  stripId: string
  lane: AutomationLane
  orientation: 'vertical' | 'horizontal'
  committed: number
  hasLane: boolean
  automationMode: AutomationMode
  playing: boolean
  fps: number
  min: number
  max: number
  step: number
  resetValue: number
  toFraction: (value: number) => number
  fromFraction: (fraction: number) => number
  formatValue: (value: number) => string
  label: string
  /** Shown when the lane drives the control and it takes no input. */
  lockedHint: string
  /** Where the control's current value is written as text, outside the slider. */
  readoutRef?: React.RefObject<HTMLElement | null>
  className?: string
}

export const LaneSlider = memo(function LaneSlider({
  stripId,
  lane,
  orientation,
  committed,
  hasLane,
  automationMode,
  playing,
  fps,
  min,
  max,
  step,
  resetValue,
  toFraction,
  fromFraction,
  formatValue,
  label,
  lockedHint,
  readoutRef,
  className,
}: LaneSliderProps) {
  const rootRef = useRef<HTMLDivElement | null>(null)
  const knobRef = useRef<HTMLDivElement | null>(null)
  const fillRef = useRef<HTMLDivElement | null>(null)
  const offsetRef = useRef(0)
  const lastPressRef = useRef({ at: -Infinity, x: 0, y: 0 })
  const vertical = orientation === 'vertical'

  const place = useCallback(
    (value: number) => {
      const percent = toFraction(value) * 100
      if (knobRef.current) {
        if (vertical) knobRef.current.style.bottom = `${percent}%`
        else knobRef.current.style.left = `${percent}%`
      }
      if (fillRef.current && !vertical) {
        const centre = toFraction(resetValue) * 100
        fillRef.current.style.left = `${Math.min(centre, percent)}%`
        fillRef.current.style.width = `${Math.abs(percent - centre)}%`
      }
      rootRef.current?.setAttribute('aria-valuenow', value.toFixed(2))
      rootRef.current?.setAttribute('aria-valuetext', formatValue(value))
      if (readoutRef?.current) readoutRef.current.textContent = formatValue(value)
    },
    [formatValue, readoutRef, resetValue, toFraction, vertical],
  )

  const control = useLaneControl({
    stripId,
    lane,
    committed,
    hasLane,
    automationMode,
    playing,
    fps,
    display: place,
  })
  const locked = control.mode === 'lane'

  // The readout lives outside the slider and has no React children: it shows what the knob shows. A
  // readout placed after the slider gets its ref after this layout effect on mount, hence the mount effect.
  const writeReadout = () => {
    if (readoutRef?.current) readoutRef.current.textContent = formatValue(control.displayValue)
  }
  useLayoutEffect(writeReadout)
  useEffect(writeReadout, [])

  const pointerFraction = (event: PointerEvent<HTMLDivElement>): number => {
    const rect = event.currentTarget.getBoundingClientRect()
    const size = vertical ? rect.height : rect.width
    if (size <= 0) return 0
    return vertical ? (rect.bottom - event.clientY) / size : (event.clientX - rect.left) / size
  }

  const valueAt = (event: PointerEvent<HTMLDivElement>): number =>
    fromFraction(clamp(pointerFraction(event) + offsetRef.current, 0, 1))

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (locked || event.button !== 0) return
    // The second press of a double-click leaves the value to the reset that follows.
    const last = lastPressRef.current
    lastPressRef.current = { at: event.timeStamp, x: event.clientX, y: event.clientY }
    if (
      event.timeStamp - last.at < DOUBLE_PRESS_MS &&
      Math.hypot(event.clientX - last.x, event.clientY - last.y) <= DOUBLE_PRESS_PX
    ) {
      return
    }
    event.preventDefault()
    event.stopPropagation()
    event.currentTarget.setPointerCapture?.(event.pointerId)
    const rect = event.currentTarget.getBoundingClientRect()
    const size = vertical ? rect.height : rect.width
    const knobFraction = toFraction(control.displayValue)
    const fraction = pointerFraction(event)
    offsetRef.current =
      Math.abs(knobFraction - fraction) * size <= KNOB_GRAB_PX ? knobFraction - fraction : 0
    control.begin(valueAt(event))
  }

  const handlePointerMove = (event: PointerEvent<HTMLDivElement>) => {
    if (!event.currentTarget.hasPointerCapture?.(event.pointerId)) return
    control.move(valueAt(event))
  }

  const handlePointerUp = (event: PointerEvent<HTMLDivElement>) => {
    event.currentTarget.releasePointerCapture?.(event.pointerId)
    offsetRef.current = 0
    control.end()
  }

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const delta =
      event.key === 'ArrowUp' || event.key === 'ArrowRight'
        ? step
        : event.key === 'ArrowDown' || event.key === 'ArrowLeft'
          ? -step
          : 0
    if (delta === 0 || control.mode !== 'free') return
    event.preventDefault()
    control.commit(Math.round(clamp(control.displayValue + delta, min, max) / step) * step)
  }

  const percent = toFraction(control.displayValue) * 100
  const centre = toFraction(resetValue) * 100

  return (
    <div
      ref={rootRef}
      role="slider"
      tabIndex={locked ? -1 : 0}
      aria-label={label}
      aria-orientation={orientation}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={Number(control.displayValue.toFixed(2))}
      aria-valuetext={formatValue(control.displayValue)}
      aria-disabled={locked || undefined}
      data-tooltip={locked ? lockedHint : label}
      data-control-mode={control.mode}
      className={cn(
        'relative select-none touch-none outline-none focus-visible:ring-1 focus-visible:ring-primary rounded-sm',
        vertical ? 'h-full w-5 cursor-ns-resize' : 'h-3.5 w-full cursor-ew-resize',
        locked && 'cursor-not-allowed',
        className,
      )}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      onDoubleClick={() => control.commit(resetValue)}
      onKeyDown={handleKeyDown}
    >
      {vertical ? (
        <>
          <div className="absolute left-1/2 top-0 bottom-0 w-[2px] -translate-x-1/2 bg-border/70" />
          <div
            className="absolute left-0 right-0 h-px bg-muted-foreground/30"
            style={{ bottom: `${centre}%` }}
          />
        </>
      ) : (
        <>
          <div className="absolute inset-x-0 top-1/2 h-[2px] -translate-y-1/2 bg-border/70" />
          <div
            ref={fillRef}
            className={cn('absolute top-1/2 h-[2px] -translate-y-1/2', locked ? 'bg-amber-400/60' : 'bg-primary/70')}
            style={{ left: `${Math.min(centre, percent)}%`, width: `${Math.abs(percent - centre)}%` }}
          />
          <div
            className="absolute top-0 bottom-0 w-px bg-muted-foreground/40"
            style={{ left: `${centre}%` }}
          />
        </>
      )}
      <div
        ref={knobRef}
        className={cn(
          'pointer-events-none absolute border shadow-[0_1px_3px_rgba(0,0,0,0.6)]',
          vertical
            ? 'left-1/2 h-[18px] w-[18px] -translate-x-1/2 translate-y-1/2 rounded-[3px]'
            : 'top-1/2 h-3 w-2 -translate-x-1/2 -translate-y-1/2 rounded-[2px]',
          locked
            ? 'border-amber-500/50 bg-gradient-to-b from-amber-200/80 to-amber-400/70'
            : control.mode === 'touch'
              ? 'border-red-500/60 bg-gradient-to-b from-red-200 to-red-400'
              : 'border-zinc-500/40 bg-gradient-to-b from-zinc-300 to-zinc-400',
        )}
        style={vertical ? { bottom: `${percent}%` } : { left: `${percent}%` }}
      />
    </div>
  )
})
