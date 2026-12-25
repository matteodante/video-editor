import type { InputHTMLAttributes } from 'react'
import { useTypedText } from './use-typed-text'

interface DraftNumberFieldProps extends Omit<
  InputHTMLAttributes<HTMLInputElement>,
  'type' | 'value' | 'onChange' | 'onBlur' | 'onKeyDown'
> {
  value: number
  onCommit: (value: number) => void
}

/**
 * A plain number input that stores what was typed on Enter or when the focus leaves, as one undo
 * step. An emptied field goes back to its value, and Escape drops what was typed. The arrows of
 * the field store at once. A number that was refused, rounded or limited gives way to the real one.
 */
export function DraftNumberField({ value: stored, onCommit, ...props }: DraftNumberFieldProps) {
  const value = Number(stored.toFixed(Math.abs(stored) < 1 ? 4 : 3))
  const typed = useTypedText(value, (text) => {
    const next = text.trim() === '' ? Number.NaN : Number(text)
    if (!Number.isFinite(next) || next === value) return false
    onCommit(next)
    return true
  })

  return (
    <input
      {...props}
      type="number"
      value={typed.draft ?? value}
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
