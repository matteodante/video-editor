import type { MediaMetadata } from '@/types/storage'
import type { TimelineCommand } from '../commands/types'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useMarkersStore } from '../markers-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { refuseSessionEdit } from '../session-refusal'
import { useSelectionStore } from '@/shared/state/selection'
import { useEditorStore } from '@/shared/state/editor'
import { useSourcePlayerStore } from '@/shared/state/source-player'
import { usePlaybackStore } from '@/shared/state/playback'
import { useMediaLibraryStore } from '@/features/timeline/deps/media-library-store'
import { importMediaLibraryService } from '@/features/timeline/deps/media-library-service'
import { getMediaType, resolveMediaUrl } from '@/features/timeline/deps/media-library-resolver'
import { resolveMediaFilePath } from '@/shared/projects/media-map'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { useSubclipsStore } from '@/studio/subclips'
import { resolveSourceWindow } from '@/studio/subclips/monitor'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { getLogger, reportSessionTransitionBreakages } from './shared'
import {
  buildSourceEdit,
  type SourceEditFit,
  type SourceEditMode,
  type SourceEditPlan,
  type SourceEditRefusal,
  type SourceEditRequest,
} from './source-edit-command'

export type { SourceEditFit } from './source-edit-command'

let editInFlight = false

/** Insert the source monitor's range at the timeline In (or the playhead), rippling later clips. */
export function performInsertEdit(fit: SourceEditFit = 'trim'): Promise<void> {
  return performSourceEdit('insert', fit)
}

/** Overwrite the timeline from its In (or the playhead) with the source monitor's range. */
export function performOverwriteEdit(fit: SourceEditFit = 'trim'): Promise<void> {
  return performSourceEdit('overwrite', fit)
}

async function performSourceEdit(mode: SourceEditMode, fit: SourceEditFit): Promise<void> {
  if (editInFlight) return
  if (refuseSessionEdit(mode, useSessionStore.getState().sessionRefusal)) return
  editInFlight = true
  try {
    const request = await readSourceEditRequest(mode, fit)
    if (!request) return
    const result = buildSourceEdit(request)
    if (!result.ok) {
      toast.warning(refusalMessage(result.refusal))
      return
    }
    await applySourceEdit(mode, result.plan, request.media.id)
  } finally {
    editInFlight = false
  }
}

async function readSourceEditRequest(
  mode: SourceEditMode,
  fit: SourceEditFit,
): Promise<SourceEditRequest | null> {
  const editor = useEditorStore.getState()
  const mediaId = editor.sourcePreviewMediaId
  if (!mediaId) {
    toast.warning(i18n.t('sourceEdit.toast.noSource'))
    return null
  }
  const media = useMediaLibraryStore.getState().mediaById[mediaId]
  if (!media) {
    getLogger().warn('Source edit: Source media not found')
    return null
  }
  const mediaType = getMediaType(media.mimeType)
  if (mediaType === 'unknown') {
    getLogger().warn('Source edit: Unknown media type')
    return null
  }

  const timelineFps = useTimelineSettingsStore.getState().fps
  const fps = media.fps || 30
  const durationFrames =
    mediaType === 'image'
      ? Math.max(1, Math.round(timelineFps * 3))
      : Math.max(1, Math.round(media.duration * fps))
  const { inPoint, outPoint, activeSubclipId, activeWindow } = useSourcePlayerStore.getState()
  const subclip = activeSubclipId
    ? (useSubclipsStore.getState().subclips.find((entry) => entry.id === activeSubclipId) ?? null)
    : null
  const inSubclip = subclip !== null && subclip.mediaId === mediaId && activeWindow !== null

  const src = await resolveMediaUrl(mediaId)
  if (!src) {
    toast.error(i18n.t('sourceEdit.toast.loadFailed'))
    return null
  }
  const { mediaLibraryService } = await importMediaLibraryService()
  const thumbnailUrl = (await mediaLibraryService.getThumbnailBlobUrl(mediaId)) || undefined

  const markers = useMarkersStore.getState()
  const { tracks, items } = useItemsStore.getState()
  return {
    mode,
    fit,
    media: {
      id: mediaId,
      type: mediaType,
      fileName: media.fileName,
      fps,
      durationFrames,
      width: media.width,
      height: media.height,
      hasAudio: mediaType === 'video' && !!media.audioCodec,
      src,
      thumbnailUrl,
    },
    subclipName: inSubclip ? subclip.name : null,
    sourceMarks: { in: roundMark(inPoint), out: roundMark(outPoint) },
    sourceWindow: resolveSourceWindow(inSubclip ? activeWindow : null, durationFrames),
    recordMarks: {
      in: markers.autoMark === 'in' ? null : roundMark(markers.inPoint),
      out: markers.autoMark === 'out' ? null : roundMark(markers.outPoint),
    },
    playhead: Math.max(0, Math.round(usePlaybackStore.getState().currentFrame)),
    timelineFps,
    tracks,
    items,
    activeTrackId: useSelectionStore.getState().activeTrackId,
    patch: {
      video: editor.sourcePatchVideoEnabled,
      audio: editor.sourcePatchAudioEnabled,
      videoTrackId: editor.sourcePatchVideoTrackId,
      audioTrackId: editor.sourcePatchAudioTrackId,
    },
    compositionId: getActiveSessionCompositionId(),
    newId: () => crypto.randomUUID(),
  }
}

