import { useCallback, useRef, useState, useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/shared/ui/cn'
import { WRITTEN_VALUE_MS } from './use-typed-text'
import { useEditedTargetChange, usePendingDraft } from './pending-drafts'
import { evaluateMathExpression } from './slider-input'

type MixedValue = number | 'mixed'

interface NumberInputProps {
  value: MixedValue
  onChange: (value: number) => void
  onLiveChange?: (value: number) => void
  label?: string
  'aria-label'?: string
  'data-testid'?: string
  unit?: string
  min?: number
  max?: number
  step?: number
  formatInputValue?: (value: number) => string
  parseInputValue?: (rawValue: string) => number
  disabled?: boolean
  scrubEnabled?: boolean
  placeholder?: string
  className?: string
  unitWidth?: number
  onUnitClick?: () => void
  unitTitle?: string
}

export function NumberInput({
  value,
  onChange,
  onLiveChange,
  label,
  'aria-label': ariaLabel,
  'data-testid': dataTestId,
  unit,
  min,
  max,
  step = 1,
  formatInputValue,
  parseInputValue,
  disabled = false,
  scrubEnabled = true,
  placeholder,
  className,
  unitWidth = 20,
  onUnitClick,
  unitTitle,
}: NumberInputProps) {
  const { t } = useTranslation()
  const inputRef = useRef<HTMLInputElement>(null)
  const [localValue, setLocalValue] = useState(() => {
    if (value === 'mixed') return ''
    if (step >= 1) return String(Math.round(value))
    return value.toFixed(2)
  })
  const [isScrubbing, setIsScrubbing] = useState(false)
  // Only typed text is written back: the field shows a rounded value, so leaving it untouched
  // must not store that rounding.
  const typedTextRef = useRef('')
  const typed = usePendingDraft(() => {
    const text = typedTextRef.current
    const parsed = parseInputValue
      ? parseInputValue(text)
      : (evaluateMathExpression(text) ?? Number.NaN)
    if (Number.isFinite(parsed)) write(clamp(parsed))
    else resetLocalValue()
  })
  // What was just written, shown until the stored value catches up with it.
  const writtenRef = useRef<number | null>(null)
  const settling = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(settling.current), [])
  const scrubStartRef = useRef<{ x: number; startValue: number } | null>(null)
  const scrubValueRef = useRef<number | null>(null)
  const lastLiveChangeRef = useRef<number>(0)
  const LIVE_CHANGE_THROTTLE_MS = 16

  const clamp = useCallback(
    (v: number) => {
      let result = v
      if (min !== undefined) result = Math.max(min, result)
      if (max !== undefined) result = Math.min(max, result)
      return result
    },
    [min, max],
  )

  const formatValue = useCallback(
    (v: number) => {
      if (formatInputValue) return formatInputValue(v)
      if (step >= 1) return String(Math.round(v))
      return v.toFixed(2)
    },
    [formatInputValue, step],
  )

  const resetLocalValue = useCallback(() => {
    const shown = writtenRef.current ?? value
    setLocalValue(shown === 'mixed' ? '' : formatValue(shown))
  }, [value, formatValue])

  const write = useCallback(
    (next: number) => {
      typed.release()
      writtenRef.current = next
      setLocalValue(formatValue(next))
      onChange(next)
      clearTimeout(settling.current)
      settling.current = setTimeout(() => {
        // Refused, or limited to what it was: the stored value will not change any more.
        if (writtenRef.current !== next) return
        writtenRef.current = null
        if (!typed.isHeld() && scrubStartRef.current === null) showStoredRef.current()
      }, WRITTEN_VALUE_MS)
    },
    [formatValue, onChange, typed],
  )
  const showStoredRef = useRef(resetLocalValue)
  showStoredRef.current = resetLocalValue

  const commitLocalValue = () => {
    if (typed.isHeld()) typed.store()
    else resetLocalValue()
  }

  const showStoredValue = () => {
    writtenRef.current = null
    if (!typed.isHeld() && scrubStartRef.current === null) resetLocalValue()
  }
  useEffect(showStoredValue, [resetLocalValue, typed])
  useEditedTargetChange(showStoredValue)

  const handleInputChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    typedTextRef.current = e.target.value
    typed.hold()
    setLocalValue(e.target.value)
  }

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter') {
      commitLocalValue()
      e.currentTarget.blur()
    } else if (e.key === 'Escape') {
      typed.release()
      resetLocalValue()
      e.currentTarget.blur()
    } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      e.preventDefault()
      const shown = writtenRef.current ?? value
      const currentValue = shown === 'mixed' ? 0 : shown
      const multiplier = e.shiftKey ? 10 : 1
      const delta = e.key === 'ArrowUp' ? step * multiplier : -step * multiplier
      write(clamp(currentValue + delta))
    }
  }

  const handleMouseDown = (e: React.MouseEvent) => {
    if (!scrubEnabled || disabled) return
    if (e.target === inputRef.current) return

    const shown = writtenRef.current ?? value
    const startValue = shown === 'mixed' ? 0 : shown
    scrubStartRef.current = { x: e.clientX, startValue }
    scrubValueRef.current = null
    setIsScrubbing(true)

    const handleMouseMove = (moveEvent: MouseEvent) => {
      if (!scrubStartRef.current) return
      const dx = moveEvent.clientX - scrubStartRef.current.x
      const sensitivity = moveEvent.shiftKey ? 0.1 : 1
      const delta = dx * sensitivity * step
      const newValue = clamp(scrubStartRef.current.startValue + delta)
      scrubValueRef.current = newValue
      setLocalValue(formatValue(newValue))
      if (onLiveChange) {
        const now = performance.now()
        if (now - lastLiveChangeRef.current >= LIVE_CHANGE_THROTTLE_MS) {
          lastLiveChangeRef.current = now
          onLiveChange(newValue)
        }
      }
    }

    const handleMouseUp = () => {
      // Null after a click that never moved: there is nothing to store.
      if (scrubValueRef.current !== null) write(scrubValueRef.current)
      setIsScrubbing(false)
      scrubValueRef.current = null
      scrubStartRef.current = null
      window.removeEventListener('mousemove', handleMouseMove)
      window.removeEventListener('mouseup', handleMouseUp)
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur()
      }
    }

    window.addEventListener('mousemove', handleMouseMove)
    window.addEventListener('mouseup', handleMouseUp)
  }

  const isMixed = value === 'mixed'

  const digitCount = Math.max(3, localValue.length)
  const minWidth = `calc(${digitCount}ch + ${(label ? 20 : 0) + (unit ? unitWidth : 0) + 12}px)`

  return (
    <div
      className={cn(
        'relative flex items-center h-7 bg-secondary border border-input rounded-md overflow-hidden transition-colors',
        'focus-within:ring-1 focus-within:ring-ring focus-within:border-ring',
        isScrubbing && 'ring-1 ring-ring border-ring',
        disabled && 'opacity-50 cursor-not-allowed',
        !disabled && scrubEnabled && 'cursor-ew-resize',
        className,
      )}
      style={{ minWidth }}
      onMouseDown={handleMouseDown}
    >
      {/* Label prefix */}
      {label && (
        <span className="pl-2 pr-1 text-[10px] text-muted-foreground select-none pointer-events-none">
          {label}
        </span>
      )}

      {/* Input */}
      <input
        ref={inputRef}
        type="text"
        autoComplete="off"
        data-bwignore="true"
        inputMode="decimal"
        aria-label={ariaLabel ?? label}
        data-testid={dataTestId}
        value={localValue}
        onChange={handleInputChange}
        onBlur={commitLocalValue}
        onKeyDown={handleKeyDown}
        disabled={disabled}
        placeholder={isMixed ? t('common.mixed', 'Mixed') : placeholder}
        className={cn(
          'flex-1 h-full bg-transparent text-xs font-mono tabular-nums text-foreground outline-none',
          'px-1 min-w-0 cursor-text',
          isMixed && 'text-muted-foreground',
        )}
      />

      {/* Unit suffix - fixed width for alignment across different units. With
          onUnitClick it becomes the unit toggle (e.g. frames ⇄ seconds); the
          scrub handler on the wrapper must not also fire, hence stopPropagation. */}
      {onUnitClick ? (
        <button
          type="button"
          onClick={onUnitClick}
          onMouseDown={(event) => event.stopPropagation()}
          disabled={disabled}
          title={unitTitle}
          aria-label={unitTitle}
          className="pr-2 pl-1 text-[10px] text-muted-foreground select-none text-right cursor-pointer hover:text-foreground disabled:cursor-not-allowed"
          style={{ minWidth: unitWidth }}
        >
          {unit}
        </button>
      ) : (
        <span
          className="pr-2 text-[10px] text-muted-foreground select-none pointer-events-none text-right"
          style={{ minWidth: unitWidth }}
        >
          {unit}
        </span>
      )}
    </div>
  )
}
