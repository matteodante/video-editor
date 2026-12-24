import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { EditorCommand, HostBridge } from '@editor/host-bridge'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator, localeTree } from '@/i18n/test-locale-trees'
import type { ShapeItem, TimelineItem, TextItem, VideoItem } from '@/types/timeline'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import {
  SecondMonitorTransmitView,
  useWorkspacesStore,
  WorkspaceManagerBar,
} from '@/features/workspaces'
import { useColorMatchReferenceStore } from '@/features/effects/stores/color-match-reference-store'
import { computeShotColorMatchWithHost } from '@/features/effects/utils/native-shot-color-match'
import { OfxEffectsHost } from '@/features/effects/components/ofx-effects-host'
import { createPreviewTransportController } from '@/features/preview/components/video-preview'
import { TextStyleSection } from './properties-sidebar/clip-panel/text-section'
import { ShapeModifiersSection } from './properties-sidebar/clip-panel/shape-modifiers-section'
import { AutoOrientSection } from './properties-sidebar/clip-panel/auto-orient-section'
import { Scene3DSection } from './properties-sidebar/clip-panel/scene3d-section'
import { ParticlesSection } from './properties-sidebar/clip-panel/particles-section'
import { VfxTrackingWarpSection } from './properties-sidebar/clip-panel/vfx-tracking-warp-section'
import { RotoKeyerSection } from './properties-sidebar/clip-panel/roto-keyer-section'
import { dispatchItemFieldPatch } from './properties-sidebar/clip-panel/item-patch'
import { useScene3DViewportStore } from '@/features/editor/deps/preview'
import {
  TimelineTransactionActiveError,
  settleTimelineSnapshot,
  useCompositionNavigationStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { toast } from 'sonner'
import { runProjectSave } from './editor'
import { resolveMixedPositionValue } from './properties-sidebar/clip-panel/layout-section'
import { resolvePausedFrame } from '@/features/preview/hooks/use-throttled-frame'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = localeTranslator('en')
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

const CANVAS = { width: 1920, height: 1080, fps: 30 }

const SAMPLE_TEXT_ITEM: TextItem = {
  id: 'text-1',
  type: 'text',
  trackId: 'track-1',
  from: 0,
  durationInFrames: 90,
  label: 'Title Text',
  text: 'Hello World',
  color: '#ffffff',
  fontSize: 64,
}

const SAMPLE_SHAPE_ITEM: ShapeItem = {
  id: 'shape-1',
  type: 'shape',
  trackId: 'track-1',
  from: 0,
  durationInFrames: 90,
  label: 'Rect Shape',
  shapeType: 'rectangle',
  fillColor: '#3b82f6',
}

const SAMPLE_VIDEO_ITEM: VideoItem = {
  id: 'video-1',
  type: 'video',
  trackId: 'track-1',
  from: 0,
  durationInFrames: 120,
  label: 'Clip 1',
  mediaId: 'media-1',
  src: '',
  effects: [
    {
      id: 'fx-chroma',
      enabled: true,
      effect: {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-chroma-key',
        params: {
          viewMode: 'final',
          screenSoftness: 0.2,
          clipBlack: 0,
          clipWhite: 1,
          spillSuppression: 0.5,
          edgeChoke: 0,
        },
      },
    },
    {
      id: 'fx-luma',
      enabled: true,
      effect: {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-luma-key',
        params: {
          thresholdLow: 0.1,
          thresholdHigh: 0.5,
          softness: 0.1,
          invert: false,
          viewMode: 'final',
        },
      },
    },
    {
      id: 'fx-ofx',
      enabled: true,
      effect: {
        type: 'gpu-effect',
        gpuEffectType: 'ofx.org.editor.gain',
        params: { gain: 1.5 },
      },
    },
  ],
}

afterEach(() => {
  usePlaybackStore.getState().pause()
  usePlaybackStore.getState().setCurrentFrame(0)
  usePreviewBridgeStore.setState({ captureFrameImageData: null })
  useColorMatchReferenceStore.getState().clearReferenceFrame('proj-a')
  if (typeof window !== 'undefined') {
    delete (window as { editorHost?: HostBridge }).editorHost
  }
})

describe('UX-02: single text selection reaches TextAnimatorPanel', () => {
  it('renders Text Animators and Text on Path inside TextStyleSection for a single text item', () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <TextStyleSection items={[SAMPLE_TEXT_ITEM]} canvas={CANVAS} />
      </TooltipProvider>,
    )
    expect(html).toContain('data-testid="single-text-animator-section"')
    expect(html).toContain('Text Animators')
    expect(html).toContain('Text on Path')
  })
})

