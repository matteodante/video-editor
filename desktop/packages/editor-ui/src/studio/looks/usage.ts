import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import type { TimelineItem } from '@/types/timeline'

function lookIdOf(item: TimelineItem): string | null {
  if (item.type !== 'video') return null
  const look: unknown = item.look
  if (typeof look !== 'object' || look === null) return null
  const id = (look as { id?: unknown }).id
  return typeof id === 'string' && id.length > 0 ? id : null
}

function projectItems(): TimelineItem[] {
  const root = useItemsStore.getState().items
  const compositions = useCompositionsStore.getState().compositions
  if (compositions.length === 0) return root
  return [...root, ...compositions.flatMap((composition) => composition.items)]
}

export function collectUsedLookIds(): Set<string> {
  const ids = new Set<string>()
  for (const item of projectItems()) {
    const id = lookIdOf(item)
    if (id !== null) ids.add(id)
  }
  return ids
}

export function countClipsUsingLook(id: string): number {
  let count = 0
  for (const item of projectItems()) {
    if (lookIdOf(item) === id) count += 1
  }
  return count
}

export function clipIdsUsingLook(id: string): string[] {
  return projectItems().flatMap((item) => (lookIdOf(item) === id ? [item.id] : []))
}
