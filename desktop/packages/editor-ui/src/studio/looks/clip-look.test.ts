import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useSessionStore } from '@/features/timeline/stores/session-store'
import { useTimelineSettingsStore } from '@/features/timeline/stores/timeline-settings-store'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { installTestSessionBridge } from '@/features/timeline/test-helpers'
import type { LookEntry } from './types'

const readLookTextMock = vi.fn(async (entry: LookEntry) => `LUT_3D_SIZE 2\n# ${entry.id}\n0 0 0\n1 1 1\n`)
const readLooksIndexMock = vi.fn(async (): Promise<LookEntry[]> => [])

vi.mock('./workspace', () => ({
  readLookText: (entry: LookEntry) => readLookTextMock(entry),
  readLooksIndex: () => readLooksIndexMock(),
  writeLookText: vi.fn(async () => undefined),
  writeLooksIndex: vi.fn(async () => undefined),
  removeLookFiles: vi.fn(async () => undefined),
  hashLookText: vi.fn(async () => 'hash'),
}))

import { hydrateLookIntensityUpdates, hydrateMissingProjectLooks, refreshClipLooks } from './clip-look'
import { hydrateProjectLooksAfterLoad, useLooksStore } from './store'

const TRACK: TimelineTrack = {
  id: 'track-v1',
  name: 'V1',
  kind: 'video',
  order: 0,
  height: 64,
  locked: false,
  visible: true,
  muted: false,
  solo: false,
  items: [],
}

function makeVideo(id: string, look?: VideoItem['look']): VideoItem {
  return {
    id,
    type: 'video',
    trackId: 'track-v1',
    from: 0,
    durationInFrames: 60,
    label: id,
    mediaId: 'm1',
    src: 'blob:video',
    sourceStart: 0,
    sourceEnd: 60,
    sourceDuration: 120,
    sourceFps: 30,
    speed: 1,
    ...(look ? { look } : {}),
  }
}

const ENTRY_A: LookEntry = {
  id: 'look-a',
  name: 'Warm Film',
  fileName: 'warm.cube',
  filePath: 'warm.cube',
  size: 2,
  hasShaper: false,
  entryOrder: 'red-fastest',
  hash: 'h1',
  addedAt: 1,
}