describe('UX-01 / ARCH-01: mounted 2.1.0 inspector sections render cleanly', () => {
  it('mounts ShapeModifiersSection, Scene3DSection, ParticlesSection, VfxTrackingWarpSection, RotoKeyerSection, and OfxEffectsHost', () => {
    const shapesHtml = renderToStaticMarkup(<ShapeModifiersSection items={[SAMPLE_SHAPE_ITEM]} />)
    expect(shapesHtml).toContain('data-testid="clip-shape-modifiers-section"')
    const orientHtml = renderToStaticMarkup(
      <AutoOrientSection item={{ ...SAMPLE_SHAPE_ITEM, autoOrient: 'towardsCamera' } as TimelineItem} />,
    )
    expect(orientHtml).toContain('Auto-Orient')
    expect(orientHtml).toContain('data-testid="clip-auto-orient-select"')

    const videoShapeClosedHtml = renderToStaticMarkup(
      <ShapeModifiersSection items={[SAMPLE_VIDEO_ITEM]} />,
    )
    expect(videoShapeClosedHtml).toContain('data-state="closed"')

    const scene3dHtml = renderToStaticMarkup(<Scene3DSection items={[SAMPLE_VIDEO_ITEM]} />)
    expect(scene3dHtml).toContain('3D')

    const particlesHtml = renderToStaticMarkup(<ParticlesSection items={[SAMPLE_VIDEO_ITEM]} />)
    expect(particlesHtml).toContain('Particles')

    const vfxHtml = renderToStaticMarkup(
      <VfxTrackingWarpSection items={[SAMPLE_VIDEO_ITEM]} canvas={CANVAS} />,
    )
    expect(vfxHtml).toContain('Tracker')

    const rotoHtml = renderToStaticMarkup(<RotoKeyerSection items={[SAMPLE_VIDEO_ITEM]} />)
    expect(rotoHtml).toContain('data-testid="chroma-key-matte-controls"')
    expect(rotoHtml).toContain('data-testid="keyer-view-selector"')
    expect(rotoHtml).toContain('data-testid="luma-key-panel"')

    const ofxHtml = renderToStaticMarkup(
      <OfxEffectsHost
        itemId={SAMPLE_VIDEO_ITEM.id}
        effects={SAMPLE_VIDEO_ITEM.effects ?? []}
        onParamChange={vi.fn()}
        onToggleEnabled={vi.fn()}
      />,
    )
    expect(ofxHtml).toContain('data-testid="ofx-effects-host"')
    expect(ofxHtml).toContain('org.editor.gain')
  })
})

describe('UX-07: dockable workspaces sync and menu truthfulness', () => {
  it('syncs editor store on hydrateFromStorage and removes non-functional drag zones from WorkspaceManagerBar', () => {
    useWorkspacesStore.getState().selectWorkspace('color')
    // Drift editor store intentionally, then hydrateFromStorage must reconcile it.
    useEditorStore.getState().setLeftSidebarOpen(true)
    useEditorStore.getState().setColorScopesOpen(false)
    useWorkspacesStore.getState().hydrateFromStorage()
    expect(useEditorStore.getState().workspace).toBe('color')
    expect(useEditorStore.getState().leftSidebarOpen).toBe(false)
    expect(useEditorStore.getState().colorScopesOpen).toBe(true)

    useWorkspacesStore.getState().selectWorkspace('edit')
    useWorkspacesStore.getState().togglePanel('timeline')
    expect(useWorkspacesStore.getState().getActiveLayout().hiddenPanels).toContain('timeline')
    useWorkspacesStore.getState().togglePanel('timeline')
    expect(useWorkspacesStore.getState().getActiveLayout().hiddenPanels).not.toContain('timeline')

    const html = renderToStaticMarkup(<WorkspaceManagerBar />)
    expect(html).not.toContain('workspace-dock-zones')
  })
})

