import type { CompositionInputProps } from '@/types/export'
import type { TimelineItem } from '@/types/timeline'
import { convertTimelineToComposition } from '../deps/export-contract'
import type { SubComposition } from '../stores/compositions-store'
import { uiKeyframesToCanonical21 } from '../stores/session-patch'

function sanitizeTimelineItemForSignature(item: TimelineItem) {
  const serializableItem = {
    ...item,
  } as Partial<TimelineItem> & {
    src?: string
    thumbnailUrl?: string
    waveformData?: number[]
  }
  delete serializableItem.src
  delete serializableItem.thumbnailUrl
  delete serializableItem.waveformData
  return serializableItem
}

function buildSignatureNode(
  compositionId: string,
  compositionById: Record<string, SubComposition | undefined>,
  path: ReadonlySet<string>,
): unknown {
  const composition = compositionById[compositionId]
  if (!composition) {
    return { id: compositionId, missing: true }
  }

  if (path.has(compositionId)) {
    return { id: compositionId, cycle: true }
  }

  const nextPath = new Set(path)
  nextPath.add(compositionId)

  return {
    id: composition.id,
    name: composition.name,
    fps: composition.fps,
    width: composition.width,
    height: composition.height,
    durationInFrames: composition.durationInFrames,
    backgroundColor: composition.backgroundColor ?? null,
    tracks: composition.tracks,
    items: composition.items.map((item) => ({
      item: sanitizeTimelineItemForSignature(item),
      child:
        item.type === 'composition' && item.compositionId
          ? buildSignatureNode(item.compositionId, compositionById, nextPath)
          : null,
    })),
    transitions: composition.transitions,
    keyframes: composition.keyframes,
  }
}

export function buildSubCompositionInput(composition: SubComposition): CompositionInputProps {
  return convertTimelineToComposition(
    composition.tracks,
    composition.items,
    composition.transitions,
    composition.fps,
    composition.width,
    composition.height,
    null,
    null,
    composition.keyframes,
    composition.backgroundColor,
  )
}

export function collectSubCompositionMediaIds(
  compositionId: string,
  compositionById: Record<string, SubComposition | undefined>,
): string[] {
  const mediaIds = new Set<string>()
  const visited = new Set<string>()

  const visit = (currentCompositionId: string) => {
    if (visited.has(currentCompositionId)) {
      return
    }

    visited.add(currentCompositionId)

    const composition = compositionById[currentCompositionId]
    if (!composition) {
      return
    }

    for (const item of composition.items) {
      if (item.mediaId) {
        mediaIds.add(item.mediaId)
      }

      if (item.type === 'composition' && item.compositionId) {
        visit(item.compositionId)
      }
    }
  }

  visit(compositionId)
  return [...mediaIds]
}

export function buildSubCompositionPreviewSignature(
  compositionId: string,
  compositionById: Record<string, SubComposition | undefined>,
): string {
  return JSON.stringify(buildSignatureNode(compositionId, compositionById, new Set()))
}

export function getSubCompositionThumbnailFrame(durationInFrames: number): number {
  if (durationInFrames <= 1) {
    return 0
  }

  return Math.min(durationInFrames - 1, Math.max(0, Math.round((durationInFrames - 1) * 0.2)))
}

export function buildSubCompositionThumbnailProjectJson(params: {
  composition: SubComposition
  compositions: readonly SubComposition[]
  mediaFiles: Record<string, string>
  width: number
  height: number
}): string {
  const { composition, compositions, mediaFiles } = params
  const width = Math.max(2, Math.round(params.width / 2) * 2)
  const height = Math.max(2, Math.round(params.height / 2) * 2)
  const fps = Number.isFinite(composition.fps) && composition.fps > 0 ? composition.fps : 30
  const durationInFrames = Math.max(1, Math.round(composition.durationInFrames))

  const serializedCompositions = compositions.map((comp) => ({
    ...comp,
    tracks: comp.tracks.map((track) => {
      const { items: _ignored, ...rest } = track as typeof track & { items?: unknown[] }
      return { ...rest, items: [] }
    }),
    items: comp.items.map((item) => sanitizeTimelineItemForSignature(item)),
    keyframes: uiKeyframesToCanonical21(comp.keyframes ?? []),
  }))

  return JSON.stringify({
    schemaVersion: '2.1',
    id: `compound-thumb-${composition.id}`,
    name: composition.name,
    metadata: {
      width,
      height,
      fps,
      backgroundColor: composition.backgroundColor || '#000000',
    },
    ...(Object.keys(mediaFiles).length > 0 ? { media: mediaFiles } : {}),
    timeline: {
      tracks: [
        {
          id: 'thumb-v1',
          name: 'V1',
          kind: 'video',
          order: 0,
          visible: true,
          muted: true,
          solo: false,
          volume: 0,
          items: [],
        },
      ],
      items: [
        {
          id: 'thumb-wrap',
          type: 'composition',
          trackId: 'thumb-v1',
          from: 0,
          durationInFrames,
          compositionId: composition.id,
          compositionWidth: composition.width,
          compositionHeight: composition.height,
          sourceStart: 0,
          sourceFps: fps,
          speed: 1,
          transform: { x: 0, y: 0, width, height, rotation: 0, opacity: 1 },
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: serializedCompositions,
    },
  })
}
