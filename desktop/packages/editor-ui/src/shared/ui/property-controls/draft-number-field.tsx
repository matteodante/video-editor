import { useEffect, useRef, useState, type InputHTMLAttributes } from 'react'
import { useEditedTargetChange, usePendingDraft } from './pending-drafts'

/** How long a stored number stays in its field while the value behind it has not followed. */
export const WRITTEN_VALUE_MS = 1000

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
export function DraftNumberField({ value, onCommit, ...props }: DraftNumberFieldProps) {
  const [draft, setDraft] = useState<string | null>(null)
  const text = useRef('')
  const settling = useRef<ReturnType<typeof setTimeout>>(undefined)

  const store = () => {
    const next = text.current.trim() === '' ? Number.NaN : Number(text.current)
    if (!Number.isFinite(next) || next === value) {
      setDraft(null)
      return
    }
    onCommit(next)
    clearTimeout(settling.current)
    settling.current = setTimeout(() => {
      if (!typed.isHeld()) setDraft(null)
    }, WRITTEN_VALUE_MS)
  }
  const typed = usePendingDraft(store)
  useEditedTargetChange(() => setDraft(null))

  useEffect(() => {
    if (!typed.isHeld()) setDraft(null)
  }, [value, typed])
  useEffect(() => () => clearTimeout(settling.current), [])

  return (
    <input
      {...props}
      type="number"
      value={draft ?? value}
      onChange={(event) => {
        text.current = event.target.value
        setDraft(event.target.value)
        // Typing carries an input type; a step from the arrows does not.
        if ((event.nativeEvent as InputEvent).inputType) {
          typed.hold()
        } else {
          typed.release()
          store()
        }
      }}
      onBlur={() => {
        if (typed.isHeld()) typed.store()
        else setDraft(null)
      }}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.currentTarget.blur()
        if (event.key !== 'Escape') return
        typed.release()
        event.currentTarget.blur()
      }}
    />
  )
}
