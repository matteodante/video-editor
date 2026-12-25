import type { MissingExtensionFile } from '@editor/host-bridge'
import { clipSourcePosition, type ClipTiming } from '@/studio/speed/position'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'

export type MissingExtensionFilesLookup = (item: unknown) => readonly MissingExtensionFile[]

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
  }>
}

function hasTimeRemapKeyframes(
  keyframes: ExportMissingFilesScope['keyframes'],
  itemId: string,
): boolean {
  if (!keyframes || keyframes.length === 0) return false
  const entry = keyframes.find((kf) => kf.itemId === itemId)
  if (!entry?.properties) return false
  return entry.properties.some(
    (prop) => prop.property === 'timeRemap' && Array.isArray(prop.keyframes) && prop.keyframes.length > 0,
  )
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
    scopeStart: number,
    scopeEnd: number,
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

      const itemFrom = Number.isFinite(item.from) ? item.from : 0
      const itemDuration = Number.isFinite(item.durationInFrames) ? item.durationInFrames : 0
      const overlapStart = Math.max(itemFrom, scopeStart)
      const overlapEnd = Math.min(itemFrom + itemDuration, scopeEnd)
      if (!(overlapEnd > overlapStart)) continue

      const firstClip = Math.max(0, Math.floor(overlapStart - itemFrom))
      const lastClip = Math.min(Math.floor(itemDuration) - 1, Math.ceil(overlapEnd - itemFrom) - 1)
      if (lastClip < firstClip) continue

      if (item.type === 'composition' && item.compositionId) {
        if (visiting.has(item.compositionId)) continue
        const comp = compById.get(item.compositionId)
        if (!comp) continue
        const compFps = typeof comp.fps === 'number' && comp.fps > 0 ? comp.fps : scopeFps
        visiting.add(item.compositionId)
        try {
          if (item.timeRemap !== undefined || hasTimeRemapKeyframes(scopeKeyframes, item.id)) {
            scanScope(comp.tracks ?? [], comp.items, comp.keyframes, 0, Number.POSITIVE_INFINITY, compFps)
          } else {
            const compTiming: ClipTiming = { ...item, sourceFps: item.sourceFps ?? compFps }
            const s0 = clipSourcePosition(compTiming, firstClip, scopeFps).frame
            const s1 = clipSourcePosition(compTiming, lastClip, scopeFps).frame
            scanScope(
              comp.tracks ?? [],
              comp.items,
              comp.keyframes,
              Math.max(0, Math.min(s0, s1)),
              Math.max(s0, s1) + 1,
              compFps,
            )
          }
        } finally {
          visiting.delete(item.compositionId)
        }
        continue
      }

      const missing = missingFilesOf(item)
      if (!missing || missing.length === 0) continue

      let sourceRange: { srcMin: number; srcMax: number } | null = null
      const getSourceRange = () => {
        if (sourceRange === null) {
          const timing = item as ClipTiming
          const s0 = clipSourcePosition(timing, firstClip, scopeFps).frame
          const s1 = clipSourcePosition(timing, lastClip, scopeFps).frame
          const mb = 'motionBlur' in item ? item.motionBlur : undefined
          const hasMotionBlur =
            mb !== undefined &&
            ((mb.shutterDegrees ?? 0) > 0 || mb.smoothSlowMotion !== undefined)
          const pad = hasMotionBlur ? 2 : 0
          sourceRange = {
            srcMin: Math.min(s0, s1) - pad,
            srcMax: Math.max(s0, s1) + pad,
          }
        }
        return sourceRange
      }

      for (const file of missing) {
        if (!file.id) continue
        if (
          typeof file.startFrame === 'number' &&
          typeof file.endFrame === 'number' &&
          Number.isFinite(file.startFrame) &&
          Number.isFinite(file.endFrame)
        ) {
          if (!(file.endFrame > file.startFrame)) continue
          const { srcMin, srcMax } = getSourceRange()
          if (file.startFrame > srcMax || file.endFrame <= srcMin) continue
        }
        if (!byId.has(file.id)) byId.set(file.id, file)
        if (file.clipName) clipNames.add(file.clipName)
      }
    }
  }

  scanScope(tracks, items, keyframes, fromFrame, toFrame, rootFps)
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
