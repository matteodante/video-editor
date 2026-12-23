import type { EditorCommand } from '@editor/host-bridge'
import { getActiveSessionCompositionId, useSessionStore } from '@/features/timeline/stores/session-store'
import { serializeItemPatchesForSession } from '@/features/timeline/stores/actions/shared'
import { readLookText } from './workspace'
import type { ClipLook, LookEntry } from './types'

/** A look as a clip stores it: with the table, which is what the engine draws from. */
export async function clipLookFrom(entry: LookEntry, intensity: number): Promise<ClipLook> {
  const cube = await readLookText(entry)
  return {
    id: entry.id,
    intensity,
    cube,
    ...(entry.entryOrder === 'blue-fastest' ? { blueFastest: true } : {}),
  }
}

/** Gives every clip of the project that has this look, in any composition, its table as it is now. */
export async function refreshClipLooks(entry: LookEntry): Promise<void> {
  const session = useSessionStore.getState()
  await session.flush()
  const timeline = useSessionStore.getState().lastCommittedDoc?.timeline
  if (!timeline) return
  const { id, cube, blueFastest } = await clipLookFrom(entry, 1)
  const scopes = [{ id: null, items: timeline.items }, ...(timeline.compositions ?? [])]
  const commands = scopes.flatMap((scope): EditorCommand[] => {
    const patches = (scope.items as Array<{ id: string; look?: ClipLook }>).flatMap((item) =>
      item.look?.id === id
        ? [{ id: item.id, look: { ...item.look, cube, blueFastest } }]
        : [],
    )
    if (patches.length === 0) return []
    return [
      {
        op: 'patchItems',
        composition_id: scope.id,
        patches_json: serializeItemPatchesForSession(patches),
        repair_transitions: false,
      },
    ]
  })
  if (commands.length === 0) return
  await session.dispatchCommand(
    { op: 'batch', composition_id: getActiveSessionCompositionId(), cross_scope: true, commands },
    { type: 'REFRESH_CLIP_LOOKS', payload: { id } },
  )
}
