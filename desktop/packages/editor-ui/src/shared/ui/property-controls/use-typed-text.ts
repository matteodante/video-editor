import { useEffect, useRef, useState } from 'react'
import { useEditedTargetChange, usePendingDraft } from './pending-drafts'

/** How long a stored value stays in its field while the value behind it has not followed. */
export const WRITTEN_VALUE_MS = 1000

/**
 * The text of a field that stores what was typed when it is left. `draft` is null while the field shows
 * `value`. `storeText` returns whether it sent the text: what was sent stays until `value` follows, and
 * gives way to `value` when it was refused, rounded or limited.
 */
export function useTypedText(value: string | number, storeText: (text: string) => boolean) {
  const [draft, setDraft] = useState<string | null>(null)
  const text = useRef('')
  const settling = useRef<ReturnType<typeof setTimeout>>(undefined)

  const store = () => {
    if (!storeText(text.current)) {
      setDraft(null)
      return
    }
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

  return {
    draft,
    type: (next: string) => {
      text.current = next
      setDraft(next)
      typed.hold()
    },
    /** Stores text that is complete as it is, like a step of the arrows. */
    write: (next: string) => {
      text.current = next
      setDraft(next)
      typed.release()
      store()
    },
    leave: () => {
      if (typed.isHeld()) typed.store()
      else setDraft(null)
    },
    drop: () => typed.release(),
  }
}
