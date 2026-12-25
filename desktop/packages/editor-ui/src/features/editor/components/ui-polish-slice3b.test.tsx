import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { PROJECT_TEMPLATES } from '@/features/projects/utils/validation'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useGradeClipboardStore } from '@/shared/state/grade-clipboard'
import { installTestSessionBridge, makeTimelineTrack, makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { copyGradeWithFeedback, pasteGradeWithFeedback } from '@/features/timeline/utils/grade-clipboard-ops'
import { usePuppetWarpStore } from '@/features/preview/components/puppet/puppet-store'
import { TextAlignControls } from './properties-sidebar/clip-panel/text-align-controls'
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

  it('#22 includes 4K UHD (3840x2160 30fps) immediately after 1080p in PROJECT_TEMPLATES', () => {
    expect(PROJECT_TEMPLATES[0]?.id).toBe('youtube-1080p')
    expect(PROJECT_TEMPLATES[1]).toMatchObject({
      id: 'youtube-4k',
      width: 3840,
      height: 2160,
      fps: 30,
    })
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
})
