import { memo, useState, useCallback, useRef, useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { usePropertyDrag } from './use-property-drag'
import { cn } from '@/shared/ui/cn'
import { WRITTEN_VALUE_MS } from './use-typed-text'
import { useEditedTargetChange, usePendingDraft } from './pending-drafts'

type MixedValue = number | 'mixed'

interface SliderInputProps {
  value: MixedValue
  onChange: (value: number) => void
  onLiveChange?: (value: number) => void
  onCancel?: () => void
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
  onCancel,
  liveChangeThrottleMs,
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

  const inputRef = useRef<HTMLInputElement>(null)
  const inputValueRef = useRef('')
  const typedRef = useRef(false)

  const [isHovered, setIsHovered] = useState(false)
  const [showInput, setShowInput] = useState(false)
  const [inputValue, setInputValue] = useState('')
  const [localValue, setLocalValue] = useState<number | null>(null)
  const previousNumericValueRef = useRef(numericValue)

  const showInputRef = useRef(false)
  const isSubmittingRef = useRef(false)
  const cancelEditRef = useRef(false)
  useEditedTargetChange(() => {
    setLocalValue(null)
    setShowInput(false)
    showInputRef.current = false
  })

  useEffect(() => {
    const changed = previousNumericValueRef.current !== numericValue
    previousNumericValueRef.current = numericValue
    if (showInput || localValue === null) return
    if (numericValue === localValue || changed) {
      setLocalValue(null)
      return
    }
    const settling = setTimeout(() => setLocalValue(null), WRITTEN_VALUE_MS)
    return () => clearTimeout(settling)
  }, [numericValue, localValue, showInput])

  const formatDisplay = useCallback(
    (v: number) => {
      if (formatValueProp) return formatValueProp(v)
      const formatted = formatValue(v, step, typedStep)
      return unit ? `${formatted}${unit}` : formatted
    },
    [formatValueProp, step, typedStep, unit],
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
  }, [inputMin, inputMax, typedStep, onChange, parseInputValue, typed])
  commitTextInputRef.current = commitTextInput

  const { onPointerDown, draft, pressed } = usePropertyDrag({
    value: localValue ?? value,
    min,
    max,
    step,
    track: true,
    disabled: disabled || showInput,
    onClick: openTextInput,
    onLiveChange,
    onCancel,
    liveChangeThrottleMs,
    onCommit: (next) => {
      setLocalValue(next)
      onChange(next)
    },
  })
  const displayNumericValue = draft ?? localValue ?? numericValue
  const showMixed = isMixed && draft === null && localValue === null
  const displayValue = showMixed ? mixedLabel : formatDisplay(displayNumericValue)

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

  const isActive = pressed || isHovered
  const isDragging = draft !== null
  const currentFillPct = toFillPercent(displayNumericValue, min, max)

  return (
    <div className={cn('min-w-0 flex-1', className)}>
      <div
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={ariaLabelProp ?? label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={showMixed ? undefined : displayNumericValue}
        aria-valuetext={displayValue}
        aria-disabled={disabled || undefined}
        data-testid={dataTestId}
        title={disabled || showInput ? undefined : t('timeline.keyframeEditor.dragValue', 'Drag left or right. Click to type. Esc cancels.')}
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
        onPointerDown={onPointerDown}
        onDoubleClick={handleDoubleClick}
        onKeyDown={handleTrackKeyDown}
        onMouseEnter={() => setIsHovered(true)}
        onMouseLeave={() => setIsHovered(false)}
      >
        {/* Progress fill */}
        <div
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
            className={cn(
              'absolute right-1.5 top-1/2 -translate-y-1/2 z-10 text-[11px] font-mono tabular-nums leading-none',
              'cursor-ew-resize transition-colors duration-100',
              showMixed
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
