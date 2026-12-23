import { useSessionStore } from '@/features/preview/deps/timeline-store'

type Axes = readonly number[]

/** Vectors on their way to the engine, by layer or camera and group. */
const onTheWay = new Map<string, Axes>()

/**
 * What an edit of one axis builds on. The document shows a change only once the engine confirms
 * it; until then the vector last sent is the newer one, and the next edit must not undo it.
 */
export function latestAxes(id: string, group: string, stored: Axes): Axes {
  return onTheWay.get(`${id}:${group}`) ?? stored
}

export function rememberSentAxes(id: string, group: string, values: Axes): void {
  const key = `${id}:${group}`
  onTheWay.set(key, values)
  const settled = () => {
    if (onTheWay.get(key) === values) onTheWay.delete(key)
  }
  void useSessionStore.getState().flush().then(settled, settled)
}
