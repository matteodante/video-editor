import { beforeEach, describe, expect, it, vi } from 'vitest'
import { buildTimelineItemContextMenuProps, type TimelineItemContextMenuParams } from './build-context-menu-props'
import { startActivityHolds } from '@/infrastructure/side-work/activity-holds'
import type { SideWorkScheduler } from '@/infrastructure/side-work/scheduler'
import { usePreviewCacheStore } from '@/shared/state/preview-cache'
import { useSelectionStore } from '@/shared/state/selection'
import type { HostBridge } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../../stores/items-store'

function makeMenuParams(
  item: TimelineItem,
  overrides: Partial<TimelineItemContextMenuParams> = {},
): TimelineItemContextMenuParams {
  const noop = () => {}
  return {
    item,
    trackLocked: false,
    isBroken: false,
    isSelected: true,
    hasSpeakableText: false,
    hasGeneratedCaptions: false,
    keyframedProperties: [],
    closerEdge: null,
    hasJoinableLeft: false,
    hasJoinableRight: false,
    reverseMenuShowsUnreverse: false,
    isRemovingFillers: false,
    isCompositionItem: false,
    isSceneDetectionActive: false,
    caption: {
      canManageCaptions: false,
      transcriptStatus: 'idle',
      canExtractEmbeddedSubtitles: false,
      hasConsolidatablePerCueCaptions: false,
      handleGenerateCaptions: noop,
      handleExtractEmbeddedSubtitles: noop,
      handleConsolidateCaptionsToSegment: noop,
    } as unknown as TimelineItemContextMenuParams['caption'],
    getCanJoinSelected: () => false,
    getCanLinkSelected: () => false,
    getCanUnlinkSelected: () => false,
    handleJoinSelected: noop,
    handleJoinLeft: noop,
    handleJoinRight: noop,
    handleLinkSelected: noop,
    handleUnlinkSelected: noop,
    handleClearAllKeyframes: noop,
    handleClearPropertyKeyframes: noop,
    handleBentoLayout: noop,
    handleReverseSelected: noop,
    handleFreezeFrame: noop,
    handleGenerateAudioFromText: noop,
    handleRemoveSilence: noop,
    handleRemoveFillers: noop,
    handleCreatePreComp: noop,
    handleEnterComposition: noop,
    handleDissolveComposition: noop,
    handleDetectScenes: noop,
    handleRippleDelete: noop,
    handleDelete: noop,
    ...overrides,
  }
}

