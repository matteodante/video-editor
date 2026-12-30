import { useRef, type InputHTMLAttributes } from 'react'
import { usePropertyDrag } from './use-property-drag'
import { useTypedText } from './use-typed-text'

interface DraftNumberFieldProps extends Omit<
  InputHTMLAttributes<HTMLInputElement>,
  'type' | 'value' | 'onChange' | 'onBlur' | 'onKeyDown'
> {
  value: number
  onCommit: (value: number) => void
  onLiveChange?: (value: number) => void
  onCancel?: () => void
}

/**
 * A plain number input that stores what was typed on Enter or when the focus leaves, as one undo
 * step. An emptied field goes back to its value, and Escape drops what was typed. The arrows of
 * the field store at once. A number that was refused, rounded or limited gives way to the real one.
 */
export function DraftNumberField({ value: stored, onCommit, onLiveChange, onCancel, ...props }: DraftNumberFieldProps) {
  const input = useRef<HTMLInputElement>(null)
  const value = Number(stored.toFixed(Math.abs(stored) < 1 ? 4 : 3))
  const typed = useTypedText(value, (text) => {
    const next = text.trim() === '' ? Number.NaN : Number(text)
    if (!Number.isFinite(next) || next === value) return false
    onCommit(next)
    return true
  })

  const drag = usePropertyDrag({
    value: stored,
    min: props.min === undefined ? undefined : Number(props.min),
    max: props.max === undefined ? undefined : Number(props.max),
    step: Number(props.step) || 1,
    disabled: props.disabled || props.readOnly,
    onLiveChange,
    onCancel,
    // Live fields can already display the new value when the pointer is released.
    onCommit: onLiveChange ? onCommit : (next) => typed.write(String(next)),
    onClick: () => {
      input.current?.focus()
      input.current?.select()
    },
  })

  return (
    <input
      {...props}
      type="number"
      ref={input}
      className={`${props.className ?? ''} touch-none enabled:cursor-ew-resize enabled:focus:cursor-text`}
      onPointerDown={drag.onPointerDown}
      value={drag.draft ?? typed.draft ?? value}
      onChange={(event) => {
        // Typing carries an input type; a step from the arrows does not.
        if ((event.nativeEvent as InputEvent).inputType) typed.type(event.target.value)
        else typed.write(event.target.value)
      }}
      onBlur={typed.leave}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.currentTarget.blur()
        if (event.key !== 'Escape') return
        event.preventDefault()
        event.stopPropagation()
        typed.drop()
        event.currentTarget.blur()
      }}
    />
  )
}
