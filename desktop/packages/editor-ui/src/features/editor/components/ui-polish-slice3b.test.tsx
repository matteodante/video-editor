import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { PROJECT_TEMPLATES } from '@/features/projects/utils/validation'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useGradeClipboardStore } from '@/shared/state/grade-clipboard'
import { installTestSessionBridge, makeTimelineTrack, makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { copyGradeWithFeedback, pasteGradeWithFeedback } from '@/features/timeline/utils/grade-clipboard-ops'
import { usePuppetWarpStore } from '@/features/preview/components/puppet/puppet-store'
import { useCornerPinStore } from '@/features/preview/stores/corner-pin-store'
import { usePowerWindowEditorStore } from '@/features/preview/stores/power-window-editor-store'
import { useSpatialEffectEditorStore } from '@/features/preview/stores/spatial-effect-editor-store'
import { useWorkspacesStore } from '@/features/workspaces'
import {
  buildExportPresetChoices,
  resolveSmartDefaultExport,
} from '@/features/export/components/export-dialog'
import { readJson } from '@/infrastructure/storage/workspace-fs/fs-primitives'
import { setWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import {
  readPreviewLayout,
  setExternalCanvasToolActive,
  useExternalCanvasToolsStore,
} from './preview-layout'
import { TextAlignControls } from './properties-sidebar/clip-panel/text-align-controls'
import { Scene3DInspector } from '@/features/preview/components/gizmos3d/scene3d-inspector'
import { ExpressionControlsInspector } from '@/features/keyframes/components/expression-controls/expression-controls-inspector'
import { ColorPicker } from '@/shared/ui/property-controls/color-picker'
import { TooltipProvider } from '@/components/ui/tooltip'
import { MiniTimelineRuler } from './mini-timeline/mini-timeline-ruler'
import { runSaveAndExit } from './unsaved-changes-dialog'
import { toast } from 'sonner'

describe('Slice 3B UI polish unit regressions', () => {
  beforeEach(() => {
    vi.restoreAllMocks()
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([])
    useGradeClipboardStore.setState({ grade: null })
  })

  it('#22 includes 4K UHD (3840x2160) immediately after 1080p in PROJECT_TEMPLATES', () => {
    expect(PROJECT_TEMPLATES[0]?.id).toBe('youtube-1080p')
    expect(PROJECT_TEMPLATES[1]).toMatchObject({
      id: 'youtube-4k',
      width: 3840,
      height: 2160,
    })
    for (const template of PROJECT_TEMPLATES) expect(template).not.toHaveProperty('fps')
  })

  it('#13 renders all 6 text align controls with flex-1 min-w-0 and accessible labels', () => {
    const html = renderToStaticMarkup(
      <TextAlignControls
        textAlign="left"
        verticalAlign="top"
        onTextAlignChange={() => {}}
        onVerticalAlignChange={() => {}}
      />,
    )
    const buttons = html.match(/<button\b[^>]*>/g) ?? []
    expect(buttons).toHaveLength(6)
    for (const buttonTag of buttons) {
      expect(buttonTag).toContain('flex-1 min-w-0')
      expect(buttonTag).toContain('aria-label="')
    }
  })

  it('#17 renders Color MiniTimelineRuler with exact MM:SS:FF at 2.5s and right-aligned end tick', () => {
    // maxFrame = 150 at 30fps (5.0s) -> 50% midpoint is frame 75 (2.5s = 00:02:15)
    const html = renderToStaticMarkup(
      <MiniTimelineRuler labelWidth={28} maxFrame={150} fps={30} />,
    )
    expect(html).toContain('00:02:15')
    expect(html).toContain('00:05:00')
    expect(html).toContain('right-0')
  })

  it('#19 shows translated toast feedback when copying and pasting color grades', () => {
    const successSpy = vi.spyOn(toast, 'success').mockImplementation(() => '')
    const graded = makeTimelineVideoItem({
      id: 'v-src',
      trackId: 'v1',
      effects: [
        {
          id: 'fx-grade',
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: 'gpu-color-wheels',
            params: { liftR: 0.1 },
          },
        },
      ],
    })
    const targetA = makeTimelineVideoItem({ id: 'v-a', trackId: 'v1', from: 60 })
    const targetB = makeTimelineVideoItem({ id: 'v-b', trackId: 'v1', from: 120 })
    useItemsStore.getState().setItems([graded, targetA, targetB])
    installTestSessionBridge()

    expect(copyGradeWithFeedback('v-src')).toBe(true)
    expect(successSpy).toHaveBeenCalledWith('Grade copied')

    successSpy.mockClear()
    expect(pasteGradeWithFeedback(['v-a', 'v-b'])).toBe(true)
    expect(successSpy).toHaveBeenCalledWith('Grade pasted on 2 clips')
  })

  it('#20 puppet-store live updates preview without dispatching session commands until commit', () => {
    const item = makeTimelineVideoItem({ id: 'v-warp', trackId: 'v1' })
    useItemsStore.getState().setItems([item])
    installTestSessionBridge()
    const dispatchSpy = vi.spyOn(useSessionStore.getState(), 'dispatchCommand')

    const store = usePuppetWarpStore.getState()
    store.startSession('v-warp', 'puppet')
    dispatchSpy.mockClear()

    // Live slider drag updates UI state without committing a session command
    store.setMeshSettings({ density: 18 }, { live: true })
    expect(usePuppetWarpStore.getState().meshSettings.density).toBe(18)
    expect(dispatchSpy).not.toHaveBeenCalled()

    // Commit on release persists once
    store.setMeshSettings({ density: 18 })
    expect(dispatchSpy).toHaveBeenCalled()

    // Liquify distortion live drag does not dispatch until commit
    dispatchSpy.mockClear()
    store.setToolMode('liquify')
    store.setLiquifySettings({ distortionPct: 140 }, { live: true })
    expect(usePuppetWarpStore.getState().liquifySettings.distortionPct).toBe(140)
    expect(dispatchSpy).not.toHaveBeenCalled()
    store.setLiquifySettings({ distortionPct: 140 })
    expect(dispatchSpy).toHaveBeenCalledTimes(1)
    store.stopSession()
  })

  it('#25 UnsavedChangesDialog does not close or navigate away when onSave rejects', async () => {
    const onOpenChange = vi.fn()
    const onNavigateProjects = vi.fn()
    const ok = await runSaveAndExit({
      onSave: async () => {
        throw new Error('Save aborted')
      },
      onOpenChange,
      onNavigateProjects,
    })
    expect(ok).toBe(false)
    expect(onOpenChange).not.toHaveBeenCalled()
    expect(onNavigateProjects).not.toHaveBeenCalled()
  })

  it('auto-unhides hidden preview for Corner Pin, Power Window, Spatial FX, Warp, and external canvas tools', () => {
    const prevExternalOnly = useWorkspacesStore.getState().externalOnly
    try {
      useWorkspacesStore.setState({ externalOnly: true })
      useCornerPinStore.setState({ isEditing: false })
      usePowerWindowEditorStore.setState({ isEditing: false })
      useSpatialEffectEditorStore.setState({ isEditing: false })
      usePuppetWarpStore.getState().stopSession()
      useExternalCanvasToolsStore.setState({ activeToolIds: {} })

      expect(readPreviewLayout().hideProgram).toBe(true)

      useCornerPinStore.setState({ isEditing: true })
      expect(readPreviewLayout().hideProgram).toBe(false)
      useCornerPinStore.setState({ isEditing: false })

      usePowerWindowEditorStore.setState({ isEditing: true })
      expect(readPreviewLayout().hideProgram).toBe(false)
      usePowerWindowEditorStore.setState({ isEditing: false })

      useSpatialEffectEditorStore.setState({ isEditing: true })
      expect(readPreviewLayout().hideProgram).toBe(false)
      useSpatialEffectEditorStore.setState({ isEditing: false })

      usePuppetWarpStore.setState({ isActive: true })
      expect(readPreviewLayout().hideProgram).toBe(false)
      usePuppetWarpStore.setState({ isActive: false })

      setExternalCanvasToolActive('custom-canvas-tool', true)
      expect(readPreviewLayout().hideProgram).toBe(false)
      setExternalCanvasToolActive('custom-canvas-tool', false)
      expect(readPreviewLayout().hideProgram).toBe(true)
    } finally {
      useWorkspacesStore.setState({ externalOnly: prevExternalOnly })
      useCornerPinStore.setState({ isEditing: false })
      usePowerWindowEditorStore.setState({ isEditing: false })
      useSpatialEffectEditorStore.setState({ isEditing: false })
      usePuppetWarpStore.setState({ isActive: false })
      useExternalCanvasToolsStore.setState({ activeToolIds: {} })
    }
  })

  it('deduplicates Small vs Small File presets and defaults 10-bit HEVC/ProRes sources without forcing 8-bit H.264', () => {
    const nativeCtx = {
      project: { width: 3840, height: 2160, fps: 60 },
      source: { width: 3840, height: 2160, fps: 60, bitrate: 80_000_000 },
      capabilities: {
        nativeEncoder: true,
        nativeFormats: ['hevc-main10', 'prores-422-hq'] as const,
      },
    }
    const choices = buildExportPresetChoices(nativeCtx, true)
    expect(choices.some((c) => c.id === 'small-file')).toBe(true)
    expect(choices.some((c) => c.id === 'small')).toBe(false)

    const hevcDefault = resolveSmartDefaultExport({
      sourceCodec: 'hevc',
      items: [{ type: 'video', inputColor: 'dlog-m' }],
      presetContext: nativeCtx,
      width: 3840,
      height: 2160,
    })
    expect(hevcDefault.container).toBe('mp4')
    expect(hevcDefault.settings.codec).toBe('h265')
    expect(hevcDefault.settings.rateControl).toBe('variable')

    const proresDefault = resolveSmartDefaultExport({
      sourceCodec: 'prores',
      items: [{ type: 'video' }],
      presetContext: nativeCtx,
      width: 3840,
      height: 2160,
    })
    expect(proresDefault.container).toBe('mov')
    expect(proresDefault.settings.codec).toBe('prores')

    const avcDefault = resolveSmartDefaultExport({
      sourceCodec: 'avc',
      items: [{ type: 'video', inputColor: 'none' }],
      presetContext: nativeCtx,
      width: 1920,
      height: 1080,
    })
    expect(avcDefault.container).toBe('mp4')
    expect(avcDefault.settings.codec).toBe('h264')
    expect(avcDefault.settings.quality).toBe('medium')
    expect(avcDefault.settings.smartCopy).toBe(true)
  })

  it('returns null from readJson on missing files without calling readText (no ENOENT IPC error)', async () => {
    const originalWindow = Object.getOwnPropertyDescriptor(globalThis, 'window')
    const stat = vi.fn(async () => ({ exists: false, kind: null, size: 0, mtimeMs: 0 }))
    const readText = vi.fn(async () => {
      throw new Error('ENOENT should not be hit')
    })
    try {
      setWorkspaceRoot('/tmp/clean-ws')
      Object.defineProperty(globalThis, 'window', {
        configurable: true,
        writable: true,
        value: {
          editorHost: {
            workspace: {
              selectDirectory: vi.fn(async () => {}),
              stat,
              readText,
            },
          },
        },
      })
      expect(await readJson('/tmp/clean-ws', ['index.json'])).toBeNull()
      expect(await readJson('/tmp/clean-ws', ['looks', 'index.json'])).toBeNull()
      expect(stat).toHaveBeenCalledTimes(2)
      expect(readText).not.toHaveBeenCalled()
    } finally {
      if (originalWindow) {
        Object.defineProperty(globalThis, 'window', originalWindow)
      } else {
        delete (globalThis as { window?: unknown }).window
      }
    }
  })

  it('omits duplicate Layer 3D heading when Scene3DInspector uses hideLayerTitle and stacks ExpressionControls add bar', () => {
    const sceneHtml = renderToStaticMarkup(
      <Scene3DInspector
        hideLayerTitle
        layerTransform={{
          is3d: false,
          collapseTransformations: false,
          position: [0, 0, 0],
          anchor: [0, 0, 0],
          scale: [100, 100, 100],
          rotation: [0, 0, 0],
          orientation: [0, 0, 0],
        }}
        onLayerTransformChange={() => {}}
      />,
    )
    expect(sceneHtml).not.toContain('<h3')
    expect(sceneHtml).toContain('data-testid="scene3d-toggle-is3d"')

    const clip = makeTimelineVideoItem({ id: 'v-expr', trackId: 'v1' })
    const exprHtml = renderToStaticMarkup(
      <TooltipProvider>
        <ExpressionControlsInspector items={[clip]} />
      </TooltipProvider>,
    )
    expect(exprHtml).toContain('[&amp;&gt;span]:truncate')
    expect(exprHtml).toContain('flex flex-col gap-1.5')
  })

  it('keeps ColorPicker HexInput empty for mixed={true} even when a Canvas2D context exists', () => {
    const originalDoc = Object.getOwnPropertyDescriptor(globalThis, 'document')
    const fakeCtx = {
      _fill: '#000000',
      get fillStyle() {
        return this._fill
      },
      set fillStyle(v: string) {
        if (v.startsWith('#')) this._fill = v
      },
      clearRect: vi.fn(),
      fillRect: vi.fn(),
      getImageData: vi.fn(() => ({ data: new Uint8ClampedArray([0, 0, 0, 255]) })),
    }
    try {
      Object.defineProperty(globalThis, 'document', {
        configurable: true,
        writable: true,
        value: {
          createElement: vi.fn(() => ({ width: 0, height: 0, getContext: () => fakeCtx })),
        },
      })
      const mixedHtml = renderToStaticMarkup(
        <ColorPicker color="#123456" mixed onChange={() => {}} />,
      )
      expect(mixedHtml).not.toContain('value="000000"')
      expect(mixedHtml).toContain('value=""')
    } finally {
      if (originalDoc) {
        Object.defineProperty(globalThis, 'document', originalDoc)
      } else {
        delete (globalThis as { document?: unknown }).document
      }
    }
  })
})
