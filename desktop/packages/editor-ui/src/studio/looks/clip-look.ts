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

/** Fills missing LUT tables for clips that reference a library look by id only in one cross-scope batch. */
export async function hydrateMissingProjectLooks(looks: readonly LookEntry[]): Promise<boolean> {
  if (looks.length === 0) return false
  const session = useSessionStore.getState()
  await session.flush()
  const missingIds = missingLookIdsInSession()
  if (missingIds.size === 0) return false

  const resolvedById = new Map<string, { cube: string; blueFastest?: boolean }>()
  for (const entry of looks) {
    if (!missingIds.has(entry.id)) continue
    try {
      const { cube, blueFastest } = await clipLookFrom(entry, 1)
      if (cube) resolvedById.set(entry.id, { cube, blueFastest })
    } catch (error) {
      log.warn(`hydrating look "${entry.id}" failed`, error)
    }
  }
  if (resolvedById.size === 0) return false

  const latestTimeline = useSessionStore.getState().lastCommittedDoc?.timeline
  if (!latestTimeline) return false
  const latestScopes = [
    { id: null, items: latestTimeline.items },
    ...(latestTimeline.compositions ?? []),
  ]
  const commands = latestScopes.flatMap((scope): EditorCommand[] => {
    const patches = (scope.items as Array<{ id: string; look?: ClipLook }>).flatMap((item) => {
      const id = item.look?.id
      if (!id || hasLookCube(item.look)) return []
      const resolved = resolvedById.get(id)
      if (!resolved) return []
      return [{ id: item.id, look: { ...item.look, cube: resolved.cube, blueFastest: resolved.blueFastest } }]
    })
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
    { type: 'REFRESH_CLIP_LOOKS', payload: { ids: [...resolvedById.keys()] } },
  )
  return true
}

/** Hydrates missing cubes for a set of video items and builds intensity update patches. */
export async function hydrateLookIntensityUpdates(
  items: ReadonlyArray<{ id: string; look?: ClipLook }>,
  looks: readonly LookEntry[],
  intensity: number,
  onReadError?: () => void,
): Promise<Array<{ id: string; updates: { look: ClipLook } }>> {
  const hydrated = new Map<string, ClipLook>()
  for (const item of items) {
    const id = item.look?.id
    if (!id || hasLookCube(item.look) || hydrated.has(id)) continue
    const entry = looks.find((candidate) => candidate.id === id)
    if (!entry) continue
    try {
      hydrated.set(id, await clipLookFrom(entry, intensity))
    } catch {
      onReadError?.()
    }
  }
  return items
    .filter((item) => Boolean(item.look?.id))
    .map((item) => {
      const id = item.look!.id
      const loaded = hasLookCube(item.look) ? undefined : hydrated.get(id)
      return {
        id: item.id,
        updates: {
          look: loaded
            ? { ...item.look, ...loaded, intensity }
            : { ...item.look, id, intensity },
        },
      }
    })
}
