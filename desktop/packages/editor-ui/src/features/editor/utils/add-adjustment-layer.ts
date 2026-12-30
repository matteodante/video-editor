import type { EditorCommand } from '@editor/host-bridge'
import type { AdjustmentItem } from '@/types/timeline'
import type { VisualEffect } from '@/types/effects'
import {
  getActiveSessionCompositionId,
  serializeItemsForSession,
  serializeTracksForSession,
  useItemsStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import {
  createClassicTrack,
  createDefaultAdjustmentItem,
  findCompatibleTrackForItemType,
  findNearestAvailableSpace,
  getDefaultGeneratedLayerDurationInFrames,
  getTrackKind,
} from '@/features/editor/deps/timeline-utils'
import { selectInsertedLayer } from '@/shared/timeline/inserted-layer'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('AddAdjustmentLayer')

interface AddAdjustmentLayerOptions {
  from?: number
  durationInFrames?: number
}

export function addAdjustmentLayer(
  effects?: VisualEffect[],
  label?: string,
  options: AddAdjustmentLayerOptions = {},
): boolean {
  const { tracks, items } = useItemsStore.getState()
  const { fps } = useTimelineSettingsStore.getState()
  const { activeTrackId } = useSelectionStore.getState()

  const referenceTrack = findCompatibleTrackForItemType({
    tracks,
    items,
    itemType: 'adjustment',
    preferredTrackId: activeTrackId,
  })

  if (!referenceTrack) {
    logger.warn('No available track for adjustment layer')
    return false
  }

  const durationInFrames =
    typeof options.durationInFrames === 'number' && Number.isFinite(options.durationInFrames)
      ? Math.max(1, Math.round(options.durationInFrames))
      : getDefaultGeneratedLayerDurationInFrames(fps)

  const videoTracks = tracks
    .filter((track) => !track.isGroup && getTrackKind(track) === 'video' && !track.locked)
    .sort((left, right) => (left.order ?? 0) - (right.order ?? 0))
  const topVideoTrack = videoTracks[0] ?? referenceTrack

  const proposedPosition =
    typeof options.from === 'number' && Number.isFinite(options.from)
      ? Math.max(0, Math.round(options.from))
      : usePlaybackStore.getState().currentFrame
  const topTrackPosition = findNearestAvailableSpace(
    proposedPosition,
    durationInFrames,
    topVideoTrack.id,
    items,
  )

  let targetTrack = topVideoTrack
  let createdTrack = false
  if (topTrackPosition !== proposedPosition) {
    targetTrack = createClassicTrack({
      tracks,
      kind: 'video',
      order: (topVideoTrack.order ?? 0) - 1,
      height: topVideoTrack.height,
    })
    createdTrack = true
  }

  const adjustmentItem: AdjustmentItem = createDefaultAdjustmentItem({
    trackId: targetTrack.id,
    from: proposedPosition,
    durationInFrames,
    effects,
    label,
  })

  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = []
  if (createdTrack) {
    commands.push({
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession([...tracks, targetTrack]),
      prune_orphans: false,
    })
  }
  commands.push({
    op: 'insertItems',
    composition_id: compId,
    items_json: serializeItemsForSession([adjustmentItem]),
    repair_transitions: false,
  })
  useSessionStore.getState().submitTypedCommand(
    commands,
    {
      type: 'ADD_ADJUSTMENT_LAYER',
      payload: { itemId: adjustmentItem.id, trackCreated: createdTrack },
    },
    {
      seed: {
        ...(createdTrack
          ? {
              tracksById: {
                [targetTrack.id]: {
                  name: targetTrack.name,
                  kind: targetTrack.kind,
                  height: targetTrack.height,
                },
              },
            }
          : {}),
        itemsById: {
          [adjustmentItem.id]: { label: adjustmentItem.label },
        },
      },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        if (createdTrack) {
          store.setTracks([...store.tracks, targetTrack])
        }
        store._addItem(adjustmentItem)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
  selectInsertedLayer(adjustmentItem)
  return true
}
