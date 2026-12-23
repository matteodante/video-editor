import { useSessionStore } from '@/features/preview/deps/timeline-store'

type Axes = readonly number[]

interface Owner {
  readonly kind: 'layer' | 'camera'
  readonly id: string
  readonly compositionId: string | null | undefined
}

/** Vectors on their way to the engine. */
const onTheWay = new Map<string, Axes>()

const keyOf = ({ kind, id, compositionId }: Owner, group: string) =>
  JSON.stringify([compositionId ?? null, kind, id, group])

/**
 * What an edit of one axis builds on. The document shows a change only once the engine confirms
 * it; until then the vector last sent is the newer one, and the next edit must not undo it.
 */
export function latestAxes(owner: Owner, group: string, stored: Axes): Axes {
  return onTheWay.get(keyOf(owner, group)) ?? stored
}

/** Call it after the edit is sent: `flush` waits only for what is already on its way. */
export function rememberSentAxes(owner: Owner, group: string, values: Axes): void {
  const key = keyOf(owner, group)
  onTheWay.set(key, values)
  const settled = () => {
    if (onTheWay.get(key) === values) onTheWay.delete(key)
  }
  void useSessionStore.getState().flush().then(settled, settled)
}

// An undo takes back what was sent, and another project knows nothing of it.
useSessionStore.subscribe((state, before) => {
  if (state.redoDepth > before.redoDepth || (before.sessionOpen && !state.sessionOpen)) {
    onTheWay.clear()
  }
})
