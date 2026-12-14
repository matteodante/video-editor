import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { AudioItem, CompositionItem, TextItem, TimelineItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useItemsStore } from '../../items-store'
import { useCompositionsStore, type SubComposition } from '../../compositions-store'
import { useCompositionNavigationStore } from '../../composition-navigation-store'
import { useKeyframesStore } from '../../keyframes-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useSessionStore } from '../../session-store'
import { projectSessionJsonToStores } from '../../session-projection'
import {
  resetTimelineCompositionTestState,
  resetTimelineItemsTestState,
} from '../../../test-helpers'
import { resetSpeedWithRipple, setItemsSpeed } from './rate-stretch-actions'
import {
  resolveEffectiveItemSpeed,
  resolveSingleVideoMotionDelegate,
} from './motion-speed-sync'

function makeTrack(id: string, kind: 'video' | 'audio', order: number): TimelineTrack {
  return {
    id,
    name: kind === 'video' ? 'V1' : 'A1',
    kind,
    height: 60,
    locked: false,
    visible: true,
    muted: false,
    solo: false,
    order,
    items: [],
  }
}

function makeVideo(overrides: Partial<VideoItem> = {}): VideoItem {
  return {
    id: 'inner-v1',
    type: 'video',
    trackId: 'comp-v1',
    from: 0,
    durationInFrames: 1642,
    label: 'clip.mp4',
    mediaId: 'm1',
    src: 'blob:m1',
    sourceStart: 0,
    sourceEnd: 822,
    sourceDuration: 822,
    sourceFps: 30,
    speed: 1,
    ...overrides,
  }
}

function makeAudio(overrides: Partial<AudioItem> = {}): AudioItem {
  return {
    id: 'inner-a1',
    type: 'audio',
    trackId: 'comp-a1',
    from: 0,
    durationInFrames: 1642,
    label: 'clip.mp4',
    mediaId: 'm1',
    src: 'blob:m1',
    sourceStart: 0,
    sourceEnd: 822,
    sourceDuration: 822,
    sourceFps: 30,
    speed: 1,
    ...overrides,
  }
}

function makeCompWrapper(overrides: Partial<CompositionItem> = {}): CompositionItem {
  return {
    id: 'root-comp-v1',
    type: 'composition',
    trackId: 'root-v1',
    from: 0,
    durationInFrames: 1643,
    label: 'Compound Clip 1',
    compositionId: 'comp-1',
    compositionWidth: 1080,
    compositionHeight: 1920,
    sourceStart: 0,
    sourceDuration: 1643,
    sourceFps: 60,
    speed: 1,
    linkedGroupId: 'lg-root',
    ...overrides,
  }
}

function makeCompAudioWrapper(overrides: Partial<AudioItem> = {}): AudioItem {
  return {
    id: 'root-comp-a1',
    type: 'audio',
    trackId: 'root-a1',
    from: 0,
    durationInFrames: 1643,
    label: 'Compound Clip 1',
    mediaId: '',
    src: '',
    compositionId: 'comp-1',
    sourceStart: 0,
    sourceDuration: 1643,
    sourceFps: 60,
    speed: 1,
    linkedGroupId: 'lg-root',
    ...overrides,
  }
}

function makeCompositeComp(overrides: Partial<SubComposition> = {}): SubComposition {
  const innerVideo = makeVideo({ linkedGroupId: 'lg-inner' })
  const innerAudio = makeAudio({ linkedGroupId: 'lg-inner' })
  return {
    id: 'comp-1',
    name: 'Compound Clip 1',
    editorKind: 'composite-2d',
    fps: 60,
    width: 1080,
    height: 1920,
    durationInFrames: 1643,
    tracks: [makeTrack('comp-v1', 'video', 0), makeTrack('comp-a1', 'audio', 1)],
    items: [innerVideo, innerAudio],
    transitions: [],
    keyframes: [],
    ...overrides,
  }
}

