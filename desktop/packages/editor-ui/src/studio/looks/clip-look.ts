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
