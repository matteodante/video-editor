import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { TimelineTrack, VideoItem } from '@/types/timeline'

let resolveUpdateProject: (() => void) | null = null

const updateProjectIndexOnlyMock = vi.fn(
  async (_id: string, _name: string, _updatedAt: number) => undefined,
)

vi.mock('@/infrastructure/storage', () => ({
  getProject: vi.fn(async (id: string) => ({
    id,
    name: 'Test Project',
    createdAt: 0,
    updatedAt: 0,
    metadata: { fps: 30, width: 1920, height: 1080 },
  })),
  updateProject: vi.fn(
    () =>
      new Promise<void>((resolve) => {
        resolveUpdateProject = resolve
      }),
  ),
  updateProjectIndexOnly: (id: string, name: string, updatedAt: number) =>
    updateProjectIndexOnlyMock(id, name, updatedAt),
  saveProjectThumbnail: vi.fn(async () => undefined),
}))

import { useItemsStore } from './items-store'
import { useSessionStore } from './session-store'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { installTestSessionBridge } from '../test-helpers'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { useMarkersStore } from './markers-store'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import {
  clearPersistedProjectRevision,
  saveTimeline,
  TimelineSaveAbortedError,
} from './timeline-persistence'
import { moveItem } from './actions/item-actions'
import { addMarker, setInPoint, setOutPoint } from './actions/marker-actions'
import { setSpeedCurve } from '@/studio/speed/actions'