describe('UX-08: Shot Color Match project-scoped reference store & native bridge', () => {
  it('preserves captured reference frame per project and prefers HostBridge native solver', async () => {
    const refData = new Uint8ClampedArray([100, 120, 140, 255, 80, 90, 100, 255])
    const srcData = new Uint8ClampedArray([50, 60, 70, 255, 40, 45, 50, 255])
    useColorMatchReferenceStore.getState().setReferenceFrame('proj-a', {
      data: refData,
      width: 2,
      height: 1,
    })
    expect(useColorMatchReferenceStore.getState().getReferenceFrame('proj-a')?.width).toBe(2)

    usePreviewBridgeStore.setState({
      captureFrameImageData: async () =>
        ({ data: srcData, width: 2, height: 1 }) as unknown as ImageData,
    })

    const nativeSpy = vi.fn().mockResolvedValue({
      slopeR: 1.25,
      slopeG: 1.15,
      slopeB: 1.05,
      offsetR: 0.02,
      offsetG: 0.01,
      offsetB: -0.01,
      powerR: 1.0,
      powerG: 1.0,
      powerB: 1.0,
      saturation: 1.1,
      lift: [0, 0, 0],
      gamma: [1, 1, 1],
      gain: [1, 1, 1],
      sourceLumaMean: 0.25,
      referenceLumaMean: 0.5,
      sampleCount: 2,
    })
    if (typeof window !== 'undefined') {
      ;(window as { editorHost?: Partial<HostBridge> }).editorHost = {
        color: {
          builtinConfigs: async () => [],
          describeConfig: async () => ({
            config: '',
            workingSpaces: [],
            displays: [],
            pq: false,
            hlg: false,
          }),
          computeShotColorMatch: nativeSpy,
        },
      }
    }

    const res = await computeShotColorMatchWithHost(
      '',
      useColorMatchReferenceStore.getState().getReferenceFrame('proj-a'),
    )
    expect(res).not.toBeNull()
    if (typeof window !== 'undefined') {
      expect(nativeSpy).toHaveBeenCalledTimes(1)
      expect(res?.slopeR).toBe(1.25)
    } else {
      expect(res?.sampleCount).toBe(2)
    }
  })
})

describe('GPU-06: SecondMonitorTransmitView', () => {
  it('renders cleanly when HostBridge is absent', () => {
    const html = renderToStaticMarkup(<SecondMonitorTransmitView />)
    expect(html).toContain('Waiting for video stream')
  })
})

describe('DATA-43: native playback re-anchors on explicit seek epoch while playing', () => {
  it('calls playback.play on external setCurrentFrame during active playback but ignores syncInternalFrame', () => {
    const play = vi.fn()
    const stop = vi.fn()
    const seek = vi.fn()
    const controller = createPreviewTransportController({
      playback: { play, stop, seek },
      streamRate: { num: 30, den: 1 },
      totalFramesRef: { current: 300 },
      effectiveFpsRef: { current: 30 },
      setPlayingSync: vi.fn(),
    })

    usePlaybackStore.getState().setCurrentFrame(10)
    usePlaybackStore.getState().play()
    const dispose = controller.init()
    expect(play).toHaveBeenCalledTimes(1)
    expect(play).toHaveBeenLastCalledWith(10, { end: 300 })

    // Internal presented-frame sync must NOT re-anchor playback.
    controller.syncInternalFrame(11)
    expect(play).toHaveBeenCalledTimes(1)

    // External seek (e.g. clicking a word in Transcript Editor) MUST re-anchor playback.
    usePlaybackStore.getState().setCurrentFrame(120)
    expect(play).toHaveBeenCalledTimes(2)
    expect(play).toHaveBeenLastCalledWith(120, { end: 300 })

    dispose()
  })
})

