import type { ParsedCube } from '@/studio/color/cube'
import type { LookId } from '@/studio/color/lut-texture'

const tables = new Map<LookId, ParsedCube>()

export function cachedLookTable(id: LookId): ParsedCube | undefined {
  return tables.get(id)
}

export function cacheLookTable(id: LookId, cube: ParsedCube): void {
  tables.set(id, cube)
}

export function forgetLookTable(id: LookId): void {
  tables.delete(id)
}

export function forgetLookTablesExcept(ids: ReadonlySet<LookId>): void {
  for (const id of [...tables.keys()]) {
    if (!ids.has(id)) tables.delete(id)
  }
}
