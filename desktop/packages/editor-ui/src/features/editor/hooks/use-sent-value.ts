import { useCallback, useState, type Dispatch, type SetStateAction } from 'react'
import { useSessionStore } from '@/features/editor/deps/timeline-store'

export interface SentValue<T> {
  scope: string
  value: T
}

/**
 * Shows `sent` until the stored project says the same. The answer to an earlier edit must not end
 * it, so it waits for the whole queue: only then is the project projected again.
 */
export async function showUntilStored<T>(
  sent: SentValue<T>,
  setSent: Dispatch<SetStateAction<SentValue<T> | null>>,
  send: () => Promise<unknown>,
): Promise<void> {
  setSent(sent)
  const answer = await send().catch(() => null)
  if (answer) await useSessionStore.getState().flush()
  setSent((current) => (current === sent ? null : current))
}

/**
 * A stored value and a way to change it, which shows at once. `scope` names what the value belongs
 * to: a value sent for one clip never shows on another.
 */
export function useSentValue<T>(
  scope: string,
  stored: T,
): [T, (value: T, send: () => Promise<unknown>) => void] {
  const [sent, setSent] = useState<SentValue<T> | null>(null)
  const show = useCallback(
    (value: T, send: () => Promise<unknown>) => {
      void showUntilStored({ scope, value }, setSent, send)
    },
    [scope],
  )
  return [sent?.scope === scope ? sent.value : stored, show]
}
