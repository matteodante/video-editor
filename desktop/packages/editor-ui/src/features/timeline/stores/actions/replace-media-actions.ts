import { create } from 'zustand'
import { toast } from 'sonner'
import type { ReplacedClipMediaInfo } from '@editor/host-bridge'
import { getEditorExtensions } from '@/extensions'
import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem } from '@/types/timeline'
import { i18n } from '@/i18n'
import { clipSourcePosition, mappedSpeedCurve } from '@/studio/speed'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { useItemsStore } from '../items-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { resolveEffectiveTrackStates } from '../../utils/group-utils'
import { filterUnlockedItemIds, getSynchronizedLinkedItems } from '../../utils/linked-items'
import { timelineToSourceFrames } from '../../utils/source-calculations'
import { isLinkedSelectionEnabled, requestPostEditWarmForItems } from './edit/shared'
import { updateProjectItems, type ProjectItemUpdateEntry } from './project-item-actions'

export type ReplaceableMediaType = 'video' | 'audio' | 'image'

export function isReplaceableMediaItem(
  item: TimelineItem | undefined,
): item is TimelineItem & { type: ReplaceableMediaType; mediaId: string } {
  return (
    item !== undefined &&
    (item.type === 'video' || item.type === 'audio' || item.type === 'image') &&
    typeof item.mediaId === 'string' &&
    item.mediaId.length > 0
  )
}

export function isMediaCompatibleWithItemType(
  itemType: ReplaceableMediaType,
  mimeType: string,
): boolean {
  const lower = mimeType.toLowerCase()
  if (itemType === 'video') return lower.startsWith('video/')
  if (itemType === 'audio') return lower.startsWith('audio/') || lower.startsWith('video/')
  return lower.startsWith('image/')
}

export type ComputeReplaceMediaResult =
  | { ok: true; updates: Partial<TimelineItem> }
  | { ok: false; reason: 'too_short' | 'incompatible_type' }

function mediaDisplayLabel(media: Pick<MediaMetadata, 'fileName' | 'displayName'>): string {
  const trimmed = media.displayName?.trim()
  return trimmed ? trimmed : media.fileName
}

function usedSourceFramesForItem(
  item: TimelineItem & { type: 'video' | 'audio' },
  timelineFps: number,
  oldSourceFps: number,
): number {
  const duration = Math.max(1, Math.round(item.durationInFrames))
  if (item.type === 'video' && mappedSpeedCurve(item) !== undefined) {
    const startPos = clipSourcePosition(item, 0, timelineFps).frame
    const endPos = clipSourcePosition(item, duration, timelineFps).frame
    return Math.max(1, Math.abs(endPos - startPos))
  }
  const speed = typeof item.speed === 'number' && Number.isFinite(item.speed) && item.speed > 0
    ? item.speed
    : 1
  return Math.max(1, timelineToSourceFrames(duration, speed, timelineFps, oldSourceFps))
}

