import type { RateStretchRippleModeCommand } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import type { Transition } from '@/types/transition'
import type { ItemPatchEntry } from '../shared'
import { getLinkedItemIds } from '../../../utils/linked-items'

const DURATION_MATCH_TOLERANCE_FRAMES = 2

export type KeyframesLookup =
  | ReadonlyMap<string, ItemKeyframes | null | undefined>
  | Record<string, ItemKeyframes | undefined>

export interface PrimaryWrapperOverride {
  readonly itemId: string
  readonly newFrom: number
  readonly targetDuration?: number
  readonly linkedIds: ReadonlySet<string>
}

export interface WrapperStretchUpdate {
  readonly compositionId: string
  readonly oldCompDuration: number
  readonly nextCompDuration: number
  readonly compFps: number
  readonly rootFps: number
  readonly primaryWrapperOverride?: PrimaryWrapperOverride
}

interface VirtualItem {
  readonly item: TimelineItem
  readonly id: string
  readonly trackId: string
  readonly origFrom: number
  readonly origEnd: number
  readonly locked: boolean
  from: number
  durationInFrames: number
  patchExtra?: Omit<ItemPatchEntry, 'id' | 'from'>
}

interface StretchedGroup {
  readonly anchorId: string
  readonly oldFrom: number
  readonly oldEnd: number
  readonly fromDelta: number
  readonly durationDelta: number
  readonly memberIds: ReadonlySet<string>
  readonly touchedTracks: ReadonlySet<string>
}

export interface WrapperRipplePlan {
  readonly patches: ItemPatchEntry[]
  readonly itemFromDeltas: Map<string, number>
}

function readItemKeyframes(
  lookup: KeyframesLookup,
  itemId: string,
): ItemKeyframes | null | undefined {
  if (lookup instanceof Map) return lookup.get(itemId)
  return (lookup as Record<string, ItemKeyframes | undefined>)[itemId]
}

export function hasActiveTimeRemapOnItem(
  item: TimelineItem,
  keyframesByItemId: KeyframesLookup,
): boolean {
  if (item.type !== 'composition') return false
  if (item.timeRemap !== undefined) return true
  const entry = readItemKeyframes(keyframesByItemId, item.id)
  return Boolean(
    entry?.properties.some((prop) => prop.property === 'timeRemap' && prop.keyframes.length > 0),
  )
}

function lockedTrackIdSet(tracks: readonly TimelineTrack[]): Set<string> {
  return new Set(tracks.filter((track) => track.locked).map((track) => track.id))
}

function clusterCompositionWrappers(
  wrappers: readonly TimelineItem[],
  mutableRootItems: TimelineItem[],
  override?: PrimaryWrapperOverride,
): TimelineItem[][] {
  const wrapperById = new Map(wrappers.map((wrapper) => [wrapper.id, wrapper]))
  const visited = new Set<string>()
  const clusters: TimelineItem[][] = []

  const sorted = [...wrappers].sort((a, b) => a.from - b.from || a.id.localeCompare(b.id))
  for (const seed of sorted) {
    if (visited.has(seed.id)) continue
    const cluster: TimelineItem[] = []
    const queue = [seed.id]
    visited.add(seed.id)
    while (queue.length > 0) {
      const currentId = queue.shift()!
      const current = wrapperById.get(currentId)
      if (!current) continue
      cluster.push(current)
      for (const linkedId of getLinkedItemIds(mutableRootItems, currentId)) {
        if (!visited.has(linkedId) && wrapperById.has(linkedId)) {
          visited.add(linkedId)
          queue.push(linkedId)
        }
      }
      if (override && (currentId === override.itemId || override.linkedIds.has(currentId))) {
        for (const memberId of [override.itemId, ...override.linkedIds]) {
          if (!visited.has(memberId) && wrapperById.has(memberId)) {
            visited.add(memberId)
            queue.push(memberId)
          }
        }
      }
    }
    clusters.push(cluster)
  }
  return clusters
}