describe('buildTimelineItemContextMenuProps per-clip proxy target', () => {
  it('exposes proxyMediaId only for non-broken video clips with mediaId', () => {
    const videoClip = {
      id: 'v0',
      type: 'video',
      trackId: 't-video',
      from: 0,
      durationInFrames: 60,
      label: 'Clip 1',
      mediaId: 'm-123',
      sourceWidth: 3840,
      sourceHeight: 2880,
      sourceFps: 59.94,
    } as TimelineItem

    expect(buildTimelineItemContextMenuProps(makeMenuParams(videoClip)).mediaActions?.proxyMediaId).toBe(
      'm-123',
    )
    expect(
      buildTimelineItemContextMenuProps(makeMenuParams(videoClip, { isBroken: true })).mediaActions
        ?.proxyMediaId,
    ).toBeNull()

    const audioClip = {
      id: 'a0',
      type: 'audio',
      trackId: 't-audio',
      from: 0,
      durationInFrames: 60,
      label: 'Audio',
      mediaId: 'm-audio',
      src: 'a.wav',
    } as TimelineItem
    expect(buildTimelineItemContextMenuProps(makeMenuParams(audioClip)).mediaActions?.proxyMediaId).toBeNull()

    const textClip = {
      id: 'txt0',
      type: 'text',
      trackId: 't-text',
      from: 0,
      durationInFrames: 60,
      label: 'Text',
      text: 'Hello',
      color: '#ffffff',
    } as TimelineItem
    expect(buildTimelineItemContextMenuProps(makeMenuParams(textClip)).mediaActions?.proxyMediaId).toBeNull()
  })

  it('wires Open in Motion for regular clips and distinguishes composite-2d items', () => {
    const onOpenInMotion = vi.fn()
    const videoClip = {
      id: 'v0',
      type: 'video',
      trackId: 't-video',
      from: 0,
      durationInFrames: 60,
      label: 'Clip 1',
      mediaId: 'm-123',
      sourceWidth: 1920,
      sourceHeight: 1080,
      sourceFps: 30,
    } as TimelineItem

    const regularProps = buildTimelineItemContextMenuProps(
      makeMenuParams(videoClip, { handleOpenInMotion: onOpenInMotion }),
    )
    expect(regularProps.compositionActions?.canOpenInMotion).toBe(true)
    expect(regularProps.compositionActions?.isMotionCompositionItem).toBeUndefined()
    regularProps.compositionActions?.onOpenInMotion?.()
    expect(onOpenInMotion).toHaveBeenCalledTimes(1)

    const motionCompItem = {
      id: 'c0',
      type: 'composition',
      trackId: 't-video',
      from: 0,
      durationInFrames: 60,
      label: 'Motion Comp',
      compositionId: 'comp-2d',
    } as TimelineItem
    const motionProps = buildTimelineItemContextMenuProps(
      makeMenuParams(motionCompItem, {
        isCompositionItem: true,
        isMotionCompositionItem: true,
        handleOpenInMotion: onOpenInMotion,
      }),
    )
    expect(motionProps.compositionActions?.canOpenInMotion).toBe(false)
    expect(motionProps.compositionActions?.isMotionCompositionItem).toBe(true)
  })

  it('offers channel mapping on audio clips and on video clips whose audio plays', () => {
    const base = { trackId: 't1', from: 0, durationInFrames: 60, label: 'Clip', mediaId: 'm-1', src: 'x' }
    const audioClip = { ...base, id: 'a1', type: 'audio' } as TimelineItem
    const videoClip = { ...base, id: 'v1', type: 'video' } as TimelineItem
    const mutedVideo = { ...base, id: 'v2', type: 'video', embeddedAudioMuted: true } as TimelineItem
    const unlinked = { ...base, id: 'a2', type: 'audio', mediaId: undefined } as TimelineItem
    const channelMap = (item: TimelineItem, isBroken = false) =>
      buildTimelineItemContextMenuProps(makeMenuParams(item, { isBroken })).channelMapItemId

    expect(channelMap(audioClip)).toBe('a1')
    expect(channelMap(videoClip)).toBe('v1')
    expect(channelMap(mutedVideo)).toBeUndefined()
    expect(channelMap(unlinked)).toBeUndefined()
    expect(channelMap(audioClip, true)).toBeUndefined()
  })
})

describe('buildTimelineItemContextMenuProps reverse', () => {
  const video = { id: 'v0', type: 'video', trackId: 't1', from: 0, durationInFrames: 60, label: 'Clip', mediaId: 'm' } as TimelineItem
  const g = globalThis as unknown as { window?: { editorHost?: Partial<HostBridge> } }

  it('shows Reverse refused on a video clip where the engine draws the project, and Unreverse as usual', () => {
    useSelectionStore.getState().clearSelection()
    g.window ??= {}
    const host = g.window.editorHost
    g.window.editorHost = { ...(host ?? {}), session: {} as HostBridge['session'] }
    try {
      useItemsStore.getState().setItems([video])
      expect(buildTimelineItemContextMenuProps(makeMenuParams(video)).mediaActions?.reverseRefused).toBe(true)
      const reversed = { ...video, isReversed: true } as TimelineItem
      useItemsStore.getState().setItems([reversed])
      expect(
        buildTimelineItemContextMenuProps(makeMenuParams(reversed, { reverseMenuShowsUnreverse: true })).mediaActions
          ?.reverseRefused,
      ).toBe(false)
    } finally {
      g.window.editorHost = host
      useItemsStore.getState().setItems([])
    }
  })
})

describe('startActivityHolds RAM preview hold', () => {
  beforeEach(() => {
    usePreviewCacheStore.getState().reset()
  })

  it('holds and releases side-work scheduler when RAM preview becomes active and inactive', async () => {
    const setHeld = vi.fn()
    const scheduler = { setHeld } as unknown as SideWorkScheduler

    startActivityHolds(scheduler)
    await vi.waitFor(() => {
      expect(setHeld).toHaveBeenCalledWith('ram-preview', false)
    })

    usePreviewCacheStore.setState({ active: true })
    expect(setHeld).toHaveBeenLastCalledWith('ram-preview', true)

    usePreviewCacheStore.setState({ active: false })
    expect(setHeld).toHaveBeenLastCalledWith('ram-preview', false)
  })
})