function makeTrack(): TimelineTrack {
  return {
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
}

function makeVideo(overrides: Partial<VideoItem> = {}): VideoItem {
  return {
    id: 'vid-1',
    type: 'video',
    trackId: 'track-v1',
    from: 0,
    durationInFrames: 60,
    label: 'Clip',
    mediaId: 'm1',
    src: 'blob:video',
    sourceStart: 0,
    sourceEnd: 60,
    sourceDuration: 120,
    sourceFps: 30,
    speed: 1,
    ...overrides,
  }
}

describe('UI-2 dirty state on undo/redo, clear speed curve, and async saveTimeline', () => {
  beforeEach(() => {
    resolveUpdateProject = null
    usePreviewBridgeStore.getState().setCaptureCanvasSource(null)
    useMarkersStore.getState().setMarkers([])
    useMarkersStore.getState().setInOutPoints(null, null)
    useTimelineSettingsStore.getState().setFps(30)
    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([makeVideo()])
    useSessionStore.getState().resetSession()
    useSessionStore.getState().clearHistory()
    clearPersistedProjectRevision('proj-1')
    useProjectStore.getState().setCurrentProject({
      id: 'proj-1',
      name: 'Test Project',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30 },
    })
    installTestSessionBridge()
    delete (window.editorHost as unknown as Record<string, unknown>).media
  })

  it('marks dirty on undo() and redo() after the project was saved clean', async () => {
    moveItem('vid-1', 30)
    await useSessionStore.getState().flush()
    useTimelineSettingsStore.getState().markClean()
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)

    await useSessionStore.getState().undo()
    expect(useItemsStore.getState().itemById['vid-1']?.from).toBe(0)
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)

    useTimelineSettingsStore.getState().markClean()
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)

    await useSessionStore.getState().redo()
    expect(useItemsStore.getState().itemById['vid-1']?.from).toBe(30)
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
  })

  it('marks dirty when clearing a speed curve via setSpeedCurve(id, null)', async () => {
    await setSpeedCurve('vid-1', {
      keys: [
        { frame: 0, speed: 0.5 },
        { frame: 60, speed: 1.5 },
      ],
    })
    useTimelineSettingsStore.getState().markClean()
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)

    await setSpeedCurve('vid-1', null)
    expect(useItemsStore.getState().itemById['vid-1']?.speedCurve).toBeUndefined()
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
  })

  it('keeps isDirty=true when an edit occurs while async saveTimeline() is in flight', async () => {
    useItemsStore.getState().setItems([])
    useTimelineSettingsStore.getState().markDirty()
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)

    const savePromise = saveTimeline('proj-1')
    // Yield microtasks until saveTimeline reaches awaiting updateProject
    await new Promise((r) => setTimeout(r, 10))
    expect(resolveUpdateProject).not.toBeNull()

    // User makes a new edit while save is in flight
    useTimelineSettingsStore.getState().markDirty()

    resolveUpdateProject!()
    await savePromise

    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
  })

  it('uses single locked saveSession + updateProjectIndexOnly without updateProject when native workspace is open', async () => {
    const saveProjectSpy = vi.spyOn(window.editorHost!.session!, 'saveProject')
    updateProjectIndexOnlyMock.mockClear()
    ;(window.editorHost as unknown as Record<string, unknown>).workspace = {
      resolvePath: vi.fn(async (rel: string) => `/tmp/ws/${rel}`),
    }

    await saveTimeline('proj-1')
    expect(saveProjectSpy).toHaveBeenCalledWith(
      '/tmp/ws/projects/proj-1/project.json',
      expect.any(String),
    )
    expect(updateProjectIndexOnlyMock).toHaveBeenCalledWith('proj-1', 'Test Project', expect.any(Number))
    expect(resolveUpdateProject).toBeNull()
  })

  it('preserves updated in-memory metadata on currentProject after saveTimeline instead of reverting to pre-save disk metadata (DATA-04)', async () => {
    const saveProjectSpy = vi.spyOn(window.editorHost!.session!, 'saveProject')
    ;(window.editorHost as unknown as Record<string, unknown>).workspace = {
      resolvePath: vi.fn(async (rel: string) => `/tmp/ws/${rel}`),
    }

    // Mutate currentProject metadata in memory (simulating an unsaved resolution/fps/color update).
    useProjectStore.setState((state) => ({
      currentProject: state.currentProject
        ? {
            ...state.currentProject,
            metadata: {
              ...state.currentProject.metadata,
              width: 3840,
              height: 2160,
              fps: 60,
            },
          }
        : null,
    }))

    await saveTimeline('proj-1')
    expect(saveProjectSpy).toHaveBeenCalledTimes(1)
    expect(useProjectStore.getState().currentProject?.metadata).toMatchObject({
      width: 3840,
      height: 2160,
      fps: 60,
    })
  })

  it('re-snapshots newer in/out points and markers edited during async thumbnail capture and omits Rust-owned fields from save overlay', async () => {
    const saveProjectSpy = vi.spyOn(window.editorHost!.session!, 'saveProject')
    let releaseRender!: () => void
    ;(window.editorHost as unknown as Record<string, unknown>).workspace = {
      resolvePath: vi.fn(async (rel: string) => `/tmp/ws/${rel}`),
    }
    ;(window.editorHost as unknown as Record<string, unknown>).media = {
      renderProjectFrame: vi.fn(
        () =>
          new Promise<string>((resolve) => {
            releaseRender = () => resolve('data:image/png;base64,iVBORw0KGgo=')
          }),
      ),
    }

    const savePromise = saveTimeline('proj-1')
    await vi.waitFor(() => expect(releaseRender).toBeTypeOf('function'))

    setInPoint(12)
    setOutPoint(48)
    addMarker(24, '#ff0000', 'After thumb start')
    await useSessionStore.getState().flush()

    releaseRender()
    await savePromise

    expect(saveProjectSpy).toHaveBeenCalledTimes(1)
    const overlayPayload = JSON.parse(String(saveProjectSpy.mock.calls[0]![1])) as {
      timeline?: Record<string, unknown>
    }
    expect(overlayPayload.timeline?.inPoint).toBeUndefined()
    expect(overlayPayload.timeline?.outPoint).toBeUndefined()
    expect(overlayPayload.timeline?.markers).toBeUndefined()
    expect(overlayPayload.timeline?.tracks).toBeUndefined()
    expect(overlayPayload.timeline?.items).toBeUndefined()

    const savedTimeline = useProjectStore.getState().currentProject?.timeline
    expect(savedTimeline?.inPoint).toBe(12)
    expect(savedTimeline?.outPoint).toBe(48)
    expect(savedTimeline?.markers?.map((m) => m.label)).toEqual(['After thumb start'])
  })

  it('renders project cover deterministically from root timeline at 1/3 duration only when content changed (#3)', async () => {
    const captureSpy = vi.fn(async () => null)
    usePreviewBridgeStore.getState().setCaptureCanvasSource(captureSpy)
    const renderFrameMock = vi.fn(async () => 'data:image/png;base64,iVBORw0KGgo=')
    ;(window.editorHost as unknown as Record<string, unknown>).workspace = {
      resolvePath: vi.fn(async (rel: string) => `/tmp/ws/${rel}`),
    }
    ;(window.editorHost as unknown as Record<string, unknown>).media = {
      renderProjectFrame: renderFrameMock,
    }
    // Simulate persisted project already having thumbnailId after first save
    const storageMod = await import('@/infrastructure/storage')
    const getProjectMock = vi.mocked(storageMod.getProject)
    const previousImpl = getProjectMock.getMockImplementation()
    getProjectMock.mockImplementation(async (id: string) => ({
      id,
      name: 'Test Project',
      description: '',
      duration: 0,
      createdAt: 0,
      updatedAt: 0,
      thumbnailId: renderFrameMock.mock.calls.length > 0 ? `project:${id}:cover` : undefined,
      metadata: { fps: 30, width: 1920, height: 1080 },
    }))
    try {
      // Root clip has duration 60 -> 1/3 is frame 20
      await saveTimeline('proj-1')
      expect(captureSpy).not.toHaveBeenCalled()
      expect(renderFrameMock).toHaveBeenCalledTimes(1)
      expect(renderFrameMock).toHaveBeenCalledWith(expect.any(String), 20, expect.any(Object), {
        width: 320,
        height: 180,
      })

      // Second save with unchanged content skips re-rendering cover
      await saveTimeline('proj-1')
      expect(renderFrameMock).toHaveBeenCalledTimes(1)

      // Edit content -> next save renders updated cover
      moveItem('vid-1', 30)
      await useSessionStore.getState().flush()
      await saveTimeline('proj-1')
      expect(renderFrameMock).toHaveBeenCalledTimes(2)
      // Root duration is now 30 + 60 = 90 -> 1/3 is frame 30
      expect(renderFrameMock).toHaveBeenLastCalledWith(expect.any(String), 30, expect.any(Object), {
        width: 320,
        height: 180,
      })
    } finally {
      if (previousImpl) {
        getProjectMock.mockImplementation(previousImpl)
      }
    }
  })

  it('aborts save cleanly when session revision advances while resolving project path', async () => {
    const saveProjectSpy = vi.spyOn(window.editorHost!.session!, 'saveProject')
    let releaseResolvePath!: (path: string) => void
    ;(window.editorHost as unknown as Record<string, unknown>).workspace = {
      resolvePath: vi.fn(
        () =>
          new Promise<string>((resolve) => {
            releaseResolvePath = resolve
          }),
      ),
    }

    const savePromise = saveTimeline('proj-1')
    await vi.waitFor(() => expect(releaseResolvePath).toBeTypeOf('function'))

    setInPoint(18)
    await useSessionStore.getState().flush()

    releaseResolvePath('/tmp/ws/projects/proj-1/project.json')
    await expect(savePromise).rejects.toBeInstanceOf(TimelineSaveAbortedError)
    expect(saveProjectSpy).not.toHaveBeenCalled()
  })
})