export function computeReplacedClipMediaUpdates(
  item: TimelineItem,
  newMedia: MediaMetadata,
  timelineFps: number,
  oldMedia?: Pick<MediaMetadata, 'fileName' | 'displayName'>,
): ComputeReplaceMediaResult {
  if (!isReplaceableMediaItem(item)) {
    return { ok: false, reason: 'incompatible_type' }
  }
  if (!isMediaCompatibleWithItemType(item.type, newMedia.mimeType)) {
    return { ok: false, reason: 'incompatible_type' }
  }

  const updates: Record<string, unknown> = {
    mediaId: newMedia.id,
    src: undefined,
    audioSrc: undefined,
    thumbnailUrl: undefined,
    waveformData: undefined,
    transcriptCaptions: undefined,
    reverseConformSrc: undefined,
    reverseConformPath: undefined,
    reverseConformKey: undefined,
    reverseConformPreviewSrc: undefined,
    reverseConformPreviewPath: undefined,
    reverseConformPreviewKey: undefined,
    reverseConformPreviewUsesProxy: undefined,
    reverseConformPreviewIsSourceLevel: undefined,
    reverseConformPreviewSourceDuration: undefined,
    reverseConformPreviewFps: undefined,
    reverseConformStatus: undefined,
    reverseConformLocalStart: undefined,
  }

  const nextMediaInfo: ReplacedClipMediaInfo = {
    id: newMedia.id,
    mimeType: newMedia.mimeType,
    ...(newMedia.width > 0 ? { width: newMedia.width } : {}),
    ...(newMedia.height > 0 ? { height: newMedia.height } : {}),
  }
  const extensionPatch = getEditorExtensions().clearMediaBoundItemFields?.(
    item as unknown as Record<string, unknown>,
    nextMediaInfo,
  )
  if (extensionPatch) {
    for (const [key, value] of Object.entries(extensionPatch)) {
      updates[key] = value === null ? undefined : value
    }
  }

  const shouldUpdateLabel =
    !item.label ||
    (oldMedia !== undefined &&
      (item.label === oldMedia.fileName ||
        (oldMedia.displayName !== undefined && item.label === oldMedia.displayName)))
  if (shouldUpdateLabel) {
    updates.label = mediaDisplayLabel(newMedia)
  }

  if (item.type !== 'audio' && newMedia.width > 0 && newMedia.height > 0) {
    updates.sourceWidth = newMedia.width
    updates.sourceHeight = newMedia.height
  }

  if (item.type === 'video' || item.type === 'audio') {
    const safeTimelineFps = timelineFps > 0 && Number.isFinite(timelineFps) ? timelineFps : 30
    const oldSourceFps =
      typeof item.sourceFps === 'number' && Number.isFinite(item.sourceFps) && item.sourceFps > 0
        ? item.sourceFps
        : safeTimelineFps
    const oldSourceStart =
      typeof item.sourceStart === 'number' && Number.isFinite(item.sourceStart)
        ? Math.max(0, item.sourceStart)
        : 0
    const usedOldFrames = usedSourceFramesForItem(item, safeTimelineFps, oldSourceFps)
    const usedSeconds = usedOldFrames / oldSourceFps

    const newSourceFps =
      newMedia.fps > 0 && Number.isFinite(newMedia.fps) ? newMedia.fps : safeTimelineFps
    const newTotalFrames =
      newMedia.duration > 0 ? Math.max(1, Math.round(newMedia.duration * newSourceFps)) : 0
    const newUsedFrames = Math.max(1, Math.round(usedSeconds * newSourceFps))

    if (
      newMedia.duration > 0 &&
      (usedSeconds > newMedia.duration + 1e-3 || newUsedFrames > newTotalFrames)
    ) {
      return { ok: false, reason: 'too_short' }
    }

    const convertedStart = Math.max(0, Math.round((oldSourceStart / oldSourceFps) * newSourceFps))
    const nextSourceStart =
      newTotalFrames > 0
        ? Math.max(0, Math.min(convertedStart, newTotalFrames - newUsedFrames))
        : convertedStart
    const nextSourceEnd =
      newTotalFrames > 0
        ? Math.min(newTotalFrames, nextSourceStart + newUsedFrames)
        : nextSourceStart + newUsedFrames

    updates.sourceFps = newSourceFps
    updates.sourceStart = nextSourceStart
    updates.sourceEnd = nextSourceEnd
    if (newTotalFrames > 0) {
      updates.sourceDuration = newTotalFrames
    }
  }

  return { ok: true, updates: updates as Partial<TimelineItem> }
}