describe('i18n 10-locale completeness for new toolbar keys', () => {
  it('defines non-empty translations across all 10 supported locales for all PR-F2 wired keys', () => {
    const requiredKeys = [
      'toolbar.userGuide',
      'interchange.modes.export',
      'interchange.modes.import',
      'puppet.title',
      'multicam.syncDialog.needTwoAngles',
      'shapes.modifiers.title',
      'particles.title',
      'scene3d.inspector.layerTitle',
      'scene3d.inspector.cameraTitle',
      'scene3dLights.light.title',
      'tracker.title',
      'cameraTracker.title',
      'plugins.manager.title',
      'wasmAe.installDialog.title',
      'wasmAe.aeImportDialog.title',
      'effects.section.title',
      'timeline.keyframeEditor.legend.colorsHeading',
      'shapes.autoOrient.title',
      'shapes.autoOrient.off',
      'shapes.autoOrient.alongPath',
      'export.settings.categoryAll',
      'export.settings.categoryWeb',
      'export.settings.categoryMaster',
      'export.settings.categoryAlpha',
      'export.settings.categorySequence',
      'editor.autoSave.finishCurrentEdit',
      'editor.autoSave.timelineOutOfSync',
    ] as const

    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const tree = localeTree(lang) as Record<string, unknown>
      const t = localeTranslator(lang)
      for (const key of requiredKeys) {
        let cur: unknown = tree
        for (const part of key.split('.')) {
          cur =
            cur && typeof cur === 'object' && part in (cur as Record<string, unknown>)
              ? (cur as Record<string, unknown>)[part]
              : undefined
        }
        expect(
          typeof cur === 'string' && cur.trim().length > 0,
          `${lang}: ${key} must be a non-empty translation`,
        ).toBe(true)
        const translated = t(key)
        expect(translated, `${lang}: ${key} must not fall back to raw dot-path`).not.toBe(key)
      }
    }
  })
})

