import type { MissingExtensionFile } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'

export type MissingExtensionFilesLookup = (item: unknown) => readonly MissingExtensionFile[]

export interface MissingExtensionFileSummary {
  readonly files: readonly MissingExtensionFile[]
  readonly clipNames: readonly string[]
}

export function collectMissingExtensionFiles(
  items: readonly TimelineItem[],
  compositions: readonly { readonly items: readonly TimelineItem[] }[] = [],
  missingFilesOf: MissingExtensionFilesLookup | undefined,
): MissingExtensionFileSummary {
  if (!missingFilesOf) return { files: [], clipNames: [] }
  const byId = new Map<string, MissingExtensionFile>()
  const clipNames = new Set<string>()
  const scan = (list: readonly TimelineItem[]) => {
    for (const item of list) {
      const missing = missingFilesOf(item)
      if (!missing || missing.length === 0) continue
      for (const file of missing) {
        if (!file.id) continue
        if (!byId.has(file.id)) byId.set(file.id, file)
        if (file.clipName) clipNames.add(file.clipName)
      }
    }
  }
  scan(items)
  for (const comp of compositions) scan(comp.items)
  return {
    files: Array.from(byId.values()),
    clipNames: Array.from(clipNames),
  }
}

export function collectProjectMissingExtensionFiles(params: {
  readonly activeItems: readonly TimelineItem[]
  readonly activeCompositionId: string | null
  readonly stashedTimelines?: readonly {
    readonly compositionId: string | null
    readonly items: readonly TimelineItem[]
  }[]
  readonly rootSnapshotItems?: readonly TimelineItem[]
  readonly compositions: readonly { readonly id: string; readonly items: readonly TimelineItem[] }[]
  readonly missingFilesOf: MissingExtensionFilesLookup | undefined
}): MissingExtensionFileSummary {
  const {
    activeItems,
    activeCompositionId,
    stashedTimelines = [],
    rootSnapshotItems = [],
    compositions,
    missingFilesOf,
  } = params
  if (!missingFilesOf) return { files: [], clipNames: [] }
  const coveredCompIds = new Set<string>()
  if (activeCompositionId !== null) coveredCompIds.add(activeCompositionId)
  const extraGroups: Array<{ readonly items: readonly TimelineItem[] }> = []
  if (rootSnapshotItems.length > 0) {
    extraGroups.push({ items: rootSnapshotItems })
  }
  for (const stashed of stashedTimelines) {
    if (stashed.compositionId !== null) coveredCompIds.add(stashed.compositionId)
    extraGroups.push({ items: stashed.items })
  }
  for (const comp of compositions) {
    if (coveredCompIds.has(comp.id)) continue
    extraGroups.push({ items: comp.items })
  }
  return collectMissingExtensionFiles(activeItems, extraGroups, missingFilesOf)
}
