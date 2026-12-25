import { create } from 'zustand'
import { createLogger } from '@/shared/logging/logger'
import type { CubeEntryOrder } from '@/studio/color/cube'
import { notifyRefusedChange } from '@/features/timeline/stores/session-refusal'
import { useProjectStore } from '@/features/projects/stores/project-store'
import {
  hydrateMissingProjectLooks,
  missingLookIdsInSession,
  refreshClipLooks,
} from './clip-look'
import { lookDisplayName, parseLookText, type LookImportFailure } from './import-cube'
import {
  hashLookText,
  readLookText,
  readLooksIndex,
  removeLookFiles,
  writeLookText,
  writeLooksIndex,
} from './workspace'
import type { LookEntry } from './types'

const log = createLogger('LooksStore')

export type LooksFailure =
  | LookImportFailure
  | {
      readonly code: 'read'
    }
  | {
      readonly code: 'store'
    }
  | {
      readonly code: 'unavailable'
    }

interface LooksState {
  readonly status: 'idle' | 'loading' | 'ready' | 'error'
  readonly looks: readonly LookEntry[]
  readonly error: LooksFailure | null
  load: (options?: { readonly force?: boolean }) => Promise<void>
  add: (input: { readonly text: string; readonly fileName: string }) => Promise<LookEntry | null>
  rename: (id: string, name: string) => Promise<boolean>
  remove: (id: string) => Promise<boolean>
  setEntryOrder: (id: string, order: CubeEntryOrder) => Promise<boolean>
  report: (failure: LooksFailure | null) => void
}

let pendingLoad: Promise<void> | null = null

function withEntry(
  looks: readonly LookEntry[],
  id: string,
  change: (entry: LookEntry) => LookEntry,
): LookEntry[] | null {
  const index = looks.findIndex((entry) => entry.id === id)
  if (index < 0) return null
  return looks.map((entry, position) => (position === index ? change(entry) : entry))
}

async function commit(
  set: (partial: Partial<LooksState>) => void,
  looks: readonly LookEntry[],
): Promise<boolean> {
  try {
    await writeLooksIndex(looks)
  } catch (error) {
    log.warn('writing looks/index.json failed', error)
    set({ error: { code: 'store' } })
    return false
  }
  set({ looks, error: null })
  return true
}

export const useLooksStore = create<LooksState>((set, get) => ({
  status: 'idle',
  looks: [],
  error: null,

  load: (options = {}) => {
    const state = get()
    if (state.status === 'loading' && pendingLoad !== null) return pendingLoad
    if (state.status === 'ready' && options.force !== true) return Promise.resolve()
    const run = (async () => {
      set({ status: 'loading' })
      try {
        const looks = await readLooksIndex()
        set({ status: 'ready', looks, error: null })
      } catch (error) {
        log.warn('reading looks/index.json failed', error)
        set({ status: 'error', looks: [], error: { code: 'read' } })
      } finally {
        pendingLoad = null
      }
    })()
    pendingLoad = run
    return run
  },

  add: async ({ text, fileName }) => {
    const result = parseLookText(text)
    if (!result.ok) {
      set({ error: result.failure })
      return null
    }
    await get().load()
    if (get().status !== 'ready') {
      set({ error: { code: 'read' } })
      return null
    }
    const entry: LookEntry = {
      id: crypto.randomUUID(),
      name: lookDisplayName(fileName, result.look.title),
      fileName,
      filePath: fileName,
      size: result.look.size,
      hasShaper: result.look.hasShaper,
      entryOrder: 'red-fastest',
      hash: await hashLookText(text),
      addedAt: Date.now(),
    }
    const next = [...get().looks, entry]
    try {
      await writeLookText(entry, text)
    } catch (error) {
      log.warn('writing a look file failed', error)
      set({ error: { code: 'store' } })
      return null
    }
    if (!(await commit(set, next))) {
      await removeLookFiles(entry.id).catch(() => undefined)
      return null
    }
    return entry
  },

  rename: async (id, name) => {
    const trimmed = name.trim()
    if (trimmed.length === 0) return false
    const next = withEntry(get().looks, id, (entry) => ({ ...entry, name: trimmed }))
    if (next === null) return false
    return commit(set, next)
  },

  remove: async (id) => {
    const current = get().looks
    const next = current.filter((entry) => entry.id !== id)
    if (next.length === current.length) return false
    if (!(await commit(set, next))) return false
    await removeLookFiles(id).catch((error) => log.warn('removing a look file failed', error))
    return true
  },

  setEntryOrder: async (id, order) => {
    const entry = get().looks.find((candidate) => candidate.id === id)
    if (entry === undefined || entry.entryOrder === order) return false
    let text: string
    try {
      text = await readLookText(entry)
    } catch (error) {
      log.warn('reading a look file failed', error)
      set({ error: { code: 'read' } })
      return false
    }
    const result = parseLookText(text, order)
    if (!result.ok) {
      set({ error: result.failure })
      return false
    }
    const next = withEntry(get().looks, id, (candidate) => ({ ...candidate, entryOrder: order }))
    if (next === null) return false
    if (!(await commit(set, next))) return false
    try {
      await refreshClipLooks({ ...entry, entryOrder: order })
    } catch (error) {
      log.warn('giving the clips the new table failed', error)
      notifyRefusedChange(error)
    }
    return true
  },

  report: (failure) => {
    set({ error: failure })
  },
}))

/** Hydrates clips that carry only a look id once both project and looks library are ready. */
export async function hydrateProjectLooksAfterLoad(
  projectId: string,
  isCancelled: () => boolean = () => false,
): Promise<boolean> {
  if (missingLookIdsInSession().size === 0) return false
  await useLooksStore.getState().load()
  if (isCancelled() || useProjectStore.getState().currentProject?.id !== projectId) {
    return false
  }
  const { status, looks } = useLooksStore.getState()
  if (status !== 'ready' || looks.length === 0) return false
  return hydrateMissingProjectLooks(looks)
}
