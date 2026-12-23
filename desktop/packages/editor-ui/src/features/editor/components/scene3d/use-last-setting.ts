import { useRef } from 'react'

/**
 * Remembers the last value a switch turned off, so turning it on again gives back the person's
 * settings and not the defaults. `scope` names what the value belongs to: another layer or
 * composition starts from its own.
 */
export function useLastSetting<T>(value: T | null, scope: string, createDefault: () => T): () => T {
  const last = useRef<{ scope: string; value: T } | null>(null)
  if (value !== null) last.current = { scope, value }
  return () => (last.current?.scope === scope ? last.current.value : createDefault())
}
