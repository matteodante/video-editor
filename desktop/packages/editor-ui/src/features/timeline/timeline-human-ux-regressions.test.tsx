import { describe, it, expect, beforeEach, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { toast } from 'sonner'
import * as mediaStorage from '@/features/media-library/deps/storage'
import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { useItemsStore } from './stores/items-store'
import { useTimelineSettingsStore } from './stores/timeline-settings-store'
import { useSessionStore } from './stores/session-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useCompositionsStore } from './stores/compositions-store'
import { useMediaLibraryStore } from './deps/media-library-store'
import {
  computeReplacedClipMediaUpdates,
  replaceClipMedia,
} from './stores/actions/replace-media-actions'
import { insertFreezeFrame } from './stores/actions/edit/freeze-frame-actions'
import { rippleDeleteItems } from './stores/actions/item-move-delete-actions'
import {
  findLatestUndoElsewhere,
  isNewerChangesElsewhereError,
  undoFromUi,
} from './stores/session-undo-elsewhere'
import { setSpeedCurve } from '@/studio/speed/actions'
import { clipSourcePosition } from '@/studio/speed'
import { SpeedCurveGraph } from '@/studio/speed/panel/speed-curve-graph'
import { createEtaSmootherState, updateSmoothedEta } from '@/features/export/utils/export-eta'
import { renameMediaItem } from '@/features/media-library/components/media-card-file-actions'
import { useEditorStore } from '@/shared/state/editor'
import { useProjectStore } from './deps/projects'
import { useSelectionStore } from '@/shared/state/selection'

function makeTrack(
  id: string,
  kind: 'video' | 'audio',
  order: number,
  overrides: Partial<TimelineTrack> = {},
): TimelineTrack {
  return {
    id,
    name: kind === 'video' ? `V${order + 1}` : `A${order + 1}`,
    kind,
    height: 44,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    order,
    items: [],
    ...overrides,
  }
}

function makeMedia(id: string, overrides: Partial<MediaMetadata> = {}): MediaMetadata {
  return {
    id,
    storageType: 'path',
    filePath: `/tmp/${id}.mp4`,
    fileName: `${id}.mp4`,
    fileSize: 1024,
    mimeType: 'video/mp4',
    duration: 10,
    width: 1920,
    height: 1080,
    fps: 30,
    codec: 'h264',
    bitrate: 5_000_000,
    tags: [],
    createdAt: 1,
    updatedAt: 1,
    ...overrides,
  }
}

function makeVideo(id: string, overrides: Partial<TimelineItem> = {}): TimelineItem {
  return {
    id,
    type: 'video',
    trackId: 't-v1',
    from: 0,
    durationInFrames: 90,
    label: `${id}.mp4`,
    mediaId: 'm-a',
    src: 'blob:a',
    sourceStart: 0,
    sourceEnd: 90,
    sourceDuration: 300,
    sourceFps: 30,
    speed: 1,
    sourceWidth: 1920,
    sourceHeight: 1080,
    ...overrides,
  } as TimelineItem
}

describe('Slice 2B adversarial review regressions', () => {
  beforeEach(() => {
    vi.restoreAllMocks()
    useItemsStore.getState().setTracks([
      makeTrack('t-v1', 'video', 0),
      makeTrack('t-a1', 'audio', 1, { syncLock: true }),
    ])
    useItemsStore.getState().setItems([])
    useTimelineSettingsStore.getState().setFps(30)
    useCompositionsStore.getState().setCompositions([])
    usePlaybackStore.getState().setCurrentFrame(0)
    useEditorStore.getState().setLinkedSelectionEnabled(true)
    useSessionStore.setState({
      activeContextKey: '__root__',
      historyByContext: {},
      transactionDepth: 0,
      undoDepth: 0,
      redoDepth: 0,
    })
  })

  describe('Replace media regressions', () => {
    it('replaces a linked audio clip with an audio-only file and unlinks incompatible video partner in one batch', () => {
      const mOld = makeMedia('m-old', { fileName: 'take1.mp4', mimeType: 'video/mp4', duration: 10 })
      const mAudioOnly = makeMedia('m-aud', {
        fileName: 'voice.mp3',
        mimeType: 'audio/mpeg',
        duration: 10,
        width: 0,
        height: 0,
      })
      useMediaLibraryStore.setState({
        mediaItems: [mOld, mAudioOnly],
        mediaById: { 'm-old': mOld, 'm-aud': mAudioOnly },
      })
      const v1 = makeVideo('v1', {
        mediaId: 'm-old',
        linkedGroupId: 'grp-1',
        sourceStart: 0,
        sourceEnd: 90,
      })
      const a1 = {
        id: 'a1',
        type: 'audio',
        trackId: 't-a1',
        from: 0,
        durationInFrames: 90,
        label: 'take1.mp4',
        mediaId: 'm-old',
        src: 'blob:old',
        sourceStart: 0,
        sourceEnd: 90,
        sourceDuration: 300,
        sourceFps: 30,
        speed: 1,
        linkedGroupId: 'grp-1',
      } as TimelineItem
      useItemsStore.getState().setItems([v1, a1])

      const ok = replaceClipMedia('a1', 'm-aud')
      expect(ok).toBe(true)
      expect(useSessionStore.getState().undoDepth).toBe(1)
      const afterAudio = useItemsStore.getState().itemById['a1']
      const afterVideo = useItemsStore.getState().itemById['v1']
      expect(afterAudio?.mediaId).toBe('m-aud')
      expect(afterAudio?.linkedGroupId).toBeUndefined()
      expect(afterVideo?.mediaId).toBe('m-old')
      expect(afterVideo?.linkedGroupId).toBeUndefined()
    })

    it('refuses replacing a locked anchor clip without mutating an unlocked linked partner', () => {
      const mOld = makeMedia('m-old', { fileName: 'take1.mp4', mimeType: 'video/mp4', duration: 10 })
      const mNew = makeMedia('m-new', { fileName: 'take2.mp4', mimeType: 'video/mp4', duration: 10 })
      useMediaLibraryStore.setState({
        mediaItems: [mOld, mNew],
        mediaById: { 'm-old': mOld, 'm-new': mNew },
      })
      useItemsStore.getState().setTracks([
        makeTrack('t-v1', 'video', 0, { locked: true }),
        makeTrack('t-a1', 'audio', 1, { locked: false }),
      ])
      const v1 = makeVideo('v1', { mediaId: 'm-old', linkedGroupId: 'grp-lock' })
      const a1 = {
        id: 'a1',
        type: 'audio',
        trackId: 't-a1',
        from: 0,
        durationInFrames: 90,
        label: 'take1.mp4',
        mediaId: 'm-old',
        src: 'blob:old',
        sourceStart: 0,
        sourceEnd: 90,
        sourceDuration: 300,
        sourceFps: 30,
        speed: 1,
        linkedGroupId: 'grp-lock',
      } as TimelineItem
      useItemsStore.getState().setItems([v1, a1])

      expect(replaceClipMedia('v1', 'm-new')).toBe(false)
      expect(useItemsStore.getState().itemById['v1']?.mediaId).toBe('m-old')
      expect(useItemsStore.getState().itemById['a1']?.mediaId).toBe('m-old')
    })

    it('computes used source range accurately for speed-ramped and reversed clips', () => {
      const ramped = makeVideo('v-ramp', {
        durationInFrames: 60,
        sourceStart: 0,
        sourceEnd: 120,
        speedCurve: {
          keys: [
            { frame: 0, speed: 2, ease: 'linear' },
            { frame: 60, speed: 2, ease: 'linear' },
          ],
        },
      })
      const shortMedia = makeMedia('m-short', { duration: 3, fps: 30 }) // 90 frames < 120 used
      const longMedia = makeMedia('m-long', { duration: 5, fps: 30 }) // 150 frames >= 120 used
      expect(computeReplacedClipMediaUpdates(ramped, shortMedia, 30)).toEqual({
        ok: false,
        reason: 'too_short',
      })
      const rampOk = computeReplacedClipMediaUpdates(ramped, longMedia, 30)
      expect(rampOk.ok).toBe(true)

      const reversed = makeVideo('v-rev', {
        durationInFrames: 60,
        sourceStart: 10,
        sourceEnd: 70,
        isReversed: true,
        reverseConformSrc: 'blob:old-rev',
      })
      const revOk = computeReplacedClipMediaUpdates(reversed, longMedia, 30)
      expect(revOk.ok).toBe(true)
      if (revOk.ok) {
        expect(revOk.updates.mediaId).toBe('m-long')
        expect((revOk.updates as { reverseConformSrc?: string }).reverseConformSrc).toBeUndefined()
      }
    })
  })

  describe('Freeze frame & speed curve regressions', () => {
    it('computes speed-ramped source position via clipSourcePosition and notifies on freeze errors', async () => {
      const ramped = makeVideo('v-ramp', {
        from: 10,
        durationInFrames: 60,
        sourceStart: 20,
        sourceEnd: 140,
        sourceDuration: 300,
        speedCurve: {
          keys: [
            { frame: 0, speed: 2, ease: 'linear' },
            { frame: 60, speed: 2, ease: 'linear' },
          ],
        },
      })
      // 15 timeline frames into 2x ramp = 30 source frames from sourceStart 20 -> source frame 50
      expect(Math.round(clipSourcePosition(ramped, 15, 30).frame)).toBe(50)
      const constant = makeVideo('v-const', { from: 10, durationInFrames: 60, sourceStart: 20, speed: 1 })
      expect(Math.round(clipSourcePosition(constant, 15, 30).frame)).toBe(35)

      const warnSpy = vi.spyOn(toast, 'warning').mockImplementation(() => '1')
      useItemsStore.getState().setItems([ramped])
      useProjectStore.setState({ currentProject: { id: 'p1' } as never })
      const outside = await insertFreezeFrame('v-ramp', 0)
      expect(outside).toBe(false)
      expect(warnSpy).toHaveBeenCalled()
    })

    it('omits 1x Y-axis label on compact plotHeight < 48 and avoids overlapping multi-key source labels in Italian', () => {
      const compactHtml = renderToStaticMarkup(
        <SpeedCurveGraph
          curve={{
            keys: [
              { frame: 0, speed: 1 },
              { frame: 4, speed: 2 },
              { frame: 60, speed: 1 },
            ],
          }}
          duration={60}
          clipFrom={0}
          playhead={30}
          fps={30}
          pixelsPerSecond={100}
          scrollLeft={0}
          viewportWidth={600}
          sourceFramesByKey={[0, 6, 90]}
          sourceFrameAtPlayhead={45}
          plotHeight={36}
          draggingIndex={null}
          onKeyPointerDown={() => {}}
          label="Curva velocità"
          sourceFramesLabel="Fotogrammi sorgente"
          sourceFramesTooltip="Fotogramma sorgente a ogni chiave"
        />,
      )
      expect(compactHtml).not.toContain('>1×<')
      expect(compactHtml).toContain('>10×<')
      expect(compactHtml).toContain('>0.1×<')

      const k0 = Number(compactHtml.match(/data-testid="speed-key-source-0"[^>]*x="([0-9.]+)"/)?.[1])
      const k1 = Number(compactHtml.match(/data-testid="speed-key-source-1"[^>]*x="([0-9.]+)"/)?.[1])
      expect(k0).toBeGreaterThan(100)
      expect(k1).toBeGreaterThan(k0)
    })

    it('shows Close gap toast when setSpeedCurve shortens clip on commit, but suppresses during drag transaction', async () => {
      const v1 = makeVideo('v1', { from: 0, durationInFrames: 90, sourceStart: 0, sourceEnd: 90 })
      const v2 = makeVideo('v2', { from: 90, durationInFrames: 60, sourceStart: 0, sourceEnd: 60 })
      useItemsStore.getState().setItems([v1, v2])
      useSelectionStore.setState({ selectedItemIds: ['v1'] })

      const infoSpy = vi.spyOn(toast, 'info').mockImplementation(() => '1')
      vi.spyOn(useSessionStore.getState(), 'dispatchCommand').mockImplementation(async () => {
        useItemsStore.getState().setItems([
          { ...v1, durationInFrames: 45 },
          v2,
        ])
        return { revision: 1, affectedItemIds: ['v1'], brokenTransitionIds: [] } as never
      })

      // During drag (transactionDepth > 0): suppressed
      useSessionStore.setState({ transactionDepth: 1 })
      await setSpeedCurve('v1', {
        keys: [
          { frame: 0, speed: 2, ease: 'linear' },
          { frame: 45, speed: 2, ease: 'linear' },
        ],
      })
      expect(infoSpy).not.toHaveBeenCalled()

      // Committed edit: shows gap toast with Close gap action
      useItemsStore.getState().setItems([v1, v2])
      useSessionStore.setState({ transactionDepth: 0 })
      await setSpeedCurve('v1', {
        keys: [
          { frame: 0, speed: 2, ease: 'linear' },
          { frame: 45, speed: 2, ease: 'linear' },
        ],
      })
      expect(infoSpy).toHaveBeenCalled()
      const opts = infoSpy.mock.calls[0]?.[1] as { action?: { label?: string } } | undefined
      expect(opts?.action?.label).toBeTruthy()
    })
  })

  describe('Ripple delete sync-lock toast, Export ETA dedup, Rename error, Undo elsewhere', () => {
    it('shows sync-lock cut toast only for cut/removed clips on other tracks, ignoring merely shifted clips', async () => {
      const v1 = makeVideo('v1', { trackId: 't-v1', from: 0, durationInFrames: 30 })
      const music = {
        id: 'm1',
        type: 'audio',
        trackId: 't-a1',
        from: 0,
        durationInFrames: 120,
        label: 'music.wav',
        mediaId: 'm-a',
        src: 'blob:m',
        sourceStart: 0,
        sourceEnd: 120,
        sourceDuration: 300,
        sourceFps: 30,
        speed: 1,
      } as TimelineItem
      const shiftedOnly = { ...music, id: 'm2', from: 150, durationInFrames: 30 } as TimelineItem
      useItemsStore.getState().setItems([v1, music, shiftedOnly])

      const infoSpy = vi.spyOn(toast, 'info').mockImplementation(() => '1')
      vi.spyOn(useSessionStore.getState(), 'dispatchCommand').mockImplementation(async () => {
        // m1 was cut (duration shrunk 120 -> 90), m2 was only shifted (from 150 -> 120, same duration 30)
        useItemsStore.getState().setItems([
          { ...music, durationInFrames: 90 },
          { ...shiftedOnly, from: 120 },
        ])
        return { revision: 1, affectedItemIds: ['m1', 'm2'], brokenTransitionIds: [] } as never
      })

      await rippleDeleteItems(['v1'])
      expect(infoSpy).toHaveBeenCalledTimes(1)
      const [message, options] = infoSpy.mock.calls[0]!
      expect(String(message)).toMatch(/1 clip/i)
      expect((options as { action?: { label?: string } })?.action?.label).toBeTruthy()
    })

    it('deduplicates identical ETA samples across re-renders so EMA does not drift', () => {
      const state = createEtaSmootherState()
      const sample1 = { status: 'rendering' as const, elapsedSeconds: 5, renderedFrames: 50, totalFrames: 150, progress: 33 }
      const first = updateSmoothedEta(state, sample1)
      expect(first).toBe(10)
      const sample2 = { status: 'rendering' as const, elapsedSeconds: 6, renderedFrames: 60, totalFrames: 120, progress: 50 }
      const second = updateSmoothedEta(state, sample2)
      const beforeDup = state.smoothedSeconds
      const dup = updateSmoothedEta(state, sample2)
      expect(dup).toBe(second)
      expect(state.smoothedSeconds).toBe(beforeDup)
    })

    it('shows error toast and does not fake rename when updateMedia fails', async () => {
      const m = makeMedia('m1', { fileName: 'CAM_001.MP4' })
      useMediaLibraryStore.setState({ mediaItems: [m], mediaById: { m1: m } })
      vi.spyOn(mediaStorage, 'updateMedia').mockRejectedValue(new Error('disk full'))
      const errorSpy = vi.spyOn(toast, 'error').mockImplementation(() => '1')

      const ok = await renameMediaItem('m1', 'New Title')
      expect(ok).toBe(false)
      expect(errorSpy).toHaveBeenCalled()
      expect(useMediaLibraryStore.getState().mediaById['m1']?.displayName).toBeUndefined()
    })

    it('handles redo editSeq bump, isNewerChangesElsewhereError, and transactionDepth guard in undoFromUi', async () => {
      expect(isNewerChangesElsewhereError(new Error('Refused: another timeline has newer changes'))).toBe(true)
      expect(isNewerChangesElsewhereError(new Error('some other error'))).toBe(false)

      const target = findLatestUndoElsewhere(
        {
          activeContextKey: '__root__',
          historyByContext: {
            'comp-1': {
              undoEntries: [{ command: { type: 'TRIM_ITEM', payload: {} }, timestamp: 100, editSeq: 5 }],
              redoEntries: [],
            },
            'comp-2': {
              undoEntries: [{ command: { type: 'MOVE_ITEM', payload: {} }, timestamp: 50, editSeq: 9 }],
              redoEntries: [],
            },
          },
        },
        {
          'comp-1': { id: 'comp-1', name: 'Comp A' } as never,
          'comp-2': { id: 'comp-2', name: 'Comp B' } as never,
        },
      )
      // Higher editSeq wins even with older timestamp (after redo)
      expect(target?.compositionId).toBe('comp-2')

      // During active drag (transactionDepth > 0), undoFromUi does nothing
      const undoSpy = vi.spyOn(useSessionStore.getState(), 'undo').mockResolvedValue()
      useSessionStore.setState({ transactionDepth: 1 })
      await undoFromUi()
      expect(undoSpy).not.toHaveBeenCalled()

      // When Rust rejects with "another timeline has newer changes", shows elsewhere toast
      const infoSpy = vi.spyOn(toast, 'info').mockImplementation(() => '1')
      useCompositionsStore.getState().setCompositions([
        {
          id: 'comp-2',
          name: 'Comp B',
          items: [],
          tracks: [],
          transitions: [],
          keyframes: [],
          fps: 30,
          width: 640,
          height: 360,
          durationInFrames: 60,
        },
      ])
      useSessionStore.setState({
        activeContextKey: '__root__',
        transactionDepth: 0,
        historyByContext: {
          __root__: {
            undoEntries: [{ command: { type: 'TRIM_ITEM', payload: {} }, timestamp: 10, editSeq: 2 }],
            redoEntries: [],
          },
          'comp-2': {
            undoEntries: [{ command: { type: 'MOVE_ITEM', payload: {} }, timestamp: 50, editSeq: 9 }],
            redoEntries: [],
          },
        },
      })
      undoSpy.mockRejectedValueOnce(new Error('another timeline has newer changes'))
      await undoFromUi()
      expect(infoSpy).toHaveBeenCalled()
    })
  })
})
