import { useProjectStore } from '@/features/editor/deps/projects'
import { getActiveSessionCompositionId, useSessionStore } from '@/features/editor/deps/timeline-store'

const lastSettings = new Map<string, unknown>()

// A project opened again starts from what it has stored.
useSessionStore.subscribe((state, before) => {
  if (before.sessionOpen && !state.sessionOpen) lastSettings.clear()
})

/**
 * Remembers the last value a switch turned off, so turning it on again gives back the person's
 * settings and not the defaults, also after another clip was selected. `kind` names the switch and
 * `scope` the layer or composition it belongs to.
 */
export function useLastSetting<T>(
  kind: string,
  value: T | null,
  scope: string,
  createDefault: () => T,
): () => T {
  const projectId = useProjectStore((state) => state.currentProject?.id)
  const key = JSON.stringify([projectId, getActiveSessionCompositionId(), kind, scope])
  if (value !== null) lastSettings.set(key, value)
  return () => (lastSettings.has(key) ? (lastSettings.get(key) as T) : createDefault())
}
