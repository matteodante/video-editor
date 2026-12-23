import { useEffect, useRef, useState } from 'react'
import { Textarea } from '@/components/ui/textarea'
import { usePendingDraft } from '@/shared/ui/property-controls'
import { WRITTEN_VALUE_MS } from '@/shared/ui/property-controls/draft-number-field'

const COMMIT_AFTER_MS = 1000

interface DraftTextareaProps {
  value: string
  placeholder?: string
  className?: string
  rows?: number
  /** Stores the text: when typing pauses, when the field loses the focus, or when it goes away. */
  onChange: (text: string) => void
  /** Shows the text while it is typed, without storing it. */
  onLiveChange: (text: string) => void
}

/**
 * A text field whose typing shows at once and is stored in one step, so undo takes back what was
 * typed and not one letter. Give it a `key` per edited clip: a draft belongs to the clip it was
 * typed for, and unmounting stores it there. Escape only leaves the field: the text is stored
 * whenever typing pauses, so undo is what takes it back.
 */
export function DraftTextarea({ value, onChange, onLiveChange, ...props }: DraftTextareaProps) {
  const [draft, setDraft] = useState<string | null>(null)
  const text = useRef('')
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const typed = usePendingDraft(() => {
    clearTimeout(timer.current)
    onChange(text.current)
    // A text that was refused gives way to the stored one.
    timer.current = setTimeout(() => setDraft(null), WRITTEN_VALUE_MS)
  })
  useEffect(() => () => clearTimeout(timer.current), [])

  // The stored text caught up, or someone else changed it: the draft has nothing left to say.
  useEffect(() => {
    if (!typed.isHeld()) setDraft(null)
  }, [value, typed])

  return (
    <Textarea
      {...props}
      value={draft ?? value}
      onChange={(event) => {
        text.current = event.target.value
        typed.hold()
        setDraft(event.target.value)
        onLiveChange(event.target.value)
        clearTimeout(timer.current)
        timer.current = setTimeout(typed.store, COMMIT_AFTER_MS)
      }}
      onBlur={typed.store}
      onKeyDown={(event) => {
        if (event.key === 'Escape') event.currentTarget.blur()
      }}
    />
  )
}