describe('clip look hydration (#1)', () => {
  beforeEach(() => {
    readLookTextMock.mockClear()
    readLooksIndexMock.mockReset()
    readLooksIndexMock.mockResolvedValue([ENTRY_A])
    useLooksStore.setState({ status: 'idle', looks: [], error: null })
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([TRACK])
    useItemsStore.getState().setItems([])
    useCompositionsStore.getState().setCompositions([])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-looks',
      name: 'Looks Test',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30 },
    })
  })

  it('onlyMissingCube hydrates clips lacking cube without overwriting clips that already have one', async () => {
    const existingCube = 'LUT_3D_SIZE 2\n# custom-embedded\n0 0 0\n1 1 1\n'
    useItemsStore.getState().setItems([
      makeVideo('clip-missing', { id: 'look-a', intensity: 0.75 }),
      makeVideo('clip-embedded', { id: 'look-a', intensity: 0.5, cube: existingCube }),
    ])
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-1',
        name: 'Nested',
        items: [makeVideo('nested-missing', { id: 'look-a', intensity: 0.4 })],
        tracks: [TRACK],
        transitions: [],
        keyframes: [],
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 60,
      },
    ])
    installTestSessionBridge()

    const changed = await refreshClipLooks(ENTRY_A, { onlyMissingCube: true })
    expect(changed).toBe(true)
    expect(readLookTextMock).toHaveBeenCalledTimes(1)

    const rootMissing = useItemsStore.getState().itemById['clip-missing'] as VideoItem
    const rootEmbedded = useItemsStore.getState().itemById['clip-embedded'] as VideoItem
    const nestedMissing = useCompositionsStore
      .getState()
      .compositionById['comp-1']?.items.find((i) => i.id === 'nested-missing') as VideoItem

    expect(rootMissing.look?.cube).toContain('# look-a')
    expect(rootMissing.look?.intensity).toBe(0.75)
    expect(rootEmbedded.look?.cube).toBe(existingCube)
    expect(nestedMissing.look?.cube).toContain('# look-a')
    expect(nestedMissing.look?.intensity).toBe(0.4)
  })

  it('refreshClipLooks without onlyMissingCube still updates embedded clips (e.g. entryOrder flip)', async () => {
    const existingCube = 'LUT_3D_SIZE 2\n# old\n0 0 0\n1 1 1\n'
    useItemsStore.getState().setItems([
      makeVideo('clip-embedded', { id: 'look-a', intensity: 0.8, cube: existingCube }),
    ])
    installTestSessionBridge()

    const changed = await refreshClipLooks({ ...ENTRY_A, entryOrder: 'blue-fastest' })
    expect(changed).toBe(true)
    const updated = useItemsStore.getState().itemById['clip-embedded'] as VideoItem
    expect(updated.look?.cube).toContain('# look-a')
    expect(updated.look?.blueFastest).toBe(true)
  })

  it('hydrateProjectLooksAfterLoad is a no-op when all clips already have cubes', async () => {
    useItemsStore.getState().setItems([
      makeVideo('clip-ok', { id: 'look-a', intensity: 1, cube: 'LUT_3D_SIZE 2\n0 0 0\n' }),
    ])
    installTestSessionBridge()
    useTimelineSettingsStore.getState().markClean()

    const changed = await hydrateProjectLooksAfterLoad('proj-looks')
    expect(changed).toBe(false)
    expect(readLooksIndexMock).not.toHaveBeenCalled()
    expect(readLookTextMock).not.toHaveBeenCalled()
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)
  })

  it('hydrateProjectLooksAfterLoad loads library and hydrates id-only clips once', async () => {
    useItemsStore.getState().setItems([makeVideo('clip-id-only', { id: 'look-a', intensity: 0.6 })])
    installTestSessionBridge()

    const changed = await hydrateProjectLooksAfterLoad('proj-looks')
    expect(changed).toBe(true)
    const updated = useItemsStore.getState().itemById['clip-id-only'] as VideoItem
    expect(updated.look?.cube).toContain('# look-a')
    expect(useSessionStore.getState().revision).toBeGreaterThan(1)

    readLookTextMock.mockClear()
    const secondRun = await hydrateMissingProjectLooks([ENTRY_A])
    expect(secondRun).toBe(false)
    expect(readLookTextMock).not.toHaveBeenCalled()
  })

  it('hydrateMissingProjectLooks batches multiple missing looks into one cross-scope dispatch', async () => {
    const entryB: LookEntry = { ...ENTRY_A, id: 'look-b', name: 'Cool Film', fileName: 'cool.cube', filePath: 'cool.cube' }
    useItemsStore.getState().setItems([
      makeVideo('clip-a', { id: 'look-a', intensity: 0.7 }),
      makeVideo('clip-b', { id: 'look-b', intensity: 0.4 }),
    ])
    installTestSessionBridge()
    const dispatchSpy = vi.spyOn(useSessionStore.getState(), 'dispatchCommand')

    expect(await hydrateMissingProjectLooks([ENTRY_A, entryB])).toBe(true)
    expect(dispatchSpy).toHaveBeenCalledTimes(1)
    expect((useItemsStore.getState().itemById['clip-a'] as VideoItem).look?.cube).toContain('# look-a')
    expect((useItemsStore.getState().itemById['clip-b'] as VideoItem).look?.cube).toContain('# look-b')
  })

  it('hydrateLookIntensityUpdates hydrates missing cube while preserving clips that already have one', async () => {
    const existingCube = 'LUT_3D_SIZE 2\n# custom\n0 0 0\n1 1 1\n'
    const updates = await hydrateLookIntensityUpdates(
      [
        makeVideo('clip-missing', { id: 'look-a', intensity: 1 }),
        makeVideo('clip-has-cube', { id: 'look-a', intensity: 1, cube: existingCube }),
      ],
      [ENTRY_A],
      0.35,
    )
    expect(updates).toHaveLength(2)
    expect(updates[0]?.updates.look.cube).toContain('# look-a')
    expect(updates[0]?.updates.look.intensity).toBe(0.35)
    expect(updates[1]?.updates.look.cube).toBe(existingCube)
    expect(updates[1]?.updates.look.intensity).toBe(0.35)
  })
})