function roundMark(frame: number | null): number | null {
  return frame === null ? null : Math.round(frame)
}

function mediaPathRecord(media: MediaMetadata | undefined): Record<string, string> | undefined {
  const path = media ? resolveMediaFilePath(media, getWorkspaceRoot()) : null
  return media && path ? { [media.id]: path } : undefined
}

async function applySourceEdit(
  mode: SourceEditMode,
  plan: SourceEditPlan,
  mediaId: string,
): Promise<void> {
  const session = useSessionStore.getState()
  if (!session.sessionOpen) {
    getLogger().warn('Source edit: No open session')
    toast.error(i18n.t('sourceEdit.toast.failed'))
    return
  }
  const added: TimelineCommand[] = []
  try {
    for (const step of plan.addTracks) {
      await session.dispatchCommand(step.command, step.meta, undefined, undefined, step.seed)
      added.push(step.meta)
    }
    const media = mediaPathRecord(useMediaLibraryStore.getState().mediaById[mediaId])
    const transitionsBefore = useTransitionsStore.getState().transitions
    const delta = await session.dispatchCommand(
      plan.edit.command,
      plan.edit.meta,
      media,
      undefined,
      plan.edit.seed,
    )
    if (!delta) return
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    await undoAddedTracks(added)
    toast.error(i18n.t('sourceEdit.toast.failed'), {
      description: error instanceof Error ? error.message : String(error),
    })
    return
  }

  useTimelineSettingsStore.getState().markDirty()
  // A command dispatched while this one was in flight projects the result instead.
  const itemById = useItemsStore.getState().itemById
  const created = plan.newItemIds.flatMap((id) => (itemById[id] ? [itemById[id]] : []))
  if (created.length === 0) return
  usePlaybackStore
    .getState()
    .setCurrentFrame(Math.max(...created.map((item) => item.from + item.durationInFrames)))
  toast.success(
    i18n.t(mode === 'insert' ? 'sourceEdit.toast.insertApplied' : 'sourceEdit.toast.overwriteApplied'),
  )
}

/** Takes back the tracks a rejected edit added, while they are still the latest undo steps. */
async function undoAddedTracks(added: readonly TimelineCommand[]): Promise<void> {
  for (const meta of [...added].reverse()) {
    const session = useSessionStore.getState()
    if (session.undoEntries.at(-1)?.command !== meta) return
    await session.undo()
  }
}

function refusalMessage(refusal: SourceEditRefusal): string {
  switch (refusal.reason) {
    case 'emptyRange':
      return i18n.t('editor.sourceMonitor.emptyRange')
    case 'fitToFillNeedsRecordRange':
      return i18n.t('sourceEdit.toast.fitToFillNeedsRecordRange')
    case 'patchDisabled':
      return i18n.t('sourceEdit.toast.patchDisabled')
    case 'audioPatchDisabled':
      return i18n.t('sourceEdit.toast.audioPatchDisabled')
    case 'videoPatchDisabled':
      return i18n.t('sourceEdit.toast.videoPatchDisabled')
    case 'noTargets':
      return i18n.t('sourceEdit.toast.noTargets')
    case 'lockedTarget':
      return i18n.t('sourceEdit.toast.lockedTarget', { name: refusal.trackName })
  }
}
