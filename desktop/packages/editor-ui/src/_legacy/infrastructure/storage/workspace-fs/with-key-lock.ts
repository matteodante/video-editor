const chains = new Map<string, Promise<unknown>>()

export async function withKeyLock<T>(key: string, fn: () => Promise<T>): Promise<T> {
  const prev = chains.get(key) ?? Promise.resolve()
  const silencedPrev = prev.catch(() => {})
  const result = silencedPrev.then(fn)
  const silencedResult = result.catch(() => {})
  chains.set(key, silencedResult)
  try {
    return await result
  } finally {
    if (chains.get(key) === silencedResult) {
      chains.delete(key)
    }
  }
}

export function __resetKeyLocksForTesting(): void {
  chains.clear()
}
