import { useEffect, useRef, useState, type InputHTMLAttributes } from 'react'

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
 * the field store at once.
 */
export function DraftNumberField({ value, onCommit, ...props }: DraftNumberFieldProps) {
  const [draft, setDraft] = useState<string | null>(null)
  const typed = useRef<string | null>(null)

  useEffect(() => {
    if (typed.current === null) setDraft(null)
  }, [value])

  const store = (text: string) => {
    typed.current = null
    const next = text.trim() === '' ? Number.NaN : Number(text)
    if (Number.isFinite(next) && next !== value) onCommit(next)
    else setDraft(null)
  }

  return (
    <input
      {...props}
      type="number"
      value={draft ?? value}
      onChange={(event) => {
        const text = event.target.value
        setDraft(text)
        // Typing carries an input type; a step from the arrows does not.
        if ((event.nativeEvent as InputEvent).inputType) typed.current = text
        else store(text)
      }}
      onBlur={() => {
        if (typed.current !== null) store(typed.current)
        else setDraft(null)
      }}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.currentTarget.blur()
        if (event.key !== 'Escape') return
        typed.current = null
        event.currentTarget.blur()
      }}
    />
  )
}
