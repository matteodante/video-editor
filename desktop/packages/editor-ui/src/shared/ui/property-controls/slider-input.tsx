import { memo, useState, useCallback, useRef, useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/shared/ui/cn'
import { WRITTEN_VALUE_MS } from './use-typed-text'
import { storePendingDrafts, useEditedTargetChange, usePendingDraft } from './pending-drafts'

type MixedValue = number | 'mixed'

const LIVE_CHANGE_THROTTLE_MS = 16
const CLICK_THRESHOLD = 3
const DEFAULT_TRACK_WIDTH = 200

export interface ScrubModifiers {
  shiftKey?: boolean
  altKey?: boolean
  ctrlKey?: boolean
  metaKey?: boolean
}

export interface ScrubDeltaParams extends ScrubModifiers {
  currentValue: number
  deltaX: number
  trackWidth: number
  min: number
  max: number
}

interface SliderInputProps {
  value: MixedValue
  onChange: (value: number) => void
  onLiveChange?: (value: number) => void
  liveChangeThrottleMs?: number
  label?: string
  'aria-label'?: string
  'data-testid'?: string
  min: number
  max: number
  /** Limits for a typed value, when they are wider than the slider's own. */
  inputMin?: number
  inputMax?: number
  step?: number
  /** What a typed value is rounded to. In a continuous unit that is finer than the drag. */
  typedStep?: number
  unit?: string
  formatValue?: (value: number) => string
  formatInputValue?: (value: number) => string
  parseInputValue?: (rawValue: string) => number
  disabled?: boolean
  className?: string
}

/**
 * Pure recursive-descent arithmetic expression parser supporting +, -, *, /,
 * unary +/-, parentheses, and decimal numbers. Returns null on invalid syntax,
 * non-finite results, or division by zero.
 */
export function evaluateMathExpression(raw: string): number | null {
  const input = raw.trim()
  if (input.length === 0) return null

  let pos = 0

  const skipWhitespace = () => {
    while (pos < input.length && /\s/.test(input[pos]!)) {
      pos += 1
    }
  }

  const parseNumber = (): number | null => {
    skipWhitespace()
    const start = pos
    let hasDigits = false

    while (pos < input.length && input[pos]! >= '0' && input[pos]! <= '9') {
      hasDigits = true
      pos += 1
    }

    if (pos < input.length && input[pos] === '.') {
      pos += 1
      while (pos < input.length && input[pos]! >= '0' && input[pos]! <= '9') {
        hasDigits = true
        pos += 1
      }
    }

    if (!hasDigits) return null

    if (pos < input.length && (input[pos] === 'e' || input[pos] === 'E')) {
      const expStart = pos
      pos += 1
      if (pos < input.length && (input[pos] === '+' || input[pos] === '-')) {
        pos += 1
      }
      let expDigits = false
      while (pos < input.length && input[pos]! >= '0' && input[pos]! <= '9') {
        expDigits = true
        pos += 1
      }
      if (!expDigits) {
        pos = expStart
      }
    }

    const parsed = Number(input.slice(start, pos))
    return Number.isFinite(parsed) ? parsed : null
  }

  const parseFactor = (): number | null => {
    skipWhitespace()
    if (pos >= input.length) return null

    const ch = input[pos]
    if (ch === '+' || ch === '-') {
      pos += 1
      const operand = parseFactor()
      if (operand === null) return null
      return ch === '-' ? -operand : operand
    }

    if (ch === '(') {
      pos += 1
      const inner = parseExpr()
      if (inner === null) return null
      skipWhitespace()
      if (input[pos] !== ')') return null
      pos += 1
      return inner
    }

    return parseNumber()
  }

  const parseTerm = (): number | null => {
    let left = parseFactor()
    if (left === null) return null

    while (true) {
      skipWhitespace()
      const op = input[pos]
      if (op !== '*' && op !== '/') break
      pos += 1
      const right = parseFactor()
      if (right === null) return null
      if (op === '/') {
        if (right === 0) return null
        left /= right
      } else {
        left *= right
      }
      if (!Number.isFinite(left)) return null
    }

    return left
  }

  const parseExpr = (): number | null => {
    let left = parseTerm()
    if (left === null) return null

    while (true) {
      skipWhitespace()
      const op = input[pos]
      if (op !== '+' && op !== '-') break
      pos += 1
      const right = parseTerm()
      if (right === null) return null
      left = op === '+' ? left + right : left - right
      if (!Number.isFinite(left)) return null
    }

    return left
  }

  const result = parseExpr()
  skipWhitespace()
  if (result === null || pos !== input.length || !Number.isFinite(result)) {
    return null
  }
  return result
}

export function getScrubMultiplier({
  shiftKey,
  altKey,
  ctrlKey,
  metaKey,
}: ScrubModifiers): number {
  if (altKey || ctrlKey || metaKey) return 0.1
  if (shiftKey) return 10
  return 1
}

export function computeScrubValue({
  currentValue,
  deltaX,
  trackWidth,
  min,
  max,
  shiftKey,
  altKey,
  ctrlKey,
  metaKey,
}: ScrubDeltaParams): number {
  if (max <= min) return min
  const safeWidth = trackWidth > 0 ? trackWidth : DEFAULT_TRACK_WIDTH
  const multiplier = getScrubMultiplier({ shiftKey, altKey, ctrlKey, metaKey })
  const deltaValue = (deltaX / safeWidth) * (max - min) * multiplier
  // A stored value can sit outside the track: dragging moves it from there and never jumps to an end.
  const lower = Math.min(min, currentValue)
  const upper = Math.max(max, currentValue)
  return Math.max(lower, Math.min(upper, currentValue + deltaValue))
}

function decimalsForStep(step: number): number {
  if (!Number.isFinite(step) || step <= 0) return 0
  const s = step.toString()
  const expIdx = s.indexOf('e-')
  if (expIdx !== -1) {
    const exp = Number.parseInt(s.slice(expIdx + 2), 10)
    const mantissa = s.slice(0, expIdx)
    const dot = mantissa.indexOf('.')
    const mantissaDecimals = dot === -1 ? 0 : mantissa.length - dot - 1
    return exp + mantissaDecimals
  }
  const dot = s.indexOf('.')
  return dot === -1 ? 0 : s.length - dot - 1
}

function roundToStep(val: number, step: number): number {
  if (!Number.isFinite(step) || step <= 0) return val
  const raw = Math.round(val / step) * step
  return parseFloat(raw.toFixed(decimalsForStep(step)))
}

/** Quantities with a value between any two others. The rest may be counts. */
const CONTINUOUS_UNITS: ReadonlySet<string> = new Set(['px', '°', '%', 'x', 'dB'])

export function defaultTypedStep(step: number, unit: string | undefined): number {
  return unit !== undefined && CONTINUOUS_UNITS.has(unit) ? Math.min(step, 0.01) : step
}

/** The decimals of the drag, or as many of the typed ones as the value has. */
export function formatValue(val: number, step: number, typedStep: number): string {
  const typed = roundToStep(val, typedStep)
  return typed === roundToStep(typed, step) ? typed.toFixed(decimalsForStep(step)) : String(typed)
}

function toFillPercent(val: number, min: number, max: number): number {
  const range = max - min
  if (range <= 0) return 0
  return Math.max(0, Math.min(100, ((val - min) / range) * 100))
}

export const SliderInput = memo(function SliderInput({
  value,
  onChange,
  onLiveChange,
  liveChangeThrottleMs = LIVE_CHANGE_THROTTLE_MS,
  label,
  'aria-label': ariaLabelProp,
  'data-testid': dataTestId,
  min,
  max,
  inputMin = min,
  inputMax = max,
  step = 1,
  unit,
  typedStep = defaultTypedStep(step, unit),
  formatValue: formatValueProp,
  formatInputValue,
  parseInputValue,
  disabled = false,
  className,
}: SliderInputProps) {
  const { t } = useTranslation()
  const mixedLabel = t('common.mixed', 'Mixed')
  const isMixed = value === 'mixed'
  const numericValue = isMixed ? (min + max) / 2 : value

  const trackRef = useRef<HTMLDivElement>(null)
  const fillRef = useRef<HTMLDivElement>(null)
  const valueSpanRef = useRef<HTMLSpanElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const lastLiveChangeRef = useRef<number>(0)
  const pointerDownPos = useRef<{ x: number; y: number } | null>(null)
  const lastClientXRef = useRef<number>(0)
  const accumulatedValueRef = useRef<number>(numericValue)
  const isClickRef = useRef(true)
  const rectRef = useRef<DOMRect | null>(null)
  const inputValueRef = useRef('')
  const typedRef = useRef(false)

  const [fillPercent, setFillPercent] = useState(() => toFillPercent(numericValue, min, max))
  const [isInteracting, setIsInteracting] = useState(false)
  const [isDragging, setIsDragging] = useState(false)
  const [isHovered, setIsHovered] = useState(false)
  const [showInput, setShowInput] = useState(false)
  const [inputValue, setInputValue] = useState('')
  const [localValue, setLocalValue] = useState<number | null>(null)
  const previousNumericValueRef = useRef(numericValue)

  const showInputRef = useRef(false)
  const isSubmittingRef = useRef(false)
  const cancelEditRef = useRef(false)
  const fillPercentRef = useRef(fillPercent)
  const localValueRef = useRef<number | null>(localValue)

  const displayNumericValue = localValue ?? numericValue

  const showStoredValue = () => {
    const nextFillPercent = toFillPercent(numericValue, min, max)
    fillPercentRef.current = nextFillPercent
    setFillPercent(nextFillPercent)
    setLocalValue(null)
  }
  const showStoredValueRef = useRef(showStoredValue)
  showStoredValueRef.current = showStoredValue
  useEditedTargetChange(() => {
    if (isInteracting) return
    showStoredValue()
    setShowInput(false)
    showInputRef.current = false
  })

  useEffect(() => {
    if (!isInteracting) {
      const nextFillPercent = toFillPercent(numericValue, min, max)
      fillPercentRef.current = nextFillPercent
      setFillPercent(nextFillPercent)
    }
  }, [numericValue, min, max, isInteracting])

  useEffect(() => {
    const previousNumericValue = previousNumericValueRef.current
    previousNumericValueRef.current = numericValue

    if (showInput || isInteracting || localValue === null) {
      return
    }

    if (numericValue === localValue || numericValue !== previousNumericValue) {
      setLocalValue(null)
      return
    }
    // Refused, limited, or undone before it was shown: the stored value will not change any more.
    const settling = setTimeout(() => showStoredValueRef.current(), WRITTEN_VALUE_MS)
    return () => clearTimeout(settling)
  }, [numericValue, localValue, isInteracting, showInput])

  const formatDisplay = useCallback(
    (v: number) => {
      if (formatValueProp) return formatValueProp(v)
      const formatted = formatValue(v, step, typedStep)
      return unit ? `${formatted}${unit}` : formatted
    },
    [formatValueProp, step, typedStep, unit],
  )

  const displayValue = isMixed && localValue === null ? mixedLabel : formatDisplay(displayNumericValue)

  const updateDisplayedValue = useCallback(
    (nextLocalValue: number | null) => {
      localValueRef.current = nextLocalValue
      if (showInputRef.current || !valueSpanRef.current) return

      valueSpanRef.current.textContent =
        isMixed && nextLocalValue === null ? mixedLabel : formatDisplay(nextLocalValue ?? numericValue)
    },
    [formatDisplay, isMixed, mixedLabel, numericValue],
  )

  const updateFillVisual = useCallback((nextFillPercent: number) => {
    fillPercentRef.current = nextFillPercent
    const clampedFillPercent = Math.max(0, Math.min(100, nextFillPercent))
    if (fillRef.current) {
      fillRef.current.style.width = `${clampedFillPercent}%`
    }
  }, [])

  useEffect(() => {
    localValueRef.current = localValue
    if (!isInteracting) {
      updateDisplayedValue(localValue)
    }
  }, [isInteracting, localValue, updateDisplayedValue])

  useEffect(() => {
    if (isInteracting) {
      updateFillVisual(fillPercentRef.current)
    } else {
      fillPercentRef.current = fillPercent
      updateFillVisual(fillPercent)
    }
  }, [fillPercent, isInteracting, updateFillVisual])

  const emitLiveChange = useCallback(
    (newValue: number) => {
      const handler = onLiveChange ?? onChange
      if (liveChangeThrottleMs <= 0) {
        handler(newValue)
        return
      }
      const now = performance.now()
      if (now - lastLiveChangeRef.current >= liveChangeThrottleMs) {
        lastLiveChangeRef.current = now
        handler(newValue)
      }
    },
    [liveChangeThrottleMs, onChange, onLiveChange],
  )

  const openTextInput = useCallback(() => {
    const raw = isMixed
      ? ''
      : formatInputValue
        ? formatInputValue(numericValue)
        : formatValue(numericValue, step, typedStep)
    cancelEditRef.current = false
    setShowInput(true)
    showInputRef.current = true
    setInputValue(raw)
    inputValueRef.current = raw
    typedRef.current = false
  }, [formatInputValue, isMixed, numericValue, step, typedStep])

  const commitTextInputRef = useRef<() => void>(undefined)
  const typed = usePendingDraft(() => commitTextInputRef.current?.())

  const commitTextInput = useCallback(() => {
    if (isSubmittingRef.current || cancelEditRef.current) {
      cancelEditRef.current = false
      return
    }
    isSubmittingRef.current = true
    typed.release()

    const raw = inputValueRef.current
    const parsed = parseInputValue
      ? parseInputValue(raw)
      : (evaluateMathExpression(raw) ?? Number.NaN)
    // The text shows a rounded value: writing it back untouched would store the rounding.
    if (typedRef.current && !Number.isNaN(parsed) && Number.isFinite(parsed)) {
      const clamped = Math.max(inputMin, Math.min(inputMax, parsed))
      const rounded = roundToStep(clamped, typedStep)
      const nextFillPercent = toFillPercent(rounded, min, max)
      fillPercentRef.current = nextFillPercent
      localValueRef.current = rounded
      setFillPercent(nextFillPercent)
      setLocalValue(rounded)
      onChange(rounded)
    }

    setShowInput(false)
    showInputRef.current = false

    queueMicrotask(() => {
      isSubmittingRef.current = false
      if (document.activeElement === inputRef.current) {
        inputRef.current?.blur()
      }
    })
  }, [min, max, inputMin, inputMax, typedStep, onChange, parseInputValue, typed])
  commitTextInputRef.current = commitTextInput

  const handlePointerDown = useCallback(
    (e: React.PointerEvent) => {
      if (showInputRef.current || disabled || e.button !== 0) return

      e.preventDefault()
      // The press leaves the focus where it is, so a text being typed is not stored by a blur.
      storePendingDrafts()
      ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
      pointerDownPos.current = { x: e.clientX, y: e.clientY }
      lastClientXRef.current = e.clientX
      accumulatedValueRef.current = numericValue
      isClickRef.current = true
      localValueRef.current = null
      setIsInteracting(true)

      if (trackRef.current) {
        rectRef.current = trackRef.current.getBoundingClientRect()
      }
    },
    [disabled, numericValue],
  )

  const handlePointerMove = useCallback(
    (e: React.PointerEvent) => {
      if (!isInteracting || !pointerDownPos.current) return

      const dxFromDown = e.clientX - pointerDownPos.current.x
      const dyFromDown = e.clientY - pointerDownPos.current.y
      const distance = Math.hypot(dxFromDown, dyFromDown)

      if (isClickRef.current && distance > CLICK_THRESHOLD) {
        isClickRef.current = false
        setIsDragging(true)
      }

      if (!isClickRef.current) {
        const moveDx = e.clientX - lastClientXRef.current
        lastClientXRef.current = e.clientX

        const trackWidth = rectRef.current?.width ?? trackRef.current?.offsetWidth ?? DEFAULT_TRACK_WIDTH
        const nextUnrounded = computeScrubValue({
          currentValue: accumulatedValueRef.current,
          deltaX: moveDx,
          trackWidth,
          min,
          max,
          shiftKey: e.shiftKey,
          altKey: e.altKey,
          ctrlKey: e.ctrlKey,
          metaKey: e.metaKey,
        })
        accumulatedValueRef.current = nextUnrounded

        const rounded = roundToStep(nextUnrounded, step)
        const pct = toFillPercent(rounded, min, max)
        localValueRef.current = rounded
        updateFillVisual(pct)
        updateDisplayedValue(rounded)
        emitLiveChange(rounded)
      }
    },
    [
      isInteracting,
      step,
      min,
      max,
      emitLiveChange,
      updateDisplayedValue,
      updateFillVisual,
    ],
  )

  const finishPointerInteraction = useCallback(
    (allowClickEdit: boolean) => {
      if (!isInteracting) return

      if (showInputRef.current) {
        setIsInteracting(false)
        setIsDragging(false)
        pointerDownPos.current = null
        return
      }

      const wasClick = isClickRef.current
      setIsInteracting(false)
      setIsDragging(false)
      pointerDownPos.current = null

      if (wasClick && allowClickEdit) {
        openTextInput()
        return
      }

      if (!wasClick && localValueRef.current !== null) {
        setFillPercent(fillPercentRef.current)
        setLocalValue(localValueRef.current)
        onChange(localValueRef.current)
      }

      if (document.activeElement === trackRef.current) {
        trackRef.current?.blur()
      }
    },
    [isInteracting, onChange, openTextInput],
  )

  const handlePointerUp = useCallback(() => {
    finishPointerInteraction(true)
  }, [finishPointerInteraction])

  const handlePointerCancel = useCallback(() => {
    finishPointerInteraction(false)
  }, [finishPointerInteraction])

  useEffect(() => {
    if (showInput && inputRef.current) {
      inputRef.current.focus()
      inputRef.current.select()
    }
  }, [showInput])

  const handleDoubleClick = useCallback(
    (e: React.MouseEvent) => {
      if (showInputRef.current || disabled) return
      e.preventDefault()
      openTextInput()
    },
    [disabled, openTextInput],
  )

  const handleTrackKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (showInputRef.current || disabled) return

      if (e.key === 'Enter' || e.key === 'F2') {
        e.preventDefault()
        openTextInput()
        return
      }

      if (
        e.key === 'ArrowRight' ||
        e.key === 'ArrowUp' ||
        e.key === 'ArrowLeft' ||
        e.key === 'ArrowDown'
      ) {
        e.preventDefault()
        const direction = e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 1 : -1
        const keyMultiplier = e.shiftKey ? 10 : 1
        const nextRaw = Math.max(
          Math.min(inputMin, displayNumericValue),
          Math.min(
            Math.max(inputMax, displayNumericValue),
            displayNumericValue + direction * step * keyMultiplier,
          ),
        )
        const rounded = roundToStep(nextRaw, step)
        const nextPct = toFillPercent(rounded, min, max)
        fillPercentRef.current = nextPct
        localValueRef.current = rounded
        setFillPercent(nextPct)
        setLocalValue(rounded)
        onChange(rounded)
      }
    },
    [disabled, displayNumericValue, inputMax, inputMin, max, min, onChange, openTextInput, step],
  )

  const handleInputKeyDown = (e: React.KeyboardEvent) => {
    e.stopPropagation()
    if (e.key === 'Enter') {
      commitTextInput()
    } else if (e.key === 'Escape') {
      cancelEditRef.current = true
      typed.release()
      setShowInput(false)
      showInputRef.current = false
    }
  }

  const handleInputChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    typedRef.current = true
    typed.hold()
    setInputValue(e.target.value)
    inputValueRef.current = e.target.value
  }

  const isActive = isInteracting || isHovered
  const currentFillPct = Math.max(0, Math.min(100, fillPercentRef.current))

  return (
    <div className={cn('min-w-0 flex-1', className)}>
      <div
        ref={trackRef}
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={ariaLabelProp ?? label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={isMixed && localValue === null ? undefined : displayNumericValue}
        aria-valuetext={displayValue}
        aria-disabled={disabled || undefined}
        data-testid={dataTestId}
        className={cn(
          'relative flex items-center h-6 rounded-sm overflow-hidden select-none touch-none outline-none',
          'bg-secondary/70 border border-input/80',
          'transition-colors duration-100',
          'focus-visible:border-primary/70 focus-visible:ring-1 focus-visible:ring-primary/30',
          isActive && 'border-primary/45 bg-secondary',
          isDragging && 'border-primary',
          disabled && 'opacity-50 pointer-events-none',
          !disabled && 'cursor-ew-resize',
        )}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerCancel}
        onDoubleClick={handleDoubleClick}
        onKeyDown={handleTrackKeyDown}
        onMouseEnter={() => setIsHovered(true)}
        onMouseLeave={() => setIsHovered(false)}
      >
        {/* Progress fill */}
        <div
          ref={fillRef}
          className={cn(
            'absolute inset-y-0 left-0 pointer-events-none transition-colors duration-100',
            isDragging
              ? 'bg-primary/24 border-r border-primary/70'
              : isActive
                ? 'bg-primary/18 border-r border-primary/45'
                : 'bg-primary/12',
          )}
          style={{ width: `${currentFillPct}%` }}
        />

        {/* Label (left) */}
        {label && (
          <span className="relative z-10 left-1.5 text-[10px] leading-none text-muted-foreground pointer-events-none truncate pr-16">
            {label}
          </span>
        )}

        {/* Value (right) — scrub horizontally or single-click to edit */}
        {showInput ? (
          <input
            ref={inputRef}
            type="text"
            autoComplete="off"
            data-bwignore="true"
            inputMode="text"
            className="absolute right-1 top-1/2 -translate-y-1/2 z-20 w-16 h-5 text-[11px] font-mono tabular-nums text-foreground text-right bg-background border border-primary rounded-sm px-1 outline-none"
            value={inputValue}
            onChange={handleInputChange}
            onKeyDown={handleInputKeyDown}
            onBlur={commitTextInput}
            onClick={(e) => e.stopPropagation()}
            onPointerDown={(e) => e.stopPropagation()}
          />
        ) : (
          <span
            ref={valueSpanRef}
            className={cn(
              'absolute right-1.5 top-1/2 -translate-y-1/2 z-10 text-[11px] font-mono tabular-nums leading-none',
              'cursor-ew-resize transition-colors duration-100',
              isMixed && localValue === null
                ? 'text-muted-foreground/75'
                : 'text-foreground hover:text-primary hover:underline decoration-primary/60 underline-offset-2',
            )}
          >
            {displayValue}
          </span>
        )}
      </div>
    </div>
  )
})