describe('patchItems item helper (item-patch.ts)', () => {
  it('dispatches patchItems commands scoped to root or active composition', async () => {
    const prevDoc = useSessionStore.getState().lastCommittedDoc
    const prevCompId = useCompositionNavigationStore.getState().activeCompositionId
    const dispatched: EditorCommand[] = []
    const dispatchSpy = vi
      .spyOn(useSessionStore.getState(), 'dispatchCommand')
      .mockImplementation(async (cmd) => {
        dispatched.push(cmd)
        return null
      })
    try {
      useSessionStore.setState({
        lastCommittedDoc: {
          metadata: { width: 1920, height: 1080, fps: 30 },
          timeline: {
            tracks: [{ id: 'track-1', name: 'V1', kind: 'video', order: 0 }],
            items: [
              {
                id: 'shape-1',
                type: 'shape',
                trackId: 'track-1',
                from: 0,
                durationInFrames: 90,
                shapeType: 'rectangle',
                fillColor: '#3b82f6',
              },
            ],
            compositions: [
              {
                id: 'comp-sub',
                name: 'Sub',
                tracks: [],
                items: [
                  {
                    id: 'sub-item-1',
                    type: 'shape',
                    trackId: 'sub-t1',
                    from: 10,
                    durationInFrames: 45,
                    shapeType: 'ellipse',
                  },
                ],
              },
            ],
          },
        } as unknown as NonNullable<typeof prevDoc>,
      })

      useCompositionNavigationStore.setState({ activeCompositionId: null })
      await dispatchItemFieldPatch(
        'shape-1',
        { autoOrient: 'alongPath' },
        { type: 'SET_AUTO_ORIENT' },
        SAMPLE_SHAPE_ITEM,
      )

      useCompositionNavigationStore.setState({ activeCompositionId: 'comp-sub' })
      await dispatchItemFieldPatch(
        'sub-item-1',
        { autoOrient: 'towardsCamera' },
        { type: 'SET_AUTO_ORIENT' },
      )

      expect(dispatched).toHaveLength(2)
      const rootCmd = dispatched[0] as Extract<EditorCommand, { op: 'patchItems' }>
      expect(rootCmd.op).toBe('patchItems')
      expect(rootCmd.composition_id).toBeUndefined()
      expect(rootCmd.repair_transitions).toBe(false)
      expect(JSON.parse(rootCmd.patches_json)).toEqual([
        { id: 'shape-1', autoOrient: 'alongPath' },
      ])

      const compCmd = dispatched[1] as Extract<EditorCommand, { op: 'patchItems' }>
      expect(compCmd.op).toBe('patchItems')
      expect(compCmd.composition_id).toBe('comp-sub')
      expect(compCmd.repair_transitions).toBe(false)
      expect(JSON.parse(compCmd.patches_json)).toEqual([
        { id: 'sub-item-1', autoOrient: 'towardsCamera' },
      ])
    } finally {
      dispatchSpy.mockRestore()
      useCompositionNavigationStore.setState({ activeCompositionId: prevCompId })
      useSessionStore.setState({ lastCommittedDoc: prevDoc })
    }
  })

  it('keeps Scene3D viewport store snapshot referentially stable for missing item ids', () => {
    const state = useScene3DViewportStore.getState()
    const first = state.layerTransformsByItemId['unregistered-clip']
    const second = state.layerTransformsByItemId['unregistered-clip']
    expect(Object.is(first, second)).toBe(true)
  })

  it('uses Rust-evaluated local X/Y in resolveMixedPositionValue and respects scrub opt-out in resolvePausedFrame', () => {
    const evaluatedById = new Map([
      [
        SAMPLE_SHAPE_ITEM.id,
        {
          world: {
            x: 777,
            y: -222,
            width: 400,
            height: 300,
            anchorX: 200,
            anchorY: 150,
            rotation: 12,
            opacity: 1,
            cornerRadius: 0,
          },
          local: {
            x: 321,
            y: -145,
            width: 400,
            height: 300,
            anchorX: 200,
            anchorY: 150,
            rotation: 12,
            opacity: 1,
            cornerRadius: 0,
          },
          properties: {},
        },
      ],
    ])

    expect(
      resolveMixedPositionValue({
        axis: 'x',
        itemIds: [SAMPLE_SHAPE_ITEM.id],
        canvas: CANVAS,
        currentFrame: 15,
        itemsById: { [SAMPLE_SHAPE_ITEM.id]: SAMPLE_SHAPE_ITEM },
        keyframesByItemId: {},
        sessionEvaluatedById: evaluatedById,
      }),
    ).toBe(321)

    expect(
      resolveMixedPositionValue({
        axis: 'y',
        itemIds: [SAMPLE_SHAPE_ITEM.id],
        canvas: CANVAS,
        currentFrame: 15,
        itemsById: { [SAMPLE_SHAPE_ITEM.id]: SAMPLE_SHAPE_ITEM },
        keyframesByItemId: {},
        sessionEvaluatedById: evaluatedById,
      }),
    ).toBe(-145)

    expect(
      resolvePausedFrame(
        { currentFrame: 10, previewFrame: 24, currentFrameEpoch: 1, previewFrameEpoch: 2 },
        true,
      ),
    ).toBe(24)
    expect(
      resolvePausedFrame(
        { currentFrame: 10, previewFrame: 24, currentFrameEpoch: 1, previewFrameEpoch: 2 },
        false,
      ),
    ).toBe(10)
  })

  it('defers autosave silently while a transaction is active and shows localized message on manual save', async () => {
    const errorToast = vi.spyOn(toast, 'error').mockImplementation(() => '' as never)
    useSessionStore.getState().resetSession()
    const tx = useSessionStore.getState().openTransaction('test-save-guard')
    try {
      await expect(
        runProjectSave('proj-1', { fromAutoSave: true }, () => settleTimelineSnapshot()),
      ).rejects.toBeInstanceOf(TimelineTransactionActiveError)
      expect(errorToast).not.toHaveBeenCalled()

      await expect(
        runProjectSave('proj-1', undefined, () => settleTimelineSnapshot()),
      ).rejects.toBeInstanceOf(TimelineTransactionActiveError)
      expect(errorToast).toHaveBeenCalledTimes(1)
      expect(errorToast).toHaveBeenCalledWith(expect.not.stringMatching(/^editor\.editor\.projectSaveFailed$/))
    } finally {
      tx.rollback()
      errorToast.mockRestore()
    }
  })
})
