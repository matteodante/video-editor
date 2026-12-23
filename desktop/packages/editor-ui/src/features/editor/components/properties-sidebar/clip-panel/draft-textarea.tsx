import { useCallback, useEffect, useRef, useState } from 'react'
import { Textarea } from '@/components/ui/textarea'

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
 * typed for, and unmounting stores it there.
 */
export function DraftTextarea({ value, onChange, onLiveChange, ...props }: DraftTextareaProps) {
  const [draft, setDraft] = useState<string | null>(null)
  const pending = useRef<string | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const store = useRef(onChange)
  store.current = onChange

  const commit = useCallback(() => {
    clearTimeout(timer.current)
    const text = pending.current
    if (text === null) return
    pending.current = null
    store.current(text)
  }, [])

  useEffect(() => commit, [commit])

  // The stored text caught up, or someone else changed it: the draft has nothing left to say.
  useEffect(() => {
    if (pending.current === null) setDraft(null)
  }, [value])

  return (
    <Textarea
      {...props}
      value={draft ?? value}
      onChange={(event) => {
        const text = event.target.value
        pending.current = text
        setDraft(text)
        onLiveChange(text)
        clearTimeout(timer.current)
        timer.current = setTimeout(commit, COMMIT_AFTER_MS)
      }}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === 'Escape') event.currentTarget.blur()
        // The editor's undo works on stored steps, so the letters being typed must be one first.
        if (event.key.toLowerCase() === 'z' && (event.ctrlKey || event.metaKey)) commit()
      }}
    />
  )
}
