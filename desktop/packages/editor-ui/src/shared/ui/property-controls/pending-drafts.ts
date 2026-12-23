import { useEffect, useRef, useState } from 'react'

const pending = new Set<() => void>()
const fields = new Set<() => void>()

/**
 * Stores what is still being typed in any field. Call it before something changes the document or
 * takes the fields away: another composition, undo, the end of the page.
 */
export function storePendingDrafts(): void {
  for (const store of [...pending]) store()
}

/** Stores the drafts, then has every field show its own value: the fields edit something else now. */
export function changeEditedTarget(): void {
  storePendingDrafts()
  for (const showValue of [...fields]) showValue()
}

/** Runs `showValue` when a field that stays on screen starts to edit something else. */
export function useEditedTargetChange(showValue: () => void): void {
  const latest = useRef(showValue)
  latest.current = showValue
  useEffect(() => {
    const run = () => latest.current()
    fields.add(run)
    return () => void fields.delete(run)
  }, [])
}

export interface PendingDraft {
  /** The field holds typed text that is not stored yet. */
  hold: () => void
  /** Forgets the typed text. */
  release: () => void
  /** Stores the typed text, if there is any. */
  store: () => void
  isHeld: () => boolean
}

/** Typed text a field has not stored yet. It is stored at the latest when the field goes away. */
export function usePendingDraft(storeText: () => void): PendingDraft {
  const latest = useRef(storeText)
  latest.current = storeText
  const [draft] = useState<PendingDraft>(() => {
    const store = () => {
      if (pending.delete(store)) latest.current()
    }
    return {
      hold: () => void pending.add(store),
      release: () => void pending.delete(store),
      store,
      isHeld: () => pending.has(store),
    }
  })
  useEffect(() => draft.store, [draft])
  return draft
}
