/**
 * Active editing-context lookups that resolve store entities or throw typed `StudioError`s.
 */

import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem } from '@/types/timeline'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useCompositionNavigationStore } from '@/features/timeline/stores/composition-navigation-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import type { TimelineContext } from './types'
import { notFoundError } from './errors'

const CONTEXT_HINT = 'Ids belong to one editing context (main timeline or open composition).'

function getTimelineContext(): TimelineContext {
  const activeCompositionId = useCompositionNavigationStore.getState().activeCompositionId
  if (activeCompositionId === null) {
    return { kind: 'main' }
  }
  const composition = useCompositionsStore.getState().compositionById[activeCompositionId]
  return {
    kind: 'composition',
    id: activeCompositionId,
    name: composition?.name ?? activeCompositionId,
  }
}

function contextPlacement(context: TimelineContext): string {
  if (context.kind === 'main') return 'on the main timeline'
  return `in composition ${JSON.stringify(context.name)}`
}

export function requireClip(id: string, method?: string, argument = 'clipId'): TimelineItem {
  const item = useItemsStore.getState().itemById[id]
  if (item) return item
  const valid = useItemsStore.getState().items.map((candidate) => candidate.id)
  throw notFoundError({
    method: method ?? '',
    argument,
    kind: 'clip',
    id,
    expectation: `an existing clip id ${contextPlacement(getTimelineContext())}`,
    valid,
    hint: CONTEXT_HINT,
  })
}

export function requireMedia(id: string, method?: string, argument = 'mediaId'): MediaMetadata {
  const media = useMediaLibraryStore.getState().mediaById[id]
  if (media) return media
  const valid = useMediaLibraryStore.getState().mediaItems.map((candidate) => candidate.id)
  throw notFoundError({
    method: method ?? '',
    argument,
    kind: 'media',
    id,
    expectation: 'an existing media id in the media library',
    valid,
    hint: 'Media ids are workspace-wide.',
  })
}
