import { createLogger } from '@/shared/logging/logger'
import type { LookStage } from '@/studio/color/gpu/look-pass'
import type { LookId } from '@/studio/color/lut-texture'
import type { ParsedCube } from '@/studio/color/cube'
import { parseLookText } from './import-cube'
import { useLooksStore } from './store'
import { cacheLookTable, cachedLookTable } from './tables'
import { collectUsedLookIds } from './usage'
import { readLookText } from './workspace'

const log = createLogger('LooksRegistry')

const registeredLooks = new WeakMap<LookStage, Map<LookId, ParsedCube>>()

export async function lookTable(id: LookId): Promise<ParsedCube | null> {
  const cached = cachedLookTable(id)
  if (cached !== undefined) return cached

  await useLooksStore.getState().load()
  const entry = useLooksStore.getState().looks.find((candidate) => candidate.id === id)
  if (entry === undefined) {
    log.warn(`lookTable: "${id}" is not in the looks library`)
    return null
  }

  let text: string
  try {
    text = await readLookText(entry)
  } catch (error) {
    log.warn(`lookTable: the file of "${id}" cannot be read`, error)
    return null
  }

  const result = parseLookText(text, entry.entryOrder)
  if (!result.ok) {
    log.warn(`lookTable: the file of "${id}" no longer reads as a look: ${result.failure.code}`)
    return null
  }
  cacheLookTable(id, result.look.parsed)
  return result.look.parsed
}

export async function registerLooksWith(stage: LookStage): Promise<void> {
  const used = collectUsedLookIds()
  await useLooksStore.getState().load()

  let held = registeredLooks.get(stage)
  if (held === undefined) {
    held = new Map<LookId, ParsedCube>()
    registeredLooks.set(stage, held)
  }

  for (const id of [...held.keys()]) {
    if (used.has(id)) continue
    stage.removeLook(id)
    held.delete(id)
  }

  for (const id of used) {
    const table = await lookTable(id)
    if (table === null || held.get(id) === table) continue
    stage.setLook(id, table)
    held.set(id, table)
  }
}

export function isLookRegistered(stage: LookStage, id: LookId): boolean {
  return registeredLooks.get(stage)?.has(id) ?? false
}