export function planWrapperPatchesAndRipples(params: {
  rootItems: readonly TimelineItem[]
  rootTracks: readonly TimelineTrack[]
  rootKeyframesByItemId: KeyframesLookup
  rootTransitions: readonly Transition[]
  updates: readonly WrapperStretchUpdate[]
  rippleMode: RateStretchRippleModeCommand
}): WrapperRipplePlan {
  const {
    rootItems,
    rootTracks,
    rootKeyframesByItemId,
    rootTransitions,
    updates,
    rippleMode,
  } = params
  if (updates.length === 0) {
    return { patches: [], itemFromDeltas: new Map() }
  }

  const lockedTracks = lockedTrackIdSet(rootTracks)
  const mutableRootItems = [...rootItems]
  const virtualById = new Map<string, VirtualItem>()
  for (const item of rootItems) {
    virtualById.set(item.id, {
      item,
      id: item.id,
      trackId: item.trackId,
      origFrom: item.from,
      origEnd: item.from + item.durationInFrames,
      locked: lockedTracks.has(item.trackId),
      from: item.from,
      durationInFrames: item.durationInFrames,
    })
  }

  const stretchedGroups: StretchedGroup[] = []

  for (const update of updates) {
    const wrappers = rootItems.filter(
      (item) =>
        item.compositionId === update.compositionId &&
        (item.type === 'composition' || item.type === 'audio'),
    )
    if (wrappers.length === 0) continue

    const scale = update.oldCompDuration > 0 ? update.nextCompDuration / update.oldCompDuration : 1
    const fpsRatio = update.compFps > 0 && update.rootFps > 0 ? update.rootFps / update.compFps : 1
    const clusters = clusterCompositionWrappers(
      wrappers,
      mutableRootItems,
      update.primaryWrapperOverride,
    )

    for (const cluster of clusters) {
      const override = update.primaryWrapperOverride
      const anchorItem =
        (override ? cluster.find((member) => member.id === override.itemId) : undefined) ??
        cluster.find((member) => member.type === 'composition') ??
        cluster[0]!

      const computedDurations = new Map<string, number>()
      const computedExtras = new Map<string, Omit<ItemPatchEntry, 'id' | 'from'>>()

      for (const wrapper of cluster) {
        if (hasActiveTimeRemapOnItem(wrapper, rootKeyframesByItemId)) {
          computedDurations.set(wrapper.id, wrapper.durationInFrames)
          computedExtras.set(wrapper.id, { sourceDuration: update.nextCompDuration })
          continue
        }
        const wSpeed =
          typeof wrapper.speed === 'number' && Number.isFinite(wrapper.speed) && wrapper.speed > 0
            ? wrapper.speed
            : 1
        const wSourceStart =
          typeof wrapper.sourceStart === 'number' && Number.isFinite(wrapper.sourceStart)
            ? wrapper.sourceStart
            : 0
        const nextSourceStart = Math.max(
          0,
          Math.min(Math.max(0, update.nextCompDuration - 1), Math.round(wSourceStart * scale)),
        )
        const oldFullDur = Math.max(
          1,
          Math.round((Math.max(1, update.oldCompDuration - wSourceStart) * fpsRatio) / wSpeed),
        )
        const newMaxDur = Math.max(
          1,
          Math.round((Math.max(1, update.nextCompDuration - nextSourceStart) * fpsRatio) / wSpeed),
        )
        const wasUntrimmed =
          wSourceStart === 0 &&
          Math.abs(wrapper.durationInFrames - oldFullDur) <= DURATION_MATCH_TOLERANCE_FRAMES
        const scaledDur = Math.max(1, Math.round(wrapper.durationInFrames * scale))
        const nextDuration = wasUntrimmed ? newMaxDur : Math.max(1, Math.min(newMaxDur, scaledDur))
        const nextSourceEnd =
          wrapper.sourceEnd !== undefined
            ? Math.min(
                update.nextCompDuration,
                Math.max(nextSourceStart + 1, Math.round(wrapper.sourceEnd * scale)),
              )
            : undefined

        computedDurations.set(wrapper.id, nextDuration)
        computedExtras.set(wrapper.id, {
          durationInFrames: nextDuration,
          sourceDuration: update.nextCompDuration,
          ...(nextDuration !== wrapper.durationInFrames ? { scaleKeyframes: true } : {}),
          ...(nextSourceStart !== wSourceStart ? { sourceStart: nextSourceStart } : {}),
          ...(nextSourceEnd !== undefined && nextSourceEnd !== wrapper.sourceEnd
            ? { sourceEnd: nextSourceEnd }
            : {}),
        })
      }

      let anchorFromDelta = 0
      if (
        override &&
        (anchorItem.id === override.itemId || override.linkedIds.has(anchorItem.id))
      ) {
        const anchorNextDur = computedDurations.get(anchorItem.id) ?? anchorItem.durationInFrames
        const anchorOrigEnd = anchorItem.from + anchorItem.durationInFrames
        const pinsRightEdge =
          override.targetDuration !== undefined &&
          Math.round(override.newFrom) !== Math.round(anchorItem.from) &&
          Math.round(override.newFrom + override.targetDuration) === Math.round(anchorOrigEnd)
        const desiredAnchorFrom = pinsRightEdge
          ? Math.max(0, Math.round(anchorOrigEnd - anchorNextDur))
          : Math.max(0, Math.round(override.newFrom))
        anchorFromDelta = desiredAnchorFrom - anchorItem.from
      }

      const memberIds = new Set<string>()
      const touchedTracks = new Set<string>()
      for (const wrapper of cluster) {
        const v = virtualById.get(wrapper.id)
        if (!v) continue
        v.durationInFrames = computedDurations.get(wrapper.id) ?? v.durationInFrames
        v.patchExtra = computedExtras.get(wrapper.id)
        if (!v.locked) {
          v.from = Math.max(0, Math.round(v.origFrom + anchorFromDelta))
          memberIds.add(v.id)
          touchedTracks.add(v.trackId)
        }
      }

      const anchorV = virtualById.get(anchorItem.id)
      if (anchorV && !anchorV.locked && memberIds.size > 0) {
        const fromDelta = anchorV.from - anchorV.origFrom
        const durationDelta = anchorV.from + anchorV.durationInFrames - anchorV.origEnd
        if (fromDelta !== 0 || durationDelta !== 0) {
          stretchedGroups.push({
            anchorId: anchorV.id,
            oldFrom: anchorV.origFrom,
            oldEnd: anchorV.origEnd,
            fromDelta,
            durationDelta,
            memberIds,
            touchedTracks,
          })
        }
      }
    }
  }

  stretchedGroups.sort((a, b) => a.oldFrom - b.oldFrom || a.anchorId.localeCompare(b.anchorId))

  const collectLinkedUnlocked = (itemId: string): string[] => {
    const out: string[] = []
    const seen = new Set<string>()
    for (const candidateId of [itemId, ...getLinkedItemIds(mutableRootItems, itemId)]) {
      if (seen.has(candidateId)) continue
      const v = virtualById.get(candidateId)
      if (!v || v.locked) continue
      seen.add(candidateId)
      out.push(candidateId)
    }
    return out
  }

  const allVirtual = [...virtualById.values()]

  if (rippleMode === 'overlapOnly') {
    const minTargetStartByTrack = new Map<string, number>()
    for (const group of stretchedGroups) {
      for (const memberId of group.memberIds) {
        const v = virtualById.get(memberId)
        if (!v) continue
        const prev = minTargetStartByTrack.get(v.trackId)
        if (prev === undefined || v.origFrom < prev) {
          minTargetStartByTrack.set(v.trackId, v.origFrom)
        }
      }
    }
    const extraShifts = new Map<string, number>()
    const maxPasses = Math.max(1, allVirtual.length) + 1
    for (let pass = 0; pass < maxPasses; pass += 1) {
      let changed = false
      const sortedTracks = [...minTargetStartByTrack.entries()].sort((a, b) =>
        a[0].localeCompare(b[0]),
      )
      for (const [trackId, minStart] of sortedTracks) {
        const ordered = allVirtual
          .filter((v) => !v.locked && v.trackId === trackId && v.origFrom >= minStart)
          .sort((a, b) => a.origFrom - b.origFrom || a.id.localeCompare(b.id))
        let prevEnd: number | null = null
        for (const v of ordered) {
          const curShift = extraShifts.get(v.id) ?? 0
          const curStart = v.from + curShift
          let appliedShift = curShift
          if (prevEnd !== null && curStart < prevEnd) {
            appliedShift += prevEnd - curStart
            for (const lid of collectLinkedUnlocked(v.id)) {
              const prevShift = extraShifts.get(lid) ?? 0
              if (appliedShift > prevShift) {
                extraShifts.set(lid, appliedShift)
                changed = true
                const linkedV = virtualById.get(lid)
                if (linkedV) {
                  const prevMin = minTargetStartByTrack.get(linkedV.trackId)
                  if (prevMin === undefined || linkedV.origFrom < prevMin) {
                    minTargetStartByTrack.set(linkedV.trackId, linkedV.origFrom)
                  }
                }
              }
            }
          }
          prevEnd = v.from + appliedShift + v.durationInFrames
        }
      }
      if (!changed) break
    }
    for (const [id, shift] of extraShifts) {
      if (shift === 0) continue
      const v = virtualById.get(id)
      if (v) v.from = Math.max(0, Math.round(v.from + shift))
    }
  } else if (rippleMode === 'always' || rippleMode === 'growthOnly') {
    const totalShifts = new Map<string, number>()
    const addLinkedShift = (targetId: string, delta: number, skipSet: ReadonlySet<string>): void => {
      for (const lid of collectLinkedUnlocked(targetId)) {
        if (skipSet.has(lid)) continue
        totalShifts.set(lid, (totalShifts.get(lid) ?? 0) + delta)
      }
    }

    for (const group of stretchedGroups) {
      const endDelta =
        rippleMode === 'always' ? group.durationDelta : Math.max(0, group.durationDelta)
      if (endDelta !== 0) {
        const seenDown = new Set<string>(group.memberIds)
        for (const trackId of group.touchedTracks) {
          const downstream = allVirtual
            .filter(
              (v) =>
                !v.locked &&
                v.trackId === trackId &&
                !group.memberIds.has(v.id) &&
                v.origFrom >= group.oldEnd,
            )
            .sort((a, b) => a.origFrom - b.origFrom || a.id.localeCompare(b.id))
          for (const v of downstream) {
            if (seenDown.has(v.id)) continue
            addLinkedShift(v.id, endDelta, seenDown)
            for (const lid of collectLinkedUnlocked(v.id)) seenDown.add(lid)
          }
        }
        if (rippleMode === 'always') {
          for (const memberId of group.memberIds) {
            for (const tr of rootTransitions) {
              if (tr.leftClipId === memberId && !seenDown.has(tr.rightClipId)) {
                addLinkedShift(tr.rightClipId, endDelta, seenDown)
                for (const lid of collectLinkedUnlocked(tr.rightClipId)) seenDown.add(lid)
              }
            }
          }
        }
      }

      if (group.fromDelta !== 0 && rippleMode === 'always') {
        const seenUp = new Set<string>(group.memberIds)
        for (const trackId of group.touchedTracks) {
          const upstream = allVirtual
            .filter(
              (v) =>
                !v.locked &&
                v.trackId === trackId &&
                !group.memberIds.has(v.id) &&
                v.origEnd <= group.oldFrom,
            )
            .sort((a, b) => a.origFrom - b.origFrom || a.id.localeCompare(b.id))
          for (const v of upstream) {
            if (seenUp.has(v.id)) continue
            addLinkedShift(v.id, group.fromDelta, seenUp)
            for (const lid of collectLinkedUnlocked(v.id)) seenUp.add(lid)
          }
        }
        for (const memberId of group.memberIds) {
          for (const tr of rootTransitions) {
            if (tr.rightClipId === memberId && !seenUp.has(tr.leftClipId)) {
              addLinkedShift(tr.leftClipId, group.fromDelta, seenUp)
              for (const lid of collectLinkedUnlocked(tr.leftClipId)) seenUp.add(lid)
            }
          }
        }
      }
    }

    for (const [id, shift] of totalShifts) {
      if (shift === 0) continue
      const v = virtualById.get(id)
      if (v) v.from = Math.max(0, Math.round(v.from + shift))
    }
  }

  const movedDeltas = new Map<string, number>()
  for (const v of allVirtual) {
    const delta = v.from - v.origFrom
    if (delta !== 0) movedDeltas.set(v.id, delta)
  }
  if (movedDeltas.size > 0) {
    for (const v of allVirtual) {
      if (v.locked || movedDeltas.has(v.id)) continue
      if (v.item.type === 'text' && v.item.captionSource?.clipId) {
        const parentDelta = movedDeltas.get(v.item.captionSource.clipId)
        if (parentDelta !== undefined) {
          v.from = Math.max(0, Math.round(v.from + parentDelta))
          movedDeltas.set(v.id, v.from - v.origFrom)
        }
      }
    }
  }

  const patches: ItemPatchEntry[] = []
  for (const v of allVirtual) {
    const fromChanged = v.from !== v.origFrom
    if (v.patchExtra !== undefined || fromChanged) {
      patches.push({
        id: v.id,
        ...(v.patchExtra ?? {}),
        ...(fromChanged ? { from: v.from } : {}),
      })
    }
  }
  return { patches, itemFromDeltas: movedDeltas }
}
