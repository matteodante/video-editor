import type { EditorExtensions, MissingExtensionFile } from '@editor/host-bridge'
import {
  clipFrameSamples,
  compositionFrameSamples,
  sourceFrameCoverage,
  type FrameSamples,
} from './source-frame-coverage'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'

export type MissingExtensionFilesLookup = NonNullable<EditorExtensions['missingFilesOf']>

export interface MissingExtensionFileSummary {
  readonly files: readonly MissingExtensionFile[]
  readonly clipNames: readonly string[]
}

export interface ExportMissingFilesScope {
  readonly id: string
  readonly fps?: number
  readonly tracks?: readonly TimelineTrack[]
  readonly items: readonly TimelineItem[]
  readonly keyframes?: ReadonlyArray<{
    readonly itemId: string
    readonly properties?: ReadonlyArray<{ readonly property: string; readonly keyframes?: readonly unknown[] }>
    readonly lanes?: ReadonlyArray<{ readonly property: string; readonly keyframes?: readonly unknown[] }>
  }>
}

export function collectMissingExtensionFiles(
  items: readonly TimelineItem[],
  compositions: readonly Pick<ExportMissingFilesScope, 'items' | 'fps'>[] = [],
  missingFilesOf: MissingExtensionFilesLookup | undefined,
  fps?: number,
): MissingExtensionFileSummary {
  if (!missingFilesOf) return { files: [], clipNames: [] }
  const byId = new Map<string, MissingExtensionFile>()
  const clipNames = new Set<string>()
  const scan = (list: readonly TimelineItem[], scopeFps?: number) => {
    for (const item of list) {
      const missing = missingFilesOf(item, scopeFps)
      if (!missing || missing.length === 0) continue
      for (const file of missing) {
        if (!file.id) continue
        if (!byId.has(file.id)) byId.set(file.id, file)
        if (file.clipName) clipNames.add(file.clipName)
      }
    }
  }
  scan(items, fps)
  for (const comp of compositions) scan(comp.items, comp.fps)
  return {
    files: Array.from(byId.values()),
    clipNames: Array.from(clipNames),
  }
}

export function collectExportedMissingExtensionFiles(params: {
  readonly tracks: readonly TimelineTrack[]
  readonly items?: readonly TimelineItem[]
  readonly keyframes?: ExportMissingFilesScope['keyframes']
  readonly fps: number
  readonly fromFrame: number
  readonly toFrame: number
  readonly compositions?: readonly ExportMissingFilesScope[]
  readonly missingFilesOf: MissingExtensionFilesLookup | undefined
}): MissingExtensionFileSummary {
  const {
    tracks,
    items = [],
    keyframes,
    fps,
    fromFrame,
    toFrame,
    compositions = [],
    missingFilesOf,
  } = params
  if (!missingFilesOf || !(toFrame > fromFrame)) return { files: [], clipNames: [] }

  const rootFps = Number.isFinite(fps) && fps > 0 ? fps : 30
  const compById = new Map<string, ExportMissingFilesScope>()
  for (const comp of compositions) {
    if (comp.id) compById.set(comp.id, comp)
  }

  const byId = new Map<string, MissingExtensionFile>()
  const clipNames = new Set<string>()
  const visiting = new Set<string>()

  const scanScope = (
    scopeTracks: readonly TimelineTrack[],
    scopeExtraItems: readonly TimelineItem[],
    scopeKeyframes: ExportMissingFilesScope['keyframes'],
    samples: FrameSamples,
    scopeFps: number,
  ) => {
    const hiddenTracks = new Set<string>()
    for (const track of scopeTracks) {
      if (track.visible === false) hiddenTracks.add(track.id)
    }

    const seenItemIds = new Set<string>()
    const scopeItems: TimelineItem[] = []
    for (const track of scopeTracks) {
      for (const item of track.items ?? []) {
        if (seenItemIds.has(item.id)) continue
        seenItemIds.add(item.id)
        scopeItems.push(item)
      }
    }
    for (const item of scopeExtraItems) {
      if (seenItemIds.has(item.id)) continue
      seenItemIds.add(item.id)
      scopeItems.push(item)
    }

    for (const item of scopeItems) {
      const flags = item as { visible?: unknown; disabled?: unknown }
      if (
        item.isGuide === true ||
        item.enabled === false ||
        flags.visible === false ||
        flags.disabled === true
      ) {
        continue
      }
      if (hiddenTracks.has(item.trackId)) continue

      const clipSamples = clipFrameSamples(samples, item)
      if (!clipSamples) continue

      if (item.type === 'composition' && item.compositionId) {
        if (visiting.has(item.compositionId)) continue
        const comp = compById.get(item.compositionId)
        if (!comp) continue
        const compFps = typeof comp.fps === 'number' && comp.fps > 0 ? comp.fps : scopeFps
        visiting.add(item.compositionId)
        try {
          const nested = compositionFrameSamples(clipSamples, item, scopeFps, compFps, scopeKeyframes)
          scanScope(comp.tracks ?? [], comp.items, comp.keyframes, nested, compFps)
        } finally {
          visiting.delete(item.compositionId)
        }
        continue
      }

      const missing = missingFilesOf(item, scopeFps)
      if (!missing || missing.length === 0) continue

      let coverage: ReturnType<typeof sourceFrameCoverage> | undefined
      for (const file of missing) {
        if (!file.id) continue
        if (
          typeof file.startFrame === 'number' &&
          typeof file.endFrame === 'number' &&
          Number.isFinite(file.startFrame) &&
          Number.isFinite(file.endFrame)
        ) {
          coverage ??= sourceFrameCoverage(item, scopeFps, ...clipSamples)
          if (coverage.firstUse(file.startFrame, file.endFrame) === null) continue
        }
        if (!byId.has(file.id)) byId.set(file.id, file)
        if (file.clipName) clipNames.add(file.clipName)
      }
    }
  }

  scanScope(tracks, items, keyframes, [fromFrame, toFrame - 1], rootFps)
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
  readonly fps?: number
  readonly compositions: readonly ExportMissingFilesScope[]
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
  const scopeFps = (id: string | null) => compositions.find((comp) => comp.id === id)?.fps ?? params.fps
  const extraGroups: Array<Pick<ExportMissingFilesScope, 'items' | 'fps'>> = []
  if (rootSnapshotItems.length > 0) {
    extraGroups.push({ items: rootSnapshotItems, fps: params.fps })
  }
  for (const stashed of stashedTimelines) {
    if (stashed.compositionId !== null) coveredCompIds.add(stashed.compositionId)
    extraGroups.push({ items: stashed.items, fps: scopeFps(stashed.compositionId) })
  }
  for (const comp of compositions) {
    if (coveredCompIds.has(comp.id)) continue
    extraGroups.push(comp)
  }
  return collectMissingExtensionFiles(activeItems, extraGroups, missingFilesOf, scopeFps(activeCompositionId))
}