function installCommandSpy(onCommand?: (cmd: EditorCommand) => void): EditorCommand[] {
  const sent: EditorCommand[] = []
  useSessionStore.setState({
    sessionOpen: true,
    dispatchCommand: vi.fn(async (cmd: EditorCommand) => {
      sent.push(cmd)
      onCommand?.(cmd)
      return {
        command: cmd.op,
        compositionId: null,
        revision: sent.length,
        changes: ['items'] as const,
        affectedItemIds: [],
        affectedFrameRanges: [],
        transitionBreakages: [],
        splitOrigins: [],
        undoDepth: sent.length,
        redoDepth: 0,
      }
    }),
  })
  return sent
}

describe('Motion <-> Edit playback speed sync', () => {
  beforeEach(() => {
    resetTimelineItemsTestState()
    resetTimelineCompositionTestState()
    useSessionStore.getState().setActiveContext(null)
    useEditorStore.setState({ linkedSelectionEnabled: true })
    useTimelineSettingsStore.getState().setFps(60)
    usePlaybackStore.getState().setCurrentFrame(0)
    useProjectStore.setState({
      currentProject: {
        id: 'p1',
        name: 'Test',
        description: '',
        createdAt: 1,
        updatedAt: 1,
        duration: 0,
        metadata: { width: 1920, height: 1080, fps: 60, backgroundColor: '#000000' },
      },
      projects: [],
    })
  })

  it('syncs inner video speed, composition duration, root wrappers, and stashed mainHolder from Motion', async () => {
    const comp = makeCompositeComp()
    const rootTracks = [makeTrack('root-v1', 'video', 0), makeTrack('root-a1', 'audio', 1)]
    const rootWrapper = makeCompWrapper()
    const rootAudio = makeCompAudioWrapper()

    useItemsStore.getState().setTracks(rootTracks)
    useItemsStore.getState().setItems([rootWrapper, rootAudio])
    useCompositionsStore.getState().setCompositions([comp])
    useCompositionNavigationStore.getState().switchToSequence('comp-1')
    usePlaybackStore.getState().setCurrentFrame(1500)

    const sent = installCommandSpy(() => {
      const projectedDoc = {
        schemaVersion: '2.1',
        id: 'p1',
        name: 'Test',
        metadata: { width: 1920, height: 1080, fps: 60, backgroundColor: '#000000' },
        timeline: {
          tracks: rootTracks,
          items: [
            { ...rootWrapper, durationInFrames: 1096, sourceDuration: 1096 },
            { ...rootAudio, durationInFrames: 1096, sourceDuration: 1096 },
          ],
          transitions: [],
          keyframes: [],
          compositions: [
            {
              ...comp,
              durationInFrames: 1096,
              items: [
                makeVideo({ durationInFrames: 1096, speed: 1.5, linkedGroupId: 'lg-inner' }),
                makeAudio({ durationInFrames: 1096, speed: 1.5, linkedGroupId: 'lg-inner' }),
              ],
            },
          ],
        },
      }
      projectSessionJsonToStores(JSON.stringify(projectedDoc))
    })

    await setItemsSpeed(['inner-v1', 'inner-a1'], 1.5)

    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({
      op: 'batch',
      composition_id: 'comp-1',
      cross_scope: true,
    })
    const batch = sent[0] as Extract<EditorCommand, { op: 'batch' }>
    expect(batch.commands).toHaveLength(3)
    expect(batch.commands[0]).toMatchObject({
      op: 'rateStretch',
      composition_id: 'comp-1',
      targets: [
        expect.objectContaining({
          item_id: 'inner-v1',
          new_speed: 1.5,
          new_duration: 1096,
          linked_item_ids: ['inner-a1'],
        }),
      ],
    })
    expect(batch.commands[1]).toMatchObject({
      op: 'updateComposition',
      id: 'comp-1',
      composition_id: 'comp-1',
      duration_in_frames: 1096,
    })
    expect(batch.commands[2]).toMatchObject({
      op: 'patchItems',
      composition_id: null,
    })
    const rootPatches = JSON.parse(
      (batch.commands[2] as Extract<EditorCommand, { op: 'patchItems' }>).patches_json,
    ) as Array<{ id: string; durationInFrames?: number; sourceDuration?: number }>
    expect(rootPatches).toEqual(
      expect.arrayContaining([
        { id: 'root-comp-v1', durationInFrames: 1096, sourceDuration: 1096 },
        { id: 'root-comp-a1', durationInFrames: 1096, sourceDuration: 1096 },
      ]),
    )

    expect(usePlaybackStore.getState().currentFrame).toBe(1095)
    expect(
      useCompositionNavigationStore
        .getState()
        .mainHolder?.items.find((i) => i.id === 'root-comp-v1')?.durationInFrames,
    ).toBe(1096)

    useCompositionNavigationStore.getState().switchToSequence(null)
    const editWrapper = useItemsStore.getState().items.find((i) => i.id === 'root-comp-v1')!
    expect(editWrapper.durationInFrames).toBe(1096)
    expect(
      resolveEffectiveItemSpeed(
        editWrapper,
        useCompositionsStore.getState().compositionById,
        useKeyframesStore.getState().keyframesByItemId,
      ),
    ).toBe(1.5)
  })

  it('delegates Edit speed change and reset on a single-video Motion wrapper without double-stretching linked audio', async () => {
    const comp = makeCompositeComp({
      durationInFrames: 1096,
      items: [
        makeVideo({ durationInFrames: 1096, speed: 1.5, linkedGroupId: 'lg-inner' }),
        makeAudio({ durationInFrames: 1096, speed: 1.5, linkedGroupId: 'lg-inner' }),
      ],
    })
    const rootTracks = [makeTrack('root-v1', 'video', 0), makeTrack('root-a1', 'audio', 1)]
    const rootWrapper = makeCompWrapper({ durationInFrames: 1096, sourceDuration: 1096 })
    const rootAudio = makeCompAudioWrapper({ durationInFrames: 1096, sourceDuration: 1096 })

    useItemsStore.getState().setTracks(rootTracks)
    useItemsStore.getState().setItems([rootWrapper, rootAudio])
    useCompositionsStore.getState().setCompositions([comp])

    const sent = installCommandSpy()
    await setItemsSpeed(['root-comp-a1', 'root-comp-v1'], 2)

    expect(sent).toHaveLength(1)
    const batch = sent[0] as Extract<EditorCommand, { op: 'batch' }>
    expect(batch.op).toBe('batch')
    expect(batch.cross_scope).toBe(true)
    expect(batch.commands.filter((c) => c.op === 'rateStretch')).toHaveLength(1)
    expect(batch.commands[0]).toMatchObject({
      op: 'rateStretch',
      composition_id: 'comp-1',
      targets: [
        expect.objectContaining({
          item_id: 'inner-v1',
          new_speed: 2,
          new_duration: 822,
          linked_item_ids: ['inner-a1'],
        }),
      ],
    })
    expect(batch.commands[1]).toMatchObject({
      op: 'updateComposition',
      id: 'comp-1',
      duration_in_frames: 822,
    })

    await resetSpeedWithRipple(['root-comp-v1', 'root-comp-a1'])
    expect(sent).toHaveLength(2)
    const resetBatch = sent[1] as Extract<EditorCommand, { op: 'batch' }>
    expect(resetBatch.commands[0]).toMatchObject({
      op: 'rateStretch',
      composition_id: 'comp-1',
      targets: [
        expect.objectContaining({
          item_id: 'inner-v1',
          new_speed: 1,
          new_duration: 1644,
        }),
      ],
    })
  })

  it('ripples downstream root clips when a Motion wrapper grows and respects manual wrapper trims', async () => {
    const comp = makeCompositeComp()
    const rootTracks = [makeTrack('root-v1', 'video', 0), makeTrack('root-a1', 'audio', 1)]
    const rootWrapper = makeCompWrapper({ durationInFrames: 1643, sourceDuration: 1643 })
    const rootAudio = makeCompAudioWrapper({ durationInFrames: 1643, sourceDuration: 1643 })
    const trailingClip = makeVideo({
      id: 'root-trailing',
      trackId: 'root-v1',
      from: 1643,
      durationInFrames: 200,
    })

    useItemsStore.getState().setTracks(rootTracks)
    useItemsStore.getState().setItems([rootWrapper, rootAudio, trailingClip])
    useCompositionsStore.getState().setCompositions([comp])

    const sent = installCommandSpy()
    await setItemsSpeed(['root-comp-v1'], 0.5)

    const batch = sent[0] as Extract<EditorCommand, { op: 'batch' }>
    const patchCmd = batch.commands.find(
      (c): c is Extract<EditorCommand, { op: 'patchItems' }> => c.op === 'patchItems',
    )!
    const patches = JSON.parse(patchCmd.patches_json) as Array<{
      id: string
      from?: number
      durationInFrames?: number
    }>
    expect(patches.find((p) => p.id === 'root-comp-v1')?.durationInFrames).toBe(3288)
    expect(patches.find((p) => p.id === 'root-trailing')?.from).toBe(3288)

    const trimmedWrapper = makeCompWrapper({ durationInFrames: 400, sourceDuration: 1643 })
    useItemsStore.getState().setItems([trimmedWrapper])
    await setItemsSpeed(['root-comp-v1'], 0.5)
    const trimmedPatchCmd = (sent[1] as Extract<EditorCommand, { op: 'batch' }>).commands.find(
      (c): c is Extract<EditorCommand, { op: 'patchItems' }> => c.op === 'patchItems',
    )!
    const trimmedPatches = JSON.parse(trimmedPatchCmd.patches_json) as Array<{
      id: string
      durationInFrames?: number
      sourceDuration?: number
    }>
    expect(trimmedPatches).toEqual([
      { id: 'root-comp-v1', durationInFrames: 400, sourceDuration: 3288 },
    ])
  })

  it('rate-stretches multi-layer or non-unit-speed compositions directly without delegating', async () => {
    const title: TextItem = {
      id: 'inner-text',
      type: 'text',
      trackId: 'comp-v1',
      from: 0,
      durationInFrames: 200,
      label: 'Title',
      text: 'Hello',
      color: '#ffffff',
    }
    const multiComp = makeCompositeComp({
      items: [makeVideo(), title],
    })
    const rootTracks = [makeTrack('root-v1', 'video', 0), makeTrack('root-a1', 'audio', 1)]
    const rootWrapper = makeCompWrapper({ speed: 1 })
    const rootAudio = makeCompAudioWrapper({ speed: 1 })

    useItemsStore.getState().setTracks(rootTracks)
    useItemsStore.getState().setItems([rootWrapper, rootAudio])
    useCompositionsStore.getState().setCompositions([multiComp])

    expect(
      resolveSingleVideoMotionDelegate(
        rootWrapper,
        useCompositionsStore.getState().compositionById,
        useKeyframesStore.getState().keyframesByItemId,
      ),
    ).toBeNull()

    const sent = installCommandSpy()
    await setItemsSpeed(['root-comp-v1', 'root-comp-a1'], 1.5)

    expect(sent).toHaveLength(1)
    expect(sent[0]).toMatchObject({
      op: 'rateStretch',
      composition_id: undefined,
      targets: [
        expect.objectContaining({
          item_id: 'root-comp-v1',
          new_speed: 1.5,
          linked_item_ids: ['root-comp-a1'],
        }),
      ],
    })

    const stretchedWrapper: TimelineItem = { ...rootWrapper, speed: 1.5, durationInFrames: 1095 }
    useItemsStore.getState().setItems([stretchedWrapper, { ...rootAudio, speed: 1.5, durationInFrames: 1095 }])
    await resetSpeedWithRipple(['root-comp-v1', 'root-comp-a1'])
    expect(sent[1]).toMatchObject({
      op: 'rateStretch',
      targets: [expect.objectContaining({ item_id: 'root-comp-v1', new_speed: 1 })],
    })
  })
})
