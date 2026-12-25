import { isTransportSessionError } from '@editor/host-bridge'
import { i18n } from '@/i18n'
import { clipSourcePosition, mappedSpeedCurve } from '@/studio/speed'
import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import {
  getActiveSessionCompositionId,
  isPostCommitSessionError,
  isTimelineProjectionStale,
  useSessionStore,
} from '../../session-store'
import { seedSplitCuts } from '../../display-meta-seed'
import { notifyRefusedChange } from '../../session-refusal'
import { useSelectionStore } from '@/shared/state/selection'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { importMediaLibraryService } from '@/features/timeline/deps/media-library-service'
import { blobUrlManager } from '@/infrastructure/browser/blob-url-manager'
import { buildProjectMediaMap } from '@/shared/projects/media-map'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { getLogger, reportSessionTransitionBreakages } from '../shared'
import { timelineToSourceFrames } from '../../../utils/source-calculations'
import { isInTransitionOverlap, requestPostEditWarmForItems } from './shared'

function failFreezeFrame(reasonKey: string, fallback: string): false {
  notifyRefusedChange(new Error(i18n.t(reasonKey, { defaultValue: fallback })))
  return false
}

export async function insertFreezeFrame(itemId: string, playheadFrame: number): Promise<boolean> {
  const items = useItemsStore.getState().items
  const item = items.find((i) => i.id === itemId)
  if (!item || item.type !== 'video') {
    return failFreezeFrame(
      'timeline.freezeFrame.videoOnly',
      'Freeze frame only works on a video clip.',
    )
  }

  const frame = Math.round(playheadFrame)
  const itemStart = item.from
  const itemEnd = item.from + item.durationInFrames
  if (frame <= itemStart || frame >= itemEnd) {
    return failFreezeFrame(
      'timeline.freezeFrame.playheadOutside',
      'Move the playhead inside the clip before inserting a freeze frame.',
    )
  }

  if (isInTransitionOverlap(itemId, frame - itemStart, item.durationInFrames)) {
    return failFreezeFrame(
      'timeline.freezeFrame.insideTransition',
      'Move the playhead outside the transition overlap before inserting a freeze frame.',
    )
  }

  const fps = useTimelineSettingsStore.getState().fps
  const speed = item.speed ?? 1
  const sourceStart = item.sourceStart ?? 0
  const sourceFps = item.sourceFps ?? fps

  const timelineOffset = frame - itemStart
  const sourceFrame =
    mappedSpeedCurve(item) !== undefined
      ? clipSourcePosition(item, timelineOffset, fps).frame
      : sourceStart + timelineToSourceFrames(timelineOffset, speed, fps, sourceFps)

  const media = item.mediaId ? useMediaLibraryStore.getState().mediaById[item.mediaId] : undefined
  if (!media) {
    getLogger().error('[insertFreezeFrame] Media not found for item:', item.mediaId)
    return failFreezeFrame(
      'timeline.freezeFrame.mediaUnavailable',
      'The source media file for this clip is not available.',
    )
  }

  const mediaFps = media.fps || 30
  const timestampSeconds = sourceFrame / mediaFps

  try {
    const { mediaLibraryService } = await importMediaLibraryService()

    const blob = await mediaLibraryService.getMediaFile(media.id)
    if (!blob) {
      getLogger().error('[insertFreezeFrame] Could not access media file')
      return failFreezeFrame(
        'timeline.freezeFrame.mediaUnavailable',
        'The source media file for this clip is not available.',
      )
    }

    const { Input, BlobSource, CanvasSink, ALL_FORMATS } = await import('mediabunny')
    const input = new Input({
      source: new BlobSource(blob as File),
      formats: ALL_FORMATS,
    })

    const videoTrack = await input.getPrimaryVideoTrack()
    if (!videoTrack) {
      input.dispose()
      getLogger().error('[insertFreezeFrame] No video track found')
      return failFreezeFrame(
        'timeline.freezeFrame.extractFailed',
        'Could not read a video frame from this clip.',
      )
    }

    const frameWidth = videoTrack.displayWidth
    const frameHeight = videoTrack.displayHeight

    const sink = new CanvasSink(videoTrack, {
      width: frameWidth,
      height: frameHeight,
      fit: 'fill',
    })

    const wrapped = await sink.getCanvas(timestampSeconds)
    if (!wrapped) {
      ;(sink as unknown as { dispose?: () => void }).dispose?.()
      input.dispose()
      getLogger().error('[insertFreezeFrame] Failed to extract frame')
      return failFreezeFrame(
        'timeline.freezeFrame.extractFailed',
        'Could not read a video frame from this clip.',
      )
    }

    const canvas = wrapped.canvas as OffscreenCanvas | HTMLCanvasElement
    let frameBlob: Blob
    if ('convertToBlob' in canvas) {
      frameBlob = await canvas.convertToBlob({ type: 'image/png' })
    } else {
      frameBlob = await new Promise<Blob>((resolve, reject) => {
        canvas.toBlob(
          (b) => (b ? resolve(b) : reject(new Error('Failed to create blob'))),
          'image/png',
        )
      })
    }

    ;(sink as unknown as { dispose?: () => void }).dispose?.()
    input.dispose()

    const currentProjectId = useMediaLibraryStore.getState().currentProjectId
    if (!currentProjectId) {
      getLogger().error('[insertFreezeFrame] No project context')
      return failFreezeFrame(
        'timeline.freezeFrame.noProject',
        'Open a project before inserting a freeze frame.',
      )
    }

    const fileName = `freeze-frame-${item.label || 'video'}-${Math.round(timestampSeconds * 100) / 100}s.png`
    const frameFile = new File([frameBlob], fileName, {
      type: 'image/png',
      lastModified: Date.now(),
    })

    const mediaMetadata = await mediaLibraryService.importGeneratedImage(
      frameFile,
      currentProjectId,
      {
        width: frameWidth,
        height: frameHeight,
        tags: ['freeze-frame'],
        codec: 'png',
      },
    )
    const frameMediaId = mediaMetadata.id
    const frameBlobUrl = blobUrlManager.acquire(frameMediaId, frameBlob)
    const freezeDurationFrames = Math.max(1, Math.round(fps * 2))
    const freezeItemId = crypto.randomUUID()
    const rightItemId = crypto.randomUUID()
    const lockedTrackIds = useItemsStore
      .getState()
      .tracks.filter((track) => track.locked)
      .map((track) => track.id)
    const mediaMap = buildProjectMediaMap(
      [...useMediaLibraryStore.getState().mediaItems, mediaMetadata],
      getWorkspaceRoot(),
      undefined,
      [{ mediaId: frameMediaId }],
    )
    const transitionsBefore = useTransitionsStore.getState().transitions

    let success = false
    let committedInEngine = false
    try {
      const delta = await useSessionStore.getState().dispatchCommand(
        {
          op: 'insertFreezeFrame',
          composition_id: getActiveSessionCompositionId(),
          item_id: itemId,
          frame,
          freeze_duration: freezeDurationFrames,
          freeze_item_id: freezeItemId,
          right_item_id: rightItemId,
          media_id: frameMediaId,
          source_width: frameWidth,
          source_height: frameHeight,
          locked_track_ids: lockedTrackIds,
        },
        {
          type: 'INSERT_FREEZE_FRAME',
          payload: { itemId, playheadFrame: frame, freezeDurationFrames },
        },
        Object.keys(mediaMap).length > 0 ? mediaMap : undefined,
        undefined,
        {
          itemsById: {
            ...seedSplitCuts(useItemsStore.getState().items, [
              { itemId, newItemId: rightItemId },
            ]),
            [freezeItemId]: {
              label: fileName,
              src: frameBlobUrl,
              sourceWidth: frameWidth,
              sourceHeight: frameHeight,
            },
          },
        },
      )
      if (delta) {
        committedInEngine = true
        useSelectionStore.getState().selectItems([freezeItemId])
        useTimelineSettingsStore.getState().markDirty()
        requestPostEditWarmForItems(delta.affectedItemIds)
        reportSessionTransitionBreakages(delta, transitionsBefore)
        success = true
      }
    } catch (error) {
      if (
        isPostCommitSessionError(error) ||
        (isTransportSessionError(error) &&
          (isTimelineProjectionStale() ||
            useItemsStore.getState().itemById[freezeItemId] !== undefined))
      ) {
        // The freeze frame already committed in Rust (or the resync outcome is still ambiguous)
        // and may reference `frameMediaId`; keep the media asset so the project does not end up
        // with a dangling reference.
        committedInEngine = true
      }
      notifyRefusedChange(error)
    }

    if (!success) {
      if (!committedInEngine) {
        try {
          await mediaLibraryService.deleteMediaFromProject(currentProjectId, frameMediaId)
        } catch (cleanupError) {
          getLogger().warn(
            '[insertFreezeFrame] Failed to roll back persisted frame after split failure',
            cleanupError,
          )
        }
        blobUrlManager.release(frameMediaId)
      } else {
        useMediaLibraryStore.getState().prependMediaItem(mediaMetadata)
      }
      return false
    }

    useMediaLibraryStore.getState().prependMediaItem(mediaMetadata)
    return true
  } catch (error) {
    getLogger().error('[insertFreezeFrame] Failed:', error)
    notifyRefusedChange(
      error instanceof Error
        ? error
        : new Error(
            i18n.t('timeline.freezeFrame.extractFailed', {
              defaultValue: 'Could not read a video frame from this clip.',
            }),
          ),
    )
    return false
  }
}