export function replaceClipMedia(itemId: string, newMediaId: string): boolean {
  const { items, tracks, itemById } = useItemsStore.getState()
  const anchor = itemById[itemId]
  if (!isReplaceableMediaItem(anchor)) return false

  const mediaState = useMediaLibraryStore.getState()
  const newMedia = mediaState.mediaById[newMediaId]
  if (!newMedia) return false
  if (anchor.mediaId === newMediaId) return true

  if (!isMediaCompatibleWithItemType(anchor.type, newMedia.mimeType)) {
    toast.error(i18n.t('timeline.replaceMedia.incompatibleType'))
    return false
  }

  const effectiveTracks = resolveEffectiveTrackStates(tracks)
  const linkedCandidates = isLinkedSelectionEnabled()
    ? getSynchronizedLinkedItems(items, itemId).filter(
        (candidate) => candidate.mediaId === anchor.mediaId,
      )
    : [anchor]
  const compatibleTargets = linkedCandidates.filter(
    (candidate) =>
      candidate.id === anchor.id ||
      (isReplaceableMediaItem(candidate) &&
        isMediaCompatibleWithItemType(candidate.type, newMedia.mimeType)),
  )
  const unlockedIds = filterUnlockedItemIds(
    items,
    effectiveTracks,
    compatibleTargets.map((candidate) => candidate.id),
  )
  if (!unlockedIds.includes(anchor.id)) return false

  const timelineFps = useTimelineSettingsStore.getState().fps
  const oldMedia = mediaState.mediaById[anchor.mediaId]
  const entries: ProjectItemUpdateEntry[] = []
  const replacedTargets: Array<{
    item: Record<string, unknown>
    nextMedia: ReplacedClipMediaInfo
  }> = []
  const nextMediaInfo: ReplacedClipMediaInfo = {
    id: newMedia.id,
    mimeType: newMedia.mimeType,
    ...(newMedia.width > 0 ? { width: newMedia.width } : {}),
    ...(newMedia.height > 0 ? { height: newMedia.height } : {}),
  }
  const replacedSet = new Set(unlockedIds)

  // If replacing only a compatible subset causes mediaId to diverge from remaining linked partners
  // (e.g., replacing linked audio with an audio-only file), cleanly unlink them in the same batch.
  const sameLinkedGroup = anchor.linkedGroupId
    ? items.filter((candidate) => candidate.linkedGroupId === anchor.linkedGroupId)
    : []
  const unreplacedLinkedPartners = sameLinkedGroup.filter(
    (candidate) => !replacedSet.has(candidate.id),
  )
  const shouldUnlinkReplaced =
    Boolean(anchor.linkedGroupId) && unreplacedLinkedPartners.length > 0

  for (const targetId of unlockedIds) {
    const targetItem = itemById[targetId]
    if (!targetItem) continue
    const result = computeReplacedClipMediaUpdates(targetItem, newMedia, timelineFps, oldMedia)
    if (!result.ok) {
      toast.error(
        result.reason === 'too_short'
          ? i18n.t('timeline.replaceMedia.tooShort')
          : i18n.t('timeline.replaceMedia.incompatibleType'),
      )
      return false
    }
    const nextUpdates: Partial<TimelineItem> = shouldUnlinkReplaced
      ? { ...result.updates, linkedGroupId: undefined }
      : result.updates
    entries.push({ itemId: targetId, updates: nextUpdates })
    replacedTargets.push({
      item: targetItem as unknown as Record<string, unknown>,
      nextMedia: nextMediaInfo,
    })
  }

  if (shouldUnlinkReplaced && unreplacedLinkedPartners.length === 1) {
    const lonePartner = unreplacedLinkedPartners[0]!
    const unlockedPartner = filterUnlockedItemIds(items, effectiveTracks, [lonePartner.id])
    if (unlockedPartner.length === 1) {
      entries.push({ itemId: lonePartner.id, updates: { linkedGroupId: undefined } })
    }
  }

  if (entries.length === 0) return false

  const mediaMap = buildProjectMediaMap(
    mediaState.mediaItems,
    getWorkspaceRoot(),
    undefined,
    [{ mediaId: newMedia.id }],
  )
  const applied = updateProjectItems(entries, {
    commandType: 'REPLACE_CLIP_MEDIA',
    ...(Object.keys(mediaMap).length > 0 ? { media: mediaMap } : {}),
  })
  if (applied) {
    getEditorExtensions().onClipMediaReplaced?.(replacedTargets)
    requestPostEditWarmForItems(unlockedIds)
  }
  return applied
}

export const useReplaceMediaDialogStore = create<{
  itemId: string | null
  open: (itemId: string) => void
  close: () => void
}>((set) => ({
  itemId: null,
  open: (itemId) => set({ itemId }),
  close: () => set({ itemId: null }),
}))

export function openReplaceMediaDialog(itemId: string): void {
  useReplaceMediaDialogStore.getState().open(itemId)
}
