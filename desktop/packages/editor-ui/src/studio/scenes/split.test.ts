import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { MediaMetadata } from '@/types/storage'
import type { VideoItem } from '@/types/timeline'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import {
  makeTimelineAudioItem,
  makeTimelineVideoItem,
  resetTimelineCompositionTestState,
  setDefaultRootTimelineTracks,
} from '@/features/timeline/test-helpers'
import { splitAtSceneCuts } from './split'

let sent: EditorCommand[]

/** An engine that finds `cuts` (seconds) in any file, and a session that takes every command. */
function installEngine(sceneCuts: (path: string) => Promise<readonly number[]>): void {
  const session = {
    applyCommand: async (command: EditorCommand) => {
      sent.push(command)
      return { revision: 2, command: command.op, compositionId: null, changes: [], affectedItemIds: [], affectedFrameRanges: [] }
    },
    projectJson: async () =>
      JSON.stringify({ schemaVersion: '2.1', metadata: { width: 256, height: 144, fps: 30 }, timeline: { tracks: [], items: [] } }),
    onDelta: () => () => {},
  }
  vi.stubGlobal('window', { editorHost: { ai: { sceneCuts }, session } })
}

const splitFrames = () =>
  sent.flatMap((command) => (command.op === 'splitItems' ? command.cuts.map((cut) => cut.frame) : []))

/** A clip on frames 100 to 160 of a 30 fps timeline. */
const place = (overrides: Partial<VideoItem>) =>
  useItemsStore.getState().setItems([makeTimelineVideoItem({ id: 'clip', from: 100, sourceDuration: 600, ...overrides })])

describe('splitAtSceneCuts', () => {
  beforeEach(() => {
    sent = []
    resetTimelineCompositionTestState()
    setDefaultRootTimelineTracks()
    const media = { id: 'media-1', storageType: 'path', filePath: '/takes/one.mp4', fileName: 'one.mp4' }
    useMediaLibraryStore.setState({ mediaById: { 'media-1': media as MediaMetadata } })
  })

  afterEach(() => vi.unstubAllGlobals())

  it('splits a trimmed clip at the cuts it plays, in one command', async () => {
    const asked: string[] = []
    installEngine(async (path) => {
      asked.push(path)
      return [0.5, 1.5, 2, 4]
    })
    // It plays seconds 1 to 3 of the file.
    place({ sourceStart: 30, sourceEnd: 90 })

    expect(await splitAtSceneCuts('clip')).toBe(2)

    expect(asked).toEqual(['/takes/one.mp4'])
    expect(sent).toHaveLength(1)
    expect(splitFrames()).toEqual([130, 115])
  })

  it.each<[string, Partial<VideoItem>, number, number]>([
    ['footage at another rate', { sourceFps: 60, sourceEnd: 120 }, 60 / 60, 130],
    ['a clip at double speed', { speed: 2, sourceEnd: 120 }, 60 / 30, 130],
    // Frame 130 still shows picture 60, the last before the cut.
    ['a cut between two frames of a fast clip', { speed: 2, sourceEnd: 120 }, 61 / 30, 131],
    ['a speed curve', { speedCurve: { keys: [{ frame: 0, speed: 2 }, { frame: 60, speed: 2 }] }, sourceEnd: 120 }, 60 / 30, 130],
    // Backwards, frame 100 shows picture 59 and frame 140 picture 19, the first past the cut.
    ['a reversed clip', { isReversed: true }, 20 / 30, 140],
  ])('splits where the picture changes in %s', async (_name, clip, cutSeconds, frame) => {
    installEngine(async () => [cutSeconds])
    place(clip)

    expect(await splitAtSceneCuts('clip')).toBe(1)
    expect(splitFrames()).toEqual([frame])
  })

  it('leaves a clip without a cut as it is', async () => {
    installEngine(async () => [0.5, 4])
    place({ sourceStart: 30, sourceEnd: 90 })

    expect(await splitAtSceneCuts('clip')).toBe(0)
    expect(sent).toEqual([])
  })

  it('reports an analysis that failed, and a clip that plays no video', async () => {
    installEngine(async () => {
      throw new Error('cannot decode')
    })
    place({})
    await expect(splitAtSceneCuts('clip')).rejects.toThrow('cannot decode')

    useItemsStore.getState().setItems([makeTimelineAudioItem({ id: 'clip' })])
    await expect(splitAtSceneCuts('clip')).rejects.toThrow('plays no video')
    expect(sent).toEqual([])
  })
})
