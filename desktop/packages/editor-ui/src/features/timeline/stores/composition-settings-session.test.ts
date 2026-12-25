import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import {
  installTestSessionBridge,
  makeTimelineTrack,
  resetTimelineCompositionTestState,
} from '../test-helpers'
import { usePlaybackStore } from '@/shared/state/playback'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useCompositionsStore, type SubComposition } from './compositions-store'
import { useSessionStore } from './session-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { setCompositionCanvasSettings, setCompositionDuration } from './actions/composition-editor-actions'

const intro: SubComposition = {
  id: 'intro',
  name: 'Intro',
  editorKind: 'composite-2d',
  items: [],
  tracks: [makeTimelineTrack({ id: 'layer', name: 'Layer', order: 0 })],
  transitions: [],
  keyframes: [],
  fps: 30,
  width: 1920,
  height: 1080,
  durationInFrames: 90,
}

function recordCommands(): EditorCommand[] {
  const bridge = window.editorHost!.session!
  const sent: EditorCommand[] = []
  const apply = bridge.applyCommand.bind(bridge)
  vi.spyOn(bridge, 'applyCommand').mockImplementation(async (command, base, media) => {
    sent.push(typeof command === 'string' ? (JSON.parse(command) as EditorCommand) : command)
    return apply(command, base, media)
  })
  return sent
}

const composition = () => useCompositionsStore.getState().getComposition('intro')

describe('composition settings edited from the main timeline', () => {
  beforeEach(() => {
    resetTimelineCompositionTestState()
    useCompositionsStore.getState().setCompositions([intro])
    installTestSessionBridge()
  })

  it('changes the length with one command and one undo step', async () => {
    const sent = recordCommands()
    const depth = useSessionStore.getState().undoDepth
    setCompositionDuration('intro', 150)
    await useSessionStore.getState().flush()
    expect(sent).toEqual([
      { op: 'updateComposition', id: 'intro', duration_in_frames: 150 },
    ])
    expect(composition()?.durationInFrames).toBe(150)
    expect(useSessionStore.getState().undoDepth).toBe(depth + 1)
  })

  it('changes both sides of the canvas with one command and one undo step', async () => {
    const sent = recordCommands()
    const depth = useSessionStore.getState().undoDepth
    setCompositionCanvasSettings('intro', { width: 1080, height: 1920 })
    await useSessionStore.getState().flush()
    expect(sent).toEqual([
      { op: 'updateComposition', id: 'intro', width: 1080, height: 1920 },
    ])
    expect(composition()).toMatchObject({ width: 1080, height: 1920 })
    expect(useSessionStore.getState().undoDepth).toBe(depth + 1)
  })

  it('changes frame rate with one updateComposition command and one undo step', async () => {
    const sent = recordCommands()
    const depth = useSessionStore.getState().undoDepth
    setCompositionCanvasSettings('intro', { fps: 60 })
    await useSessionStore.getState().flush()
    expect(sent).toEqual([{ op: 'updateComposition', id: 'intro', fps: 60 }])
    expect(composition()?.fps).toBe(60)
    expect(useSessionStore.getState().undoDepth).toBe(depth + 1)
  })

  it('rescales the active playhead proportionally when active composition FPS changes and on Undo/Redo', async () => {
    useCompositionNavigationStore.getState().enterComposition('intro', 'Intro')
    useTimelineSettingsStore.getState().setFps(30)
    usePlaybackStore.getState().setCurrentFrame(60) // 2.0s at 30fps

    setCompositionCanvasSettings('intro', { fps: 60 })
    await useSessionStore.getState().flush()
    expect(useTimelineSettingsStore.getState().fps).toBe(60)
    expect(usePlaybackStore.getState().currentFrame).toBe(120) // still 2.0s at 60fps

    await useSessionStore.getState().undo()
    expect(useTimelineSettingsStore.getState().fps).toBe(30)
    expect(usePlaybackStore.getState().currentFrame).toBe(60)

    await useSessionStore.getState().redo()
    expect(useTimelineSettingsStore.getState().fps).toBe(60)
    expect(usePlaybackStore.getState().currentFrame).toBe(120)
  })
})
