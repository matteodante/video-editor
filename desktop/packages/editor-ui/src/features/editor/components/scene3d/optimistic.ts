import type { Dispatch, SetStateAction } from 'react'

/** Shows `pending` until the session answers, and drops it when the session refuses. */
export async function dispatchOptimistic<T extends object>(
  pending: T,
  setPending: Dispatch<SetStateAction<T | null>>,
  send: () => Promise<unknown>,
) {
  setPending(pending)
  const delta = await send().catch(() => null)
  // Refused or dropped commands may leave the revision unchanged. Keep newer edits intact.
  if (!delta) setPending((current) => current === pending ? null : current)
}
