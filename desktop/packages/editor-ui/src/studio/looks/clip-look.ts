import type { EditorCommand } from '@editor/host-bridge'
import { createLogger } from '@/shared/logging/logger'
import { getActiveSessionCompositionId, useSessionStore } from '@/features/timeline/stores/session-store'
import { serializeItemPatchesForSession } from '@/features/timeline/stores/actions/shared'
import { readLookText } from './workspace'
import type { ClipLook, LookEntry } from './types'

const log = createLogger('ClipLook')

export function hasLookCube(look: ClipLook | undefined): boolean {
  return typeof look?.cube === 'string' && look.cube.trim().length > 0
}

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

export function missingLookIdsInSession(): Set<string> {
  const timeline = useSessionStore.getState().lastCommittedDoc?.timeline
  const missing = new Set<string>()
  if (!timeline) return missing
  const scopes = [{ id: null, items: timeline.items }, ...(timeline.compositions ?? [])]
  for (const scope of scopes) {
    for (const item of scope.items as Array<{ look?: ClipLook }>) {
      if (item.look?.id && !hasLookCube(item.look)) {
        missing.add(item.look.id)
      }
    }
  }
  return missing
}

/** Gives clips of the project that have this look, in any composition, its table as it is now. */
export async function refreshClipLooks(
  entry: LookEntry,
  options?: { readonly onlyMissingCube?: boolean },
): Promise<boolean> {
  const onlyMissingCube = options?.onlyMissingCube === true
  const session = useSessionStore.getState()
  await session.flush()
  const timeline = useSessionStore.getState().lastCommittedDoc?.timeline
  if (!timeline) return false
  const matches = (item: { id: string; look?: ClipLook }) =>
    item.look?.id === entry.id && (!onlyMissingCube || !hasLookCube(item.look))
  const scopes = [{ id: null, items: timeline.items }, ...(timeline.compositions ?? [])]
  const hasAny = scopes.some((scope) =>
    (scope.items as Array<{ id: string; look?: ClipLook }>).some(matches),
  )
  if (!hasAny) return false
  const { id, cube, blueFastest } = await clipLookFrom(entry, 1)
  const latestTimeline = useSessionStore.getState().lastCommittedDoc?.timeline
  if (!latestTimeline) return false
  const latestScopes = [
    { id: null, items: latestTimeline.items },
    ...(latestTimeline.compositions ?? []),
  ]
  const commands = latestScopes.flatMap((scope): EditorCommand[] => {
    const patches = (scope.items as Array<{ id: string; look?: ClipLook }>).flatMap((item) =>
      matches(item) ? [{ id: item.id, look: { ...item.look, cube, blueFastest } }] : [],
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
  if (commands.length === 0) return false
  await session.dispatchCommand(
    { op: 'batch', composition_id: getActiveSessionCompositionId(), cross_scope: true, commands },
    { type: 'REFRESH_CLIP_LOOKS', payload: { id } },
  )
  return true
}

/** Fills missing LUT tables for clips that reference a library look by id only. */
export async function hydrateMissingProjectLooks(looks: readonly LookEntry[]): Promise<boolean> {
  if (looks.length === 0) return false
  const missingIds = missingLookIdsInSession()
  if (missingIds.size === 0) return false
  let hydrated = false
  for (const entry of looks) {
    if (!missingIds.has(entry.id)) continue
    try {
      if (await refreshClipLooks(entry, { onlyMissingCube: true })) {
        hydrated = true
      }
    } catch (error) {
      log.warn(`hydrating look "${entry.id}" failed`, error)
    }
  }
  return hydrated
}
