import { describe, it, expect, beforeEach, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { toast } from 'sonner'
import * as mediaStorage from '@/features/media-library/deps/storage'
import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { parseGoToTimeInput } from '@/shared/utils/time-utils'
import { TimecodeDisplay } from '@/features/preview/components/timecode-display'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { useEditorStore } from '@/shared/state/editor'
import { useItemsStore } from './stores/items-store'
import { useTimelineSettingsStore } from './stores/timeline-settings-store'
import { useCompositionsStore } from './stores/compositions-store'
import { useCompositionNavigationStore } from './stores/composition-navigation-store'
import { useTransitionsStore } from './stores/transitions-store'
import { useSessionStore } from './stores/session-store'
import { useZoomStore } from './stores/zoom-store'
import { hydrateTimelineStoresFromProject } from './stores/timeline-persistence'
import { needsClipVisibilityRefreshAfterZoomSettle } from './hooks/use-clip-visibility'
import { useMediaLibraryStore } from './deps/media-library-store'
import {
  computeReplacedClipMediaUpdates,
  replaceClipMedia,
} from './stores/actions/replace-media-actions'
import { resolveTrimToPlayheadTarget } from './stores/actions/edit/trim-actions'
import { insertFreezeFrame } from './stores/actions/edit/freeze-frame-actions'
import {
  getActiveExportSequenceId,
  listExportableSequences,
} from './stores/actions/export-snapshot'
import { createEtaSmootherState, updateSmoothedEta } from '@/features/export/utils/export-eta'
import { ExportCompleteView } from '@/features/export/components/export-complete-view'
import {
  clearAllTrackHeightOverrides,
  clearAutoFitPaneHeights,
  loadTrackHeightOverrides,
  resolveTrackHeight,
  setAutoFitPaneHeights,
  setTrackHeightOverride,
} from './utils/track-heights'
import {
  capturePlayheadShorteningBaseline,
  clampPlayheadAfterShortening,
} from './stores/playhead-clamp'
import {
  findLatestUndoElsewhere,
  openAndUndoTarget,
  undoFromUi,
} from './stores/session-undo-elsewhere'
import { getMediaDisplayName } from '@/features/media-library/utils/media-display-name'
import {
  renameMediaItem,
  revealMediaInFolder,
} from '@/features/media-library/components/media-card-file-actions'
import { computeSpeedPanelHeight } from '@/studio/speed/panel/speed-curve-panel'
import { SpeedCurveGraph } from '@/studio/speed/panel/speed-curve-graph'
import { resolveTransitionTargetForEdge } from './utils/transition-targets'
import { buildDopesheetEditorProps } from './components/build-dopesheet-editor-props'
import { HOTKEYS } from '@/config/hotkeys'
import { makeTimelineMedia, makeTimelineTrack, makeTimelineVideoItem } from './test-helpers'

const makeTrack = (
  id: string,
  kind: 'video' | 'audio',
  order: number,
  overrides: Partial<TimelineTrack> = {},
): TimelineTrack => makeTimelineTrack({ id, kind, order, height: 44, ...overrides })

const makeVideoItem = (id: string, overrides: Partial<TimelineItem> = {}): TimelineItem =>
  makeTimelineVideoItem({
    id,
    trackId: 't-v1',
    durationInFrames: 90,
    label: 'clip-a.mp4',
    mediaId: 'm-a',
    src: 'blob:a',
    sourceStart: 30,
    sourceEnd: 120,
    sourceDuration: 300,
    speed: 1,
    sourceWidth: 1920,
    sourceHeight: 1080,
    ...(overrides as Partial<VideoItem>),
  })

const makeMedia = (id: string, overrides: Partial<MediaMetadata> = {}): MediaMetadata =>
  makeTimelineMedia({ id, storageType: 'path', filePath: `/media/${id}.mp4`, ...overrides })

describe('Slice 2B — Timeline, Media & Export Human UX', () => {
  beforeEach(() => {
    vi.restoreAllMocks()
    clearAutoFitPaneHeights()
    clearAllTrackHeightOverrides()
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTrack('t-v1', 'video', 0), makeTrack('t-a1', 'audio', 1)])
    useItemsStore.getState().setItems([])
    useTransitionsStore.getState().setTransitions([])
    useCompositionsStore.getState().setCompositions([])
    useCompositionNavigationStore.getState().resetToRoot()
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().setIsDirty(false)
    useSelectionStore.getState().clearSelection()
    usePlaybackStore.getState().pause()
    usePlaybackStore.getState().setCurrentFrame(0)
    useEditorStore.setState({ trackSizePreset: 'medium', hasExplicitTrackSizePreset: false })
    useMediaLibraryStore.setState({ mediaItems: [], mediaById: {}, brokenMediaIds: [] })
  })

  describe('1. Replace media on one clip', () => {
    it('converts source in/out across frame rates and preserves custom label and timing', () => {
      const item = makeVideoItem('v1', {
        label: 'Hero Shot',
        sourceStart: 30,
        durationInFrames: 60,
        sourceFps: 30,
      })
      const oldMedia = makeMedia('m-a', { fileName: 'clip-a.mp4', fps: 30, duration: 10 })
      const newMedia = makeMedia('m-b', {
        fileName: 'clip-b.mp4',
        fps: 60,
        duration: 10,
        width: 3840,
        height: 2160,
      })

      const res = computeReplacedClipMediaUpdates(item, newMedia, 30, oldMedia)
      expect(res.ok).toBe(true)
      if (!res.ok) return
      expect(res.updates.mediaId).toBe('m-b')
      expect(res.updates.sourceFps).toBe(60)
      expect(res.updates.sourceStart).toBe(60)
      expect(res.updates.sourceEnd).toBe(180)
      expect(res.updates.sourceDuration).toBe(600)
      expect((res.updates as { sourceWidth?: number }).sourceWidth).toBe(3840)
      expect(res.updates.label).toBeUndefined()
    })

    it('refuses with toast when replacement file is shorter than used source range', () => {
      const errorSpy = vi.spyOn(toast, 'error').mockImplementation(() => '1')
      const item = makeVideoItem('v1', { durationInFrames: 150, sourceStart: 0, sourceFps: 30 })
      const shortMedia = makeMedia('m-short', { duration: 2, fps: 30 })
      useItemsStore.getState().setItems([item])
      useMediaLibraryStore.setState({
        mediaItems: [makeMedia('m-a'), shortMedia],
        mediaById: { 'm-a': makeMedia('m-a'), 'm-short': shortMedia },
      })

      expect(replaceClipMedia('v1', 'm-short')).toBe(false)
      expect(errorSpy).toHaveBeenCalled()
      expect(useItemsStore.getState().itemById['v1']?.mediaId).toBe('m-a')
    })

    it('replaces linked video + audio clips in ONE undo batch', () => {
      const video = makeVideoItem('v1', {
        linkedGroupId: 'grp-1',
        mediaId: 'm-a',
        durationInFrames: 60,
        sourceStart: 30,
        sourceEnd: 90,
      })
      const audio: TimelineItem = {
        id: 'a1',
        type: 'audio',
        trackId: 't-a1',
        from: 0,
        durationInFrames: 60,
        label: 'clip-a.mp4',
        mediaId: 'm-a',
        src: 'blob:a',
        sourceStart: 30,
        sourceEnd: 90,
        sourceDuration: 300,
        sourceFps: 30,
        speed: 1,
        linkedGroupId: 'grp-1',
      } as TimelineItem
      const newMedia = makeMedia('m-b', { fileName: 'new.mp4', duration: 10, fps: 30 })
      useItemsStore.getState().setItems([video, audio])
      useMediaLibraryStore.setState({
        mediaItems: [makeMedia('m-a'), newMedia],
        mediaById: { 'm-a': makeMedia('m-a'), 'm-b': newMedia },
      })

      expect(replaceClipMedia('v1', 'm-b')).toBe(true)
      expect(useItemsStore.getState().itemById['v1']?.mediaId).toBe('m-b')
      expect(useItemsStore.getState().itemById['a1']?.mediaId).toBe('m-b')
      expect(useSessionStore.getState().undoDepth).toBe(1)
    })
  })

  describe('2. Freeze frame error toast on failure', () => {
    it('notifies user instead of failing silently when playhead is outside clip', async () => {
      const warnSpy = vi.spyOn(toast, 'warning').mockImplementation(() => '1')
      useItemsStore.getState().setItems([makeVideoItem('v1', { from: 10, durationInFrames: 60 })])
      const ok = await insertFreezeFrame('v1', 5)
      expect(ok).toBe(false)
      expect(warnSpy).toHaveBeenCalled()
    })
  })

  describe('3. Trim to playhead (Q/W ripple, Shift+Q/W plain)', () => {
    it('registers Q/W ripple and Shift+Q/W plain hotkeys and checks clip/lock bounds', () => {
      expect(HOTKEYS.RIPPLE_TRIM_START).toBe('q')
      expect(HOTKEYS.RIPPLE_TRIM_END).toBe('w')
      expect(HOTKEYS.TRIM_START_TO_PLAYHEAD).toBe('shift+q')
      expect(HOTKEYS.TRIM_END_TO_PLAYHEAD).toBe('shift+w')

      const lockedTrack = makeTrack('t-locked', 'video', 0, { locked: true })
      useItemsStore.getState().setTracks([lockedTrack])
      useItemsStore.getState().setItems([makeVideoItem('v1', { trackId: 't-locked', from: 10, durationInFrames: 60 })])
      expect(resolveTrimToPlayheadTarget('v1', 30)).toBeNull()

      useItemsStore.getState().setTracks([makeTrack('t-v1', 'video', 0)])
      useItemsStore.getState().setItems([makeVideoItem('v1', { trackId: 't-v1', from: 10, durationInFrames: 60 })])
      expect(resolveTrimToPlayheadTarget('v1', 10)).toBeNull()
      expect(resolveTrimToPlayheadTarget('v1', 70)).toBeNull()
      expect(resolveTrimToPlayheadTarget('v1', 35)?.id).toBe('v1')
    })
  })

  describe('4. Go to time parsing and readout controls', () => {
    it('parses raw frames, mm:ss:ff, hh:mm:ss:ff, mm:ss.ff and clamps past end', () => {
      expect(parseGoToTimeInput('45', 30, 300)).toBe(45)
      expect(parseGoToTimeInput('00:02:15', 30, 300)).toBe(75)
      expect(parseGoToTimeInput('00:00:01:10', 30, 300)).toBe(40)
      expect(parseGoToTimeInput('00:01.15', 30, 300)).toBe(45)
      expect(parseGoToTimeInput('9999', 30, 300)).toBe(300)
      expect(parseGoToTimeInput('not-a-time', 30, 300)).toBeNull()
    })

    it('renders separate current-time trigger, total-duration format toggle, and narrow fallback', () => {
      const html = renderToStaticMarkup(<TimecodeDisplay fps={30} totalFrames={300} />)
      expect(html).toContain('data-testid="program-time"')
      expect(html).toContain('data-testid="program-time-current"')
      expect(html).toContain('data-testid="program-time-total"')
      expect(html).toContain('data-testid="program-time-mode-fallback"')
    })
  })

  describe('5. Media rename and Show in folder', () => {
    it('renames displayName while preserving fileName for relinking', async () => {
      const m = makeMedia('m1', { fileName: 'CAM_001.MP4' })
      useMediaLibraryStore.setState({ mediaItems: [m], mediaById: { m1: m } })
      const updateSpy = vi.spyOn(mediaStorage, 'updateMedia').mockResolvedValue(m)

      const ok = await renameMediaItem('m1', 'Opening Shot')
      expect(ok).toBe(true)
      expect(updateSpy).toHaveBeenCalledWith('m1', expect.objectContaining({ displayName: 'Opening Shot' }))
      const updated = useMediaLibraryStore.getState().mediaById['m1']!
      expect(updated.fileName).toBe('CAM_001.MP4')
      expect(updated.displayName).toBe('Opening Shot')
      expect(getMediaDisplayName(updated)).toBe('Opening Shot')
    })

    it('shows translated missing-file toast when showItemInFolder reports not_found', async () => {
      const errorSpy = vi.spyOn(toast, 'error').mockImplementation(() => '1')
      const prevWin = (globalThis as { window?: unknown }).window
      ;(globalThis as { window?: unknown }).window = {
        editorHost: {
          files: {
            showItemInFolder: vi.fn().mockResolvedValue({ ok: false, error: 'not_found' }),
          },
        },
      }
      try {
        const ok = await revealMediaInFolder(makeMedia('m1'))
        expect(ok).toBe(false)
        expect(errorSpy).toHaveBeenCalled()
      } finally {
        ;(globalThis as { window?: unknown }).window = prevWin
      }
    })
  })

  describe('6. Export UX: open compound clip, smoothed ETA, Show in folder', () => {
    it('targets open compound clip and includes it in exportable sequences', () => {
      useCompositionsStore.getState().setCompositions([
        {
          id: 'cc-1',
          name: 'Intro Compound',
          editorKind: 'sequence',
          items: [],
          tracks: [makeTrack('t-cc', 'video', 0)],
          transitions: [],
          keyframes: [],
          fps: 30,
          width: 1920,
          height: 1080,
          durationInFrames: 90,
        },
      ])
      useCompositionNavigationStore.getState().enterComposition('cc-1', 'Intro Compound')
      expect(getActiveExportSequenceId()).toBe('cc-1')
      expect(
        listExportableSequences().some((s) => s.id === 'cc-1' && s.name === 'Intro Compound'),
      ).toBe(true)
    })

    it('computes smoothed ETA only after 3s of active rendering and hides during finalizing', () => {
      const state = createEtaSmootherState()
      expect(
        updateSmoothedEta(state, {
          status: 'preparing',
          elapsedSeconds: 5,
          renderedFrames: 0,
          totalFrames: 100,
          progress: 0,
        }),
      ).toBeNull()
      expect(
        updateSmoothedEta(state, {
          status: 'rendering',
          elapsedSeconds: 2,
          renderedFrames: 20,
          totalFrames: 100,
          progress: 20,
        }),
      ).toBeNull()
      const eta1 = updateSmoothedEta(state, {
        status: 'rendering',
        elapsedSeconds: 4,
        renderedFrames: 40,
        totalFrames: 100,
        progress: 40,
      })
      expect(eta1).toBe(6)
      expect(
        updateSmoothedEta(state, {
          status: 'finalizing',
          elapsedSeconds: 10,
          renderedFrames: 100,
          totalFrames: 100,
          progress: 99,
        }),
      ).toBeNull()
    })

    it('renders Show in folder primary button when savedPath and host bridge are present', () => {
      const prevWin = (globalThis as { window?: unknown }).window
      ;(globalThis as { window?: unknown }).window = {
        editorHost: {
          files: { showItemInFolder: vi.fn().mockResolvedValue({ ok: true }) },
        },
      }
      try {
        const html = renderToStaticMarkup(
          <ExportCompleteView
            mode="video"
            previewUrl={null}
            isVideoResult
            fileSize={2048}
            savedTo="out.mp4"
            savedPath="/exports/out.mp4"
            elapsedSeconds={5}
            onClose={() => {}}
            onDownload={() => {}}
          />,
        )
        expect(html).toContain('data-testid="export-show-in-folder"')
      } finally {
        ;(globalThis as { window?: unknown }).window = prevWin
      }
    })
  })

  describe('7. Feedback, transition clamp, speed graph label, compact height & playhead clamp', () => {
    it('clamps transition duration when handles are shorter than default', () => {
      const left = makeVideoItem('c1', {
        from: 0,
        durationInFrames: 60,
        sourceStart: 0,
        sourceEnd: 60,
        sourceDuration: 66,
      })
      const right = makeVideoItem('c2', {
        from: 60,
        durationInFrames: 60,
        sourceStart: 6,
        sourceEnd: 66,
        sourceDuration: 120,
      })
      const target = resolveTransitionTargetForEdge({
        itemId: 'c1',
        edge: 'right',
        items: [left, right],
        transitions: [],
        allowDurationClamp: true,
        timelineFps: 30,
      })
      expect(target?.canApply).toBe(true)
      expect(target?.suggestedDurationInFrames).toBeLessThan(30)
      expect(target?.suggestedDurationInFrames).toBeGreaterThanOrEqual(1)
    })

    it('shrinks speed panel below 130px on compact timeline panes', () => {
      const tight = computeSpeedPanelHeight(220)
      expect(tight.panelHeight).toBeLessThan(130)
      const roomy = computeSpeedPanelHeight(600)
      expect(roomy.panelHeight).toBeGreaterThanOrEqual(130)
    })

    it('renders Source frames label and tooltip in SpeedCurveGraph without overlapping key 0', () => {
      const html = renderToStaticMarkup(
        <SpeedCurveGraph
          curve={{ keys: [{ frame: 0, speed: 1 }, { frame: 60, speed: 2 }] }}
          duration={60}
          clipFrom={0}
          playhead={30}
          fps={30}
          pixelsPerSecond={100}
          scrollLeft={0}
          viewportWidth={600}
          sourceFramesByKey={[0, 90]}
          sourceFrameAtPlayhead={45}
          plotHeight={100}
          draggingIndex={null}
          onKeyPointerDown={() => {}}
          label="Speed curve"
          sourceFramesLabel="Source frames"
          sourceFramesTooltip="Source frame at each speed key"
        />,
      )
      expect(html).toContain('data-testid="speed-graph-source-label"')
      expect(html).toContain('Source frames')
      const match = html.match(/data-testid="speed-key-source-0"[^>]*x="([0-9.]+)"/)
      expect(match).not.toBeNull()
      expect(Number(match![1])).toBeGreaterThan(60)
    })

    it('maps parent playhead frame when entering a normal sequence with speed and sourceStart', () => {
      const comp = {
        id: 'seq-1',
        name: 'Sequence 1',
        editorKind: 'sequence' as const,
        items: [],
        tracks: [makeTrack('t-s1', 'video', 0)],
        transitions: [],
        keyframes: [],
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 200,
      }
      useCompositionsStore.getState().setCompositions([comp])
      useItemsStore.getState().setItems([
        {
          id: 'wrap-1',
          type: 'composition',
          trackId: 't-v1',
          from: 10,
          durationInFrames: 50,
          label: 'Sequence 1',
          compositionId: 'seq-1',
          compositionWidth: 1920,
          compositionHeight: 1080,
          sourceStart: 20,
          speed: 2,
          sourceFps: 30,
        } as TimelineItem,
      ])
      usePlaybackStore.getState().setCurrentFrame(25) // 15 frames into wrapper -> 20 + 15*2 = 50
      useCompositionNavigationStore.getState().enterComposition('seq-1', 'Sequence 1', 'wrap-1')
      expect(usePlaybackStore.getState().currentFrame).toBe(50)
    })

    it('clamps playhead to last frame when committed edit shortens timeline, but ignores empty or already-past', () => {
      useItemsStore.getState().setItems([makeVideoItem('v1', { from: 0, durationInFrames: 120 })])
      usePlaybackStore.getState().setCurrentFrame(100)
      const baseline = capturePlayheadShorteningBaseline()

      useItemsStore.getState().setItems([makeVideoItem('v1', { from: 0, durationInFrames: 80 })])
      clampPlayheadAfterShortening(baseline)
      expect(usePlaybackStore.getState().currentFrame).toBe(79)

      usePlaybackStore.getState().setCurrentFrame(50)
      const b2 = capturePlayheadShorteningBaseline()
      useItemsStore.getState().setItems([])
      clampPlayheadAfterShortening(b2)
      expect(usePlaybackStore.getState().currentFrame).toBe(50)

      useItemsStore.getState().setItems([makeVideoItem('v1', { from: 0, durationInFrames: 100 })])
      usePlaybackStore.getState().setCurrentFrame(150)
      const b3 = capturePlayheadShorteningBaseline()
      useItemsStore.getState().setItems([makeVideoItem('v1', { from: 0, durationInFrames: 60 })])
      clampPlayheadAfterShortening(b3)
      expect(usePlaybackStore.getState().currentFrame).toBe(150)
    })
  })

  describe('8. Track rows auto-fit and sticky manual override', () => {
    it('auto-fits 15 tracks per pane without dirtying project and keeps manual equal-to-default override', () => {
      loadTrackHeightOverrides('proj-autofit')
      const tracks = [
        ...Array.from({ length: 10 }, (_, i) => makeTrack(`v-${i}`, 'video', i)),
        ...Array.from({ length: 5 }, (_, i) => makeTrack(`a-${i}`, 'audio', 10 + i)),
      ]
      setAutoFitPaneHeights(260, 150)
      useItemsStore.getState().setTracks(tracks)

      expect(useTimelineSettingsStore.getState().isDirty).toBe(false)
      const resolved = useItemsStore.getState().tracks
      expect(resolved.find((t) => t.id === 'v-0')?.height).toBe(26)
      expect(resolved.find((t) => t.id === 'a-0')?.height).toBe(30)

      setTrackHeightOverride('v-0', 44)
      expect(resolveTrackHeight('v-0', { kind: 'video', sectionTrackCount: 10 })).toBe(44)
    })
  })

  describe('9. Keyframe lanes zoom in Edit', () => {
    it('wires onFrameViewportChange in buildDopesheetEditorProps for edit surface and zooms useZoomStore', () => {
      const onViewport = vi.fn()
      const props = buildDopesheetEditorProps({
        surface: 'edit',
        owner: { kind: 'clip', id: 'v1', from: 10, durationInFrames: 90, clip: makeVideoItem('v1') } as never,
        containerWidth: 800,
        resolvedContentHeight: 240,
        maxItemEndFrame: 300,
        canvas: { width: 1920, height: 1080, fps: 30 },
        currentFrame: 20,
        relativeFrame: 10,
        effectiveEditorMode: 'dopesheet',
        effectiveSelectedProperty: null,
        keyframesByProperty: {},
        selectedItemKeyframes: null,
        propertyValues: {},
        selectedKeyframeIds: new Set(),
        selectedEditorKeyframes: [],
        selectedEditorEasing: undefined,
        easingOptions: [],
        trimmedKeyframeCount: 0,
        transitionBlockedRanges: [],
        proceduralPreview: undefined,
        canBakeProceduralMotion: false,
        propertyLinkSourceLabels: {},
        handlePropertyLinkPointerDown: vi.fn(),
        handleRemovePropertyLink: vi.fn(),
        handleSetPropertyExpression: vi.fn(),
        handleRemovePropertyExpression: vi.fn(),
        hiddenVectorPropertyRows: undefined,
        compoundPropertyRows: undefined,
        compoundSecondaryProperties: undefined,
        dimensionSeparationByProperty: undefined,
        classicAxisConstraints: undefined,
        activeVectorRow: null,
        vectorGraphMode: 'value',
        setVectorGraphMode: vi.fn(),
        vectorSpeedGraphContent: undefined,
        editTextMotionBands: undefined,
        handleTextMotionDurationDragStart: vi.fn(),
        handleTextMotionDurationCommit: vi.fn(),
        handleTextMotionDurationCancel: vi.fn(),
        handleTextMotionOffsetDragStart: vi.fn(),
        handleTextMotionOffsetCommit: vi.fn(),
        handleTextMotionOffsetCancel: vi.fn(),
        handleTextMotionBandClick: vi.fn(),
        editTimelineFps: 30,
        editTimelineFrameViewport: { startFrame: 0, endFrame: 90 },
        handleEditTimelineFrameViewportChange: onViewport,
        editTimelineGlobalFrameToPixels: vi.fn(),
        editTimelineScrollLeft: 0,
        editTimelinePixelsPerSecond: 100,
        editTimelineViewportWidth: 800,
        getEditTimelineLivePixelsPerSecond: () => 100,
        handleEditTimelineEdgeScroll: vi.fn(),
        timelineScrollContainerRef: undefined,
        handleTrimAnimation: vi.fn(),
        handleKeyframeMove: vi.fn(),
        handleKeyframesMove: vi.fn(),
        handleBezierHandleMove: vi.fn(),
        handleSegmentEasingChange: vi.fn(),
        handleSelectionChange: vi.fn(),
        handlePropertyChange: vi.fn(),
        setSelectedProperty: vi.fn(),
        handleScrub: vi.fn(),
        handleSkim: vi.fn(),
        handleScrubStart: vi.fn(),
        handleScrubEnd: vi.fn(),
        handleDragStart: vi.fn(),
        handleDragEnd: vi.fn(),
        handleDragCancel: vi.fn(),
        handleAddKeyframe: vi.fn(),
        handleDuplicateKeyframes: vi.fn(),
        handlePropertyValueCommit: vi.fn(),
        handlePropertyValuePreview: vi.fn(),
        handleResetPropertiesToDefault: vi.fn(),
        handleRemoveKeyframes: vi.fn(),
        handleCopyKeyframes: vi.fn(),
        handleCutKeyframes: vi.fn(),
        handlePasteKeyframes: vi.fn(),
        handleSelectedKeyframeEasingChange: vi.fn(),
        handleNavigateToKeyframe: vi.fn(),
        keyframeClipboard: null,
        isKeyframeClipboardCut: false,
        setBakeDialogOpen: vi.fn(),
        splitView: false,
        initialVisibleGroupIds: undefined,
        propertyColumnWidth: 220,
        isPointerWithinEditor: false,
        isFocusWithinEditor: false,
        hotkeys: {
          EDIT_KEYFRAME_ADD: 'k',
          KEYFRAME_PREVIOUS: 'alt+bracketleft',
          KEYFRAME_NEXT: 'alt+bracketright',
          KEYFRAME_TOGGLE_AUTO: 'a',
          KEYFRAME_FIT: 'f',
        },
      })
      expect(props.onFrameViewportChange).toBe(onViewport)
      useZoomStore.getState().setZoomLevelSynchronized(2.5)
      expect(useZoomStore.getState().pixelsPerSecond).toBe(250)
    })
  })

  describe('10. Ctrl+Z when last edit is elsewhere', () => {
    it('detects newest edit across timelines (skipping deleted comps), shows notice, and openAndUndoTarget switches & undoes', async () => {
      const infoSpy = vi.spyOn(toast, 'info').mockImplementation(() => '1')
      const comp = {
        id: 'comp-nested',
        name: 'Nested Comp',
        editorKind: 'sequence' as const,
        items: [],
        tracks: [makeTrack('t-c1', 'video', 0)],
        transitions: [],
        keyframes: [],
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 90,
      }
      useCompositionsStore.getState().setCompositions([comp])

      useCompositionNavigationStore.getState().enterComposition('comp-nested', 'Nested Comp')
      useSessionStore.getState().recordUiHistory({ type: 'MOVE_ITEM' }, () => {}, {
        undo: () => {},
        redo: () => {},
      })
      expect(useSessionStore.getState().undoDepth).toBe(1)

      useCompositionNavigationStore.getState().exitComposition()
      expect(useSessionStore.getState().undoDepth).toBe(0)

      await useSessionStore.getState().undo()
      expect(infoSpy).not.toHaveBeenCalled()

      await undoFromUi()
      expect(infoSpy).toHaveBeenCalledTimes(1)

      expect(findLatestUndoElsewhere(useSessionStore.getState(), {})).toBeNull()

      await openAndUndoTarget('comp-nested')
      expect(useCompositionNavigationStore.getState().activeCompositionId).toBe('comp-nested')
      expect(useSessionStore.getState().undoDepth).toBe(0)
    })
  })

  describe('11. Synchronized zoom on open/switch', () => {
    it('hydrates project zoom and switches compositions without entering isZoomInteracting', async () => {
      // Simulate an in-flight interactive zoom before opening/hydrating a project
      useZoomStore.getState().setZoomLevel(1)
      expect(useZoomStore.getState().isZoomInteracting).toBe(true)

      const comp = {
        id: 'comp-zoom-sync',
        name: 'Zoom Sync Comp',
        editorKind: 'sequence' as const,
        items: [],
        tracks: [makeTrack('t-z1', 'video', 0)],
        transitions: [],
        keyframes: [],
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 90,
      }
      await hydrateTimelineStoresFromProject({
        schemaVersion: '2.1',
        id: 'proj-zoom-sync',
        name: 'Zoom Sync',
        description: '',
        createdAt: 1,
        updatedAt: 1,
        duration: 5,
        metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
        timeline: { tracks: [makeTrack('v1', 'video', 0)], items: [], compositions: [comp], zoomLevel: 1.5 },
      })
      expect(useZoomStore.getState().isZoomInteracting).toBe(false)
      expect(useZoomStore.getState().contentPixelsPerSecond).toBe(150)

      useCompositionNavigationStore.getState().switchToSequence('comp-zoom-sync')
      expect(useZoomStore.getState().isZoomInteracting).toBe(false)
      expect(useZoomStore.getState().contentPixelsPerSecond).toBe(100)

      useCompositionNavigationStore.getState().switchToSequence(null)
      expect(useZoomStore.getState().isZoomInteracting).toBe(false)
      expect(useZoomStore.getState().contentPixelsPerSecond).toBe(150)
    })

    it('requests a visibility refresh only when zoom settles back at the same bridged scale with changed visibility', () => {
      const viewport = { scrollLeft: 0, scrollTop: 0, viewportWidth: 890, viewportHeight: 200 }
      const hidden = { isVisible: false, visibleStartRatio: 0, visibleEndRatio: 1 }
      const visible = { isVisible: true, visibleStartRatio: 0, visibleEndRatio: 1 }

      // Same-scale settle while clip became visible -> MUST refresh
      expect(
        needsClipVisibilityRefreshAfterZoomSettle({
          previousIsZoomInteracting: true,
          isZoomInteracting: false,
          contentPixelsPerSecond: 100,
          geometryPixelsPerSecond: 100,
          viewport,
          clipLeftPx: 0,
          clipWidthPx: 300,
          committed: hidden,
        }),
      ).toBe(true)

      // Zoom start (false -> true) -> NO refresh (0 fan-out)
      expect(
        needsClipVisibilityRefreshAfterZoomSettle({
          previousIsZoomInteracting: false,
          isZoomInteracting: true,
          contentPixelsPerSecond: 100,
          geometryPixelsPerSecond: 100,
          viewport,
          clipLeftPx: 0,
          clipWidthPx: 300,
          committed: hidden,
        }),
      ).toBe(false)

      // Different scale settle -> NO refresh (provider's startTransition drives it)
      expect(
        needsClipVisibilityRefreshAfterZoomSettle({
          previousIsZoomInteracting: true,
          isZoomInteracting: false,
          contentPixelsPerSecond: 150,
          geometryPixelsPerSecond: 100,
          viewport,
          clipLeftPx: 0,
          clipWidthPx: 300,
          committed: hidden,
        }),
      ).toBe(false)

      // Same-scale settle with unchanged visibility -> NO refresh
      expect(
        needsClipVisibilityRefreshAfterZoomSettle({
          previousIsZoomInteracting: true,
          isZoomInteracting: false,
          contentPixelsPerSecond: 100,
          geometryPixelsPerSecond: 100,
          viewport,
          clipLeftPx: 0,
          clipWidthPx: 300,
          committed: visible,
        }),
      ).toBe(false)
    })
  })
})
