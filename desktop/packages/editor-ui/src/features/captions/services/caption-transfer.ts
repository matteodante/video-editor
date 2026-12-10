import type { CaptionsBridge, NativeTranscript, SubtitleCue, SubtitleFileFormat } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import { useSelectionStore } from '@/shared/state/selection'
import { toNativeTranscript } from '@/shared/utils/native-transcript'
import {
  commitTimelineItems,
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '../deps/timeline'
import { getCaptionStyleTemplateFromPreset, importMediaTranscriptionService } from '../deps/media-library'
import { useProjectStore } from '../deps/projects'
import { useSettingsStore } from '../deps/settings'
import { buildImportedCaptions, captionItemCues, type CaptionFile } from '../utils/caption-cues'

export function captionsBridge(): CaptionsBridge | null {
  return globalThis.window?.editorHost?.captions ?? null
}

function requireCaptionsBridge(): CaptionsBridge {
  const bridge = captionsBridge()
  if (!bridge) throw new Error('Caption files need the desktop engine')
  return bridge
}

/** Electron wraps a rejected bridge call as `Error invoking remote method '…': Error: …`; keep the engine's sentence. */
export function bridgeErrorMessage(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error)
  return raw.replace(/^Error invoking remote method '[^']*':\s*/, '').replace(/^(?:Error:\s*)+/, '')
}

/** The main timeline, the one `forTimeline` reads, also while a composition is open. */
function mainTimeline(): { items: readonly TimelineItem[]; tracks: readonly TimelineTrack[] } {
  const main = useCompositionNavigationStore.getState().mainHolder
  if (main) return main
  return useItemsStore.getState()
}

/** The main timeline's caption and subtitle items as cues in timeline seconds. */
export function timelineCaptionCues(): SubtitleCue[] {
  const { items, tracks } = mainTimeline()
  return captionItemCues(items, tracks, useTimelineSettingsStore.getState().fps)
}

/** The stored transcripts of the main timeline's media, as the engine plays them on it: timeline seconds, cuts left out. */
export async function transcriptCues(): Promise<SubtitleCue[]> {
  const bridge = requireCaptionsBridge()
  const mediaIds = [
    ...new Set(
      mainTimeline().items.flatMap((item) =>
        (item.type === 'video' || item.type === 'audio') && item.mediaId ? [item.mediaId] : [],
      ),
    ),
  ]
  if (mediaIds.length === 0) return []

  const { mediaTranscriptionService } = await importMediaTranscriptionService()
  const withTranscript = await mediaTranscriptionService.getTranscriptMediaIds(mediaIds)
  const transcripts: { mediaId: string; transcript: NativeTranscript }[] = []
  for (const mediaId of mediaIds.filter((id) => withTranscript.has(id))) {
    const stored = await mediaTranscriptionService.getTranscript(mediaId)
    if (stored) transcripts.push({ mediaId, transcript: toNativeTranscript(stored) })
  }
  if (transcripts.length === 0) return []

  await useSessionStore.getState().flush()
  return [...(await bridge.forTimeline(transcripts))]
}

export function captionFileName(projectName: string | undefined, format: SubtitleFileFormat): string {
  const stem = projectName?.replace(/[\\/:*?"<>|]+/g, '-').trim() || 'captions'
  return `${stem}.${format}`
}

/** Asks where to save and writes the cues; the saved path, or `null` when the user cancels. */
export function saveCaptionFile(
  cues: readonly SubtitleCue[],
  format: SubtitleFileFormat,
): Promise<string | null> {
  const projectName = useProjectStore.getState().currentProject?.name
  return requireCaptionsBridge().saveFile(cues, format, captionFileName(projectName, format))
}

/** Asks for a caption file and parses it; `null` when the user cancels. */
export function openCaptionFile(): Promise<CaptionFile | null> {
  return requireCaptionsBridge().openFile()
}

/** Adds the file's cues to the open timeline on a new caption track, as one undoable edit; the item, or `null` when no cue has text. */
export function addCaptionFileToTimeline(file: CaptionFile): { itemId: string; trackId: string; cueCount: number } | null {
  const { tracks } = useItemsStore.getState()
  const project = useProjectStore.getState().currentProject
  const canvasWidth = project?.metadata.width ?? DEFAULT_PROJECT_WIDTH
  const canvasHeight = project?.metadata.height ?? DEFAULT_PROJECT_HEIGHT
  const styleTemplate = getCaptionStyleTemplateFromPreset(
    useSettingsStore.getState().defaultCaptionStylePresetId,
    canvasWidth,
    canvasHeight,
  )
  const built = buildImportedCaptions({
    file,
    tracks,
    fps: useTimelineSettingsStore.getState().fps,
    canvasWidth,
    canvasHeight,
    ...(styleTemplate ? { styleTemplate } : {}),
  })
  if (!built) return null

  commitTimelineItems({ items: [built.item], tracks: [...tracks, built.track] })
  useSelectionStore.getState().selectItems([built.item.id])
  return { itemId: built.item.id, trackId: built.track.id, cueCount: built.item.cues.length }
}
