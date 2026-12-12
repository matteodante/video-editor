import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { toast } from 'sonner'
import {
  isRevisionConflictError,
  RevisionConflictError,
  type HostBridge,
  type JournalStatus,
  type WorkspaceProjectChangeEvent,
} from '@editor/host-bridge'
import type { Project } from '@/types/project'
import type { TimelineTrack, VideoItem } from '@/types/timeline'

let diskProjectJson = ''
let mockJournalStatus: JournalStatus = {
  exists: false,
  recoverable: false,
  baseRevision: 0,
  entryCount: 0,
  ignoredTruncatedTail: false,
}

const updateProjectMock = vi.fn(async (_id: string, updates: Partial<Project>) => {
  const current = JSON.parse(diskProjectJson) as Project
  const next = { ...current, ...updates }
  diskProjectJson = JSON.stringify(next)
  return next
})
const updateProjectIndexOnlyMock = vi.fn(async () => undefined)
const saveProjectThumbnailMock = vi.fn(async () => undefined)
const createProjectMock = vi.fn(async (project: Project) => project)
const getProjectMediaIdsMock = vi.fn(async () => ['m1'])
const associateMediaWithProjectMock = vi.fn(async () => undefined)

vi.mock('@/infrastructure/storage', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/infrastructure/storage')>()
  return {
    ...actual,
    getProject: vi.fn(async () => JSON.parse(diskProjectJson) as Project),
    createProject: (project: Project) => createProjectMock(project),
    getProjectMediaIds: () => getProjectMediaIdsMock(),
    associateMediaWithProject: () => associateMediaWithProjectMock(),
    updateProject: (id: string, updates: Partial<Project>) => updateProjectMock(id, updates),
    updateProjectIndexOnly: () => updateProjectIndexOnlyMock(),
    saveProjectThumbnail: () => saveProjectThumbnailMock(),
  }
})

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, options?: Record<string, unknown>) =>
    options ? `${key} ${JSON.stringify(options)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

import {
  clearPersistedProjectRevision,
  reloadTimelineFromExternalProject,
  saveTimeline,
  setLastPersistedProjectRevision,
  useCompositionsStore,
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { useProjectStore } from '@/features/editor/deps/projects'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useZoomStore } from '@/features/timeline/stores/zoom-store'
import {
  createExternalProjectSyncController,
  decideExternalDiskSync,
  keepLocalEditsAndSave,
  readExternalProjectFromDisk,
  reloadExternalProjectNow,
  saveDivergentJournalAsCopy,
  useExternalProjectSyncStore,
} from './external-project-sync'
import { ExternalProjectConflictBanner } from '../components/external-project-conflict-notice'
import { runProjectSave } from '../components/editor'
import { runAutoSaveAttempt } from '../hooks/use-auto-save'
import { useSequencesStore } from '@/features/timeline/stores/sequences-store'

const PROJECT_ID = 'proj-sync-1'

function makeTrack(id = 'track-v1'): TimelineTrack {
  return {
    id,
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

function makeClip(id: string, from: number, durationInFrames: number): VideoItem {
  return {
    id,
    type: 'video',
    trackId: 'track-v1',
    from,
    durationInFrames,
    label: id,
    mediaId: 'm1',
    src: '',
    sourceStart: 0,
    sourceEnd: durationInFrames,
    sourceDuration: 300,
    sourceFps: 30,
    speed: 1,
  }
}

function makeProject(
  revision: number,
  items: VideoItem[],
  extra?: Partial<Project>,
): Project {
  return {
    id: PROJECT_ID,
    name: `Project rev ${revision}`,
    description: '',
    duration: 10,
    schemaVersion: '2.1',
    revision,
    createdAt: 1000,
    updatedAt: 1000 + revision * 100,
    metadata: {
      width: 1920,
      height: 1080,
      fps: 30,
      backgroundColor: '#000000',
    },
    timeline: {
      tracks: [makeTrack()],
      items,
      transitions: [],
      keyframes: [],
      markers: [],
      scrollPosition: 0,
      zoomLevel: 1,
      currentFrame: 0,
    },
    ...extra,
  }
}

interface MockHostHarness {
  emitDiskChange: (projectId?: string) => void
  unwatchSpy: ReturnType<typeof vi.fn>
  readTextSpy: ReturnType<typeof vi.fn>
  openWithJournalSpy: ReturnType<typeof vi.fn>
  checkJournalSpy: ReturnType<typeof vi.fn>
  recoverJournalSpy: ReturnType<typeof vi.fn>
  discardJournalSpy: ReturnType<typeof vi.fn>
  projectJsonSpy: ReturnType<typeof vi.fn>
  saveProjectSpy: ReturnType<typeof vi.fn>
  seekSpy: ReturnType<typeof vi.fn>
  stopSpy: ReturnType<typeof vi.fn>
}

function installMockHost(initialPersistedRevision = 1, initialEngineRevision = initialPersistedRevision): MockHostHarness {
  let watchListener: ((ev: WorkspaceProjectChangeEvent) => void) | null = null
  const unwatchSpy = vi.fn(() => {
    watchListener = null
  })
  const readTextSpy = vi.fn(async (_relPath: string, _opts?: { readonly backupDir?: string }) => {
    return diskProjectJson
  })
  let engineRevision = initialEngineRevision
  let persistedRevision = initialPersistedRevision

  const openWithJournalSpy = vi.fn(async (projectJson: string) => {
    const parsed = JSON.parse(projectJson) as { revision?: number }
    engineRevision = parsed.revision ?? 1
    persistedRevision = engineRevision
    return engineRevision
  })
  const checkJournalSpy = vi.fn(async () => mockJournalStatus)
  const recoverJournalSpy = vi.fn(async () => engineRevision)
  const discardJournalSpy = vi.fn(async () => true)
  const projectJsonSpy = vi.fn(async () => diskProjectJson)
  const saveProjectSpy = vi.fn(
    async (_dest: string, _uiMeta?: string, expectedBaseRevision?: number) => {
      const disk = JSON.parse(diskProjectJson) as Project
      const expected = expectedBaseRevision ?? persistedRevision
      const actual = disk.revision ?? 1
      if (actual !== expected) {
        throw new RevisionConflictError(
          `revision conflict: expected ${expected}, found ${actual}`,
          { expected, actual },
        )
      }
      const next = { ...disk, revision: engineRevision }
      diskProjectJson = JSON.stringify(next)
      persistedRevision = engineRevision
      return engineRevision
    },
  )
  const seekSpy = vi.fn()
  const stopSpy = vi.fn()

  const makeDelta = (revision: number, command: string) => ({
    revision,
    command,
    compositionId: null,
    changes: [],
    affectedItemIds: [],
    affectedFrameRanges: [],
  })

  const mockHost: Partial<HostBridge> = {
    playback: {
      play: vi.fn(),
      stop: stopSpy,
      seek: seekSpy,
    },
    session: {
      applyCommand: vi.fn(async () => {
        engineRevision += 1
        return makeDelta(engineRevision, 'mock')
      }),
      undo: vi.fn(async () => {
        engineRevision += 1
        return makeDelta(engineRevision, 'undo')
      }),
      redo: vi.fn(async () => {
        engineRevision += 1
        return makeDelta(engineRevision, 'redo')
      }),
      revision: vi.fn(async () => engineRevision),
      projectJson: projectJsonSpy,
      saveProject: saveProjectSpy,
      openWithJournal: openWithJournalSpy,
      checkJournal: checkJournalSpy,
      recoverJournal: recoverJournalSpy,
      discardJournal: discardJournalSpy,
      closeSession: vi.fn(async () => undefined),
      onDelta: vi.fn(() => () => {}),
      onRecovered: vi.fn(() => () => {}),
    },
    workspace: {
      getState: vi.fn(async () => ({ activePath: '/tmp/ws', cachePath: '/tmp/cache', recentPaths: [] })),
      chooseDirectory: vi.fn(),
      selectDirectory: vi.fn(),
      forgetDirectory: vi.fn(),
      readBytes: vi.fn(),
      readText: readTextSpy,
      writeBytes: vi.fn(),
      writeText: vi.fn(),
      stat: vi.fn(),
      list: vi.fn(),
      ensureDir: vi.fn(),
      remove: vi.fn(),
      resolvePath: vi.fn(async (rel: string) => `/tmp/ws/${rel}`),
      watchProject: vi.fn((projectId, listener) => {
        if (projectId === PROJECT_ID) {
          watchListener = listener
        }
        return unwatchSpy
      }),
    },
  }

  ;(globalThis as unknown as { window: Record<string, unknown> }).window = {
    editorHost: mockHost,
  }

  return {
    emitDiskChange: (projectId = PROJECT_ID) => {
      watchListener?.({ projectId, mtimeMs: Date.now(), size: diskProjectJson.length })
    },
    unwatchSpy,
    readTextSpy,
    openWithJournalSpy,
    checkJournalSpy,
    recoverJournalSpy,
    discardJournalSpy,
    projectJsonSpy,
    saveProjectSpy,
    seekSpy,
    stopSpy,
  }
}

describe('external project sync', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mockJournalStatus = {
      exists: false,
      recoverable: false,
      baseRevision: 0,
      entryCount: 0,
      ignoredTruncatedTail: false,
    }
    const initial = makeProject(1, [makeClip('clip-a', 0, 120)])
    diskProjectJson = JSON.stringify(initial)

    useSessionStore.getState().resetSession()
    useCompositionNavigationStore.getState().resetToRoot()
    useCompositionsStore.getState().setCompositions([])
    useSequencesStore.getState().reset()
    useProjectStore.getState().setCurrentProject(initial)
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([makeClip('clip-a', 0, 120)])
    useTimelineSettingsStore.getState().setTimelineLoading(false)
    useTimelineSettingsStore.getState().setScrollPosition(120)
    useTimelineSettingsStore.getState().markClean()
    useZoomStore.getState().setZoomLevel(2)
    usePlaybackStore.getState().pause()
    usePlaybackStore.getState().setCurrentFrame(50)
    useSelectionStore.getState().clearSelection()
    usePreviewBridgeStore.getState().setRequestRedraw(null)
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: null })
    clearPersistedProjectRevision(PROJECT_ID)
  })

  afterEach(() => {
    clearPersistedProjectRevision(PROJECT_ID)
    usePreviewBridgeStore.getState().setRequestRedraw(null)
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: null })
  })

  it('reloads timeline stores, preserves view state, reopens session without stale journal replay, and re-seeks viewport on clean external bump', async () => {
    const harness = installMockHost(1)
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    usePlaybackStore.getState().play()
    usePlaybackStore.getState().setCurrentFrame(80)
    useSelectionStore.getState().selectItems(['clip-a'])

    mockJournalStatus = {
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 4,
      ignoredTruncatedTail: false,
    }

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(
      makeProject(3, [makeClip('clip-a', 0, 20), makeClip('clip-b', 20, 20)]),
    )

    harness.emitDiskChange()
    await vi.waitFor(() => {
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a', 'clip-b'])
    })

    expect(harness.readTextSpy).toHaveBeenCalledWith(`projects/${PROJECT_ID}/project.json`)
    expect(harness.checkJournalSpy).not.toHaveBeenCalled()
    expect(harness.openWithJournalSpy).toHaveBeenCalledTimes(1)
    expect(useSessionStore.getState().revision).toBe(3)
    expect(useSessionStore.getState().pendingRecovery).toBeNull()
    expect(usePlaybackStore.getState().isPlaying).toBe(false)
    expect(harness.stopSpy).toHaveBeenCalledTimes(1)
    expect(usePlaybackStore.getState().currentFrame).toBe(39)
    expect(useZoomStore.getState().level).toBe(2)
    expect(useTimelineSettingsStore.getState().scrollPosition).toBe(120)
    expect(useSelectionStore.getState().selectedItemIds).toEqual(['clip-a'])
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)
    expect(harness.seekSpy).toHaveBeenCalledWith(39)

    controller.dispose()
    expect(harness.unwatchSpy).toHaveBeenCalledTimes(1)
  })

  it('suppresses self-writes from saveTimeline without triggering a reload loop', async () => {
    const harness = installMockHost(1, 4)
    useSessionStore.setState({ sessionOpen: true, revision: 4 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()

    const originalSave = harness.saveProjectSpy.getMockImplementation() as (
      dest: string,
      uiMeta?: string,
      expected?: number,
    ) => Promise<number>
    harness.saveProjectSpy.mockImplementation(async (dest, uiMeta, expected) => {
      const rev = await originalSave(dest, uiMeta, expected)
      harness.emitDiskChange()
      return rev
    })

    const reloadSpy = vi.fn(reloadTimelineFromExternalProject)
    const controller = createExternalProjectSyncController(PROJECT_ID, {
      reloadProject: reloadSpy,
      sleep: async () => undefined,
    })

    await saveTimeline(PROJECT_ID)
    await controller.triggerCheck()

    expect(reloadSpy).not.toHaveBeenCalled()
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')

    controller.dispose()
  })

  it('defers reload during active drag/transaction and flushes once interaction ends cleanly', async () => {
    const harness = installMockHost(1)
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    useSessionStore.getState().beginTransaction()
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-drag-after', 0, 90)]))

    harness.emitDiskChange()
    await new Promise((resolve) => setTimeout(resolve, 20))

    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a'])
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()

    useSessionStore.getState().cancelTransaction()
    await vi.waitFor(() => {
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-drag-after'])
    })
    expect(useSessionStore.getState().revision).toBe(2)
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')

    controller.dispose()
  })

  it('detects dirty-state conflict even when local session revision exceeds disk revision, blocks autosave clobbering, and resolves via reload or explicit overwrite', async () => {
    const harness = installMockHost(1, 5)
    useSessionStore.setState({ sessionOpen: true, revision: 5 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-external', 0, 60)]))
    await controller.triggerCheck()

    const state = useExternalProjectSyncStore.getState()
    expect(state).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 2,
      localBaseRevision: 1,
      dismissed: false,
    })
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a'])

    const html = renderToStaticMarkup(
      <ExternalProjectConflictBanner
        diskRevision={state.status === 'conflict' ? state.diskRevision : 0}
        busy={false}
        onReload={() => {}}
        onKeepLocal={() => {}}
        onDismiss={() => {}}
      />,
    )
    expect(html).toContain('data-testid="external-project-conflict-notice"')
    expect(html).toContain('editor.externalSync.reloadFromDisk')
    expect(html).toContain('editor.externalSync.keepLocalAndSave')
    expect(html).toContain('&quot;revision&quot;:2')

    await expect(runProjectSave(PROJECT_ID, { fromAutoSave: true })).rejects.toBeInstanceOf(
      RevisionConflictError,
    )
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(2)

    useSessionStore.setState({ sessionOpen: false })
    updateProjectMock.mockClear()
    await expect(saveTimeline(PROJECT_ID)).rejects.toBeInstanceOf(RevisionConflictError)
    expect(updateProjectMock).not.toHaveBeenCalled()
    useSessionStore.setState({ sessionOpen: true })

    await keepLocalEditsAndSave(PROJECT_ID, { sleep: async () => undefined })
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(5)

    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(8, [makeClip('clip-external-2', 0, 75)]))
    await controller.triggerCheck()
    expect(useExternalProjectSyncStore.getState().status).toBe('conflict')

    const reloaded = await reloadExternalProjectNow(PROJECT_ID, { sleep: async () => undefined })
    expect(reloaded).toBe(true)
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-external-2'])
    expect(useSessionStore.getState().revision).toBe(8)
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')

    controller.dispose()
  })

  it('ignores stale crash-recovery journal entries when disk project.json jumped ahead of journal baseRevision', async () => {
    const harness = installMockHost(1)
    mockJournalStatus = {
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 3,
      ignoredTruncatedTail: false,
    }

    const newerDoc = makeProject(5, [makeClip('clip-newer', 0, 90)])
    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        newerDoc as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )

    expect(harness.checkJournalSpy).toHaveBeenCalledTimes(1)
    expect(useSessionStore.getState().pendingRecovery).toBeNull()
    expect(useSessionStore.getState().divergentJournal).toMatchObject({
      projectId: PROJECT_ID,
      backupPath: `/tmp/ws/projects/${PROJECT_ID}/session.journal.conflict-r1.ndjson`,
      baseRevision: 1,
      diskRevision: 5,
      entryCount: 3,
      dismissed: false,
    })
    expect(useSessionStore.getState().sessionOpen).toBe(true)
    expect(useSessionStore.getState().revision).toBe(5)
    expect(harness.openWithJournalSpy).toHaveBeenCalledTimes(1)
  })

  it('recovers a preserved divergent journal into a standalone copy without leaking external fields or discarding another project backup', async () => {
    const harness = installMockHost(5)
    const recoveredDoc = {
      ...makeProject(1, [makeClip('clip-unsaved-local', 0, 45)]),
      media: { m1: '/recovered/clip.mp4' },
    }
    const recoverSnapshotSpy = vi.fn(async () => JSON.stringify(recoveredDoc))
    window.editorHost!.session!.recoverJournalSnapshot = recoverSnapshotSpy

    const diskDoc: Project = {
      ...makeProject(5, [makeClip('clip-external-v5', 0, 90)]),
      metadata: {
        width: 1920,
        height: 1080,
        fps: 30,
        backgroundColor: '#000000',
        workingFormat: 'float32',
        colorManagement: {
          config: 'aces-1.3',
          workingSpace: 'ACEScg',
          display: 'sRGB',
          view: 'ACES 1.0 - SDR Video',
        },
      } as Project['metadata'],
      timeline: {
        ...makeProject(5, [makeClip('clip-external-v5', 0, 90)]).timeline!,
        masterBusDb: -6,
        busAudioEq: { enabled: true, bands: [] } as never,
      },
      media: { m5: '/external/v5.mp4' },
    }
    diskProjectJson = JSON.stringify(diskDoc)
    mockJournalStatus = {
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 2,
      ignoredTruncatedTail: false,
      divergentBackupPath: `/tmp/ws/projects/${PROJECT_ID}/session.journal.conflict-r1.ndjson`,
      divergentBaseRevision: 1,
      divergentEntryCount: 2,
    }

    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        diskDoc as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )

    // Suspend createProject so we can simulate switching to Project B mid-recovery.
    let releaseCreate: ((p: Project) => void) | null = null
    let savedCopy: Project | null = null
    createProjectMock.mockImplementationOnce(async (project: Project) => {
      savedCopy = project
      return await new Promise<Project>((resolve) => {
        releaseCreate = resolve
      })
    })
    harness.discardJournalSpy.mockClear()

    const savePromise = saveDivergentJournalAsCopy(PROJECT_ID, 'Recovered')
    for (let i = 0; i < 20 && !releaseCreate; i += 1) {
      await Promise.resolve()
    }
    expect(releaseCreate).not.toBeNull()

    // User switches to Project B (which has its own divergent backup) while Project A copy is writing.
    useSessionStore.setState({
      activeJournalPath: '/tmp/ws/projects/proj-b/session.journal.ndjson',
      divergentJournal: {
        projectId: 'proj-b',
        backupPath: '/tmp/ws/projects/proj-b/session.journal.conflict-r2.ndjson',
        baseRevision: 2,
        diskRevision: 7,
        entryCount: 4,
        dismissed: false,
      },
    })

    releaseCreate!(savedCopy!)
    const copy = await savePromise
    expect(copy).not.toBeNull()
    expect(copy?.id).not.toBe(PROJECT_ID)
    expect(copy?.name).toContain('(Recovered)')
    expect(copy?.timeline?.items.map((item) => item.id)).toEqual(['clip-unsaved-local'])
    // Must preserve parsed.media and MUST NOT leak external v5 workingFormat / colorManagement / audio bus state.
    expect(copy?.media).toEqual({ m1: '/recovered/clip.mp4' })
    expect((copy?.metadata as unknown as Record<string, unknown>)?.workingFormat).toBeUndefined()
    expect((copy?.metadata as unknown as Record<string, unknown>)?.colorManagement).toBeUndefined()
    expect(copy?.timeline?.masterBusDb).toBeUndefined()
    expect(copy?.timeline?.busAudioEq).toBeUndefined()
    // Must discard ONLY Project A's backup path and leave Project B's divergentJournal untouched!
    expect(harness.discardJournalSpy).toHaveBeenCalledTimes(1)
    expect(harness.discardJournalSpy).toHaveBeenCalledWith(
      `/tmp/ws/projects/${PROJECT_ID}/session.journal.conflict-r1.ndjson`,
    )
    expect(useSessionStore.getState().divergentJournal).toMatchObject({
      projectId: 'proj-b',
      backupPath: '/tmp/ws/projects/proj-b/session.journal.conflict-r2.ndjson',
    })
  })

  it('aborts an in-flight automatic external reload when a local edit starts during async hydration', async () => {
    installMockHost(1)
    const baseProject = makeProject(1, [makeClip('clip-a', 0, 100)])
    diskProjectJson = JSON.stringify(baseProject)
    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        baseProject as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([makeClip('clip-a', 0, 100)])
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markClean()

    // Keep engine session's projectJson separate from the external diskProjectJson update so
    // the local split projects [clip-a (0..50), clip-b (50..100)] while disk holds clip-external.
    let engineJson = JSON.stringify(baseProject)
    window.editorHost!.session!.projectJson = vi.fn(async () => engineJson)
    window.editorHost!.session!.applyCommand = vi.fn(async () => {
      engineJson = JSON.stringify(
        makeProject(2, [makeClip('clip-a', 0, 50), makeClip('clip-b', 50, 50)]),
      )
      return {
        revision: 2,
        command: 'splitItems',
        compositionId: null,
        changes: [],
        affectedItemIds: ['clip-a', 'clip-b'],
        affectedFrameRanges: [],
      }
    })

    // Suspend resolvePath during reloadTimelineFromExternalProject to simulate async reload I/O.
    let releaseResolvePath: ((p: string) => void) | null = null
    const origResolvePath = window.editorHost!.workspace!.resolvePath
    window.editorHost!.workspace!.resolvePath = vi.fn(async (rel: string) => {
      if (rel.endsWith('session.journal.ndjson')) {
        return await new Promise<string>((resolve) => {
          releaseResolvePath = resolve
        })
      }
      return origResolvePath(rel)
    })

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-external', 0, 80)]))
    const checkPromise = controller.triggerCheck()

    for (let i = 0; i < 20 && !releaseResolvePath; i += 1) {
      await Promise.resolve()
    }
    expect(releaseResolvePath).not.toBeNull()

    // While the automatic external reload is suspended before committing stores, a local split runs.
    const editPromise = useSessionStore
      .getState()
      .dispatchCommand(
        { op: 'splitItems', cuts: [{ itemId: 'clip-a', frame: 50, newItemId: 'clip-b' }] },
        { type: 'SPLIT_ITEM' },
        undefined,
        undefined,
        undefined,
        () => {
          useTimelineSettingsStore.getState().markDirty()
        },
        undefined,
        undefined,
        false,
      )
    await editPromise
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
    expect(useSessionStore.getState().undoDepth).toBe(1)

    // Resume the suspended external reload; it must abort without overwriting items, isDirty, or undo history.
    releaseResolvePath!(`/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`)
    await checkPromise

    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
    expect(useSessionStore.getState().undoDepth).toBe(1)
    expect(useItemsStore.getState().itemById['clip-a']?.durationInFrames).toBe(50)
    expect(useItemsStore.getState().itemById['clip-b']?.from).toBe(50)
    expect(useItemsStore.getState().itemById['clip-external']).toBeUndefined()
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 2,
    })
    controller.dispose()
  })

  it('aborts an in-flight automatic external reload when a keyframe drag transaction starts during async hydration', async () => {
    installMockHost(1)
    const baseProject = makeProject(1, [makeClip('clip-a', 0, 100)])
    diskProjectJson = JSON.stringify(baseProject)
    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        baseProject as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )
    useItemsStore.getState().setTracks([makeTrack()])
    useItemsStore.getState().setItems([makeClip('clip-a', 0, 100)])
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markClean()

    let releaseResolvePath: ((p: string) => void) | null = null
    const origResolvePath = window.editorHost!.workspace!.resolvePath
    window.editorHost!.workspace!.resolvePath = vi.fn(async (rel: string) => {
      if (rel.endsWith('session.journal.ndjson')) {
        return await new Promise<string>((resolve) => {
          releaseResolvePath = resolve
        })
      }
      return origResolvePath(rel)
    })

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-external', 0, 80)]))
    const checkPromise = controller.triggerCheck()
    for (let i = 0; i < 20 && !releaseResolvePath; i += 1) {
      await Promise.resolve()
    }
    expect(releaseResolvePath).not.toBeNull()

    // Start an interactive keyframe drag transaction (beginTransaction, isDirty still false).
    useSessionStore.getState().beginTransaction()
    useItemsStore.getState()._updateItem('clip-a', { from: 23 })

    releaseResolvePath!(`/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`)
    await checkPromise

    // Reload must have aborted and deferred without overwriting the active transaction preview!
    expect(useSessionStore.getState().transactionDepth).toBe(1)
    expect(useItemsStore.getState().itemById['clip-a']?.from).toBe(23)
    expect(useItemsStore.getState().itemById['clip-external']).toBeUndefined()
    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')

    useSessionStore.getState().cancelTransaction()
    controller.dispose()
  })

  it('defers external reload while a non-optimistic command is pending and transitions to conflict once it marks dirty', async () => {
    const harness = installMockHost(1)
    const baseProject = makeProject(1, [makeClip('clip-a', 0, 100)])
    diskProjectJson = JSON.stringify(baseProject)
    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        baseProject as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markClean()

    let releaseCommand: (() => void) | null = null
    const sessionBridge = window.editorHost!.session!
    vi.spyOn(sessionBridge, 'applyCommand').mockImplementationOnce(async () => {
      await new Promise<void>((resolve) => {
        releaseCommand = resolve
      })
      return {
        revision: 2,
        command: 'splitItems',
        compositionId: null,
        changes: [],
        affectedItemIds: ['clip-a'],
        affectedFrameRanges: [],
      }
    })

    const reloadSpy = vi.fn(async () => 2)
    const controller = createExternalProjectSyncController(PROJECT_ID, {
      reloadProject: reloadSpy,
      sleep: async () => undefined,
    })

    // Non-optimistic split command is queued while isDirty is still false.
    const pendingSplit = useSessionStore
      .getState()
      .dispatchCommand(
        { op: 'splitItems', cuts: [{ itemId: 'clip-a', frame: 50, newItemId: 'clip-b' }] },
        { type: 'SPLIT_ITEM' },
        undefined,
        undefined,
        undefined,
        () => {
          useTimelineSettingsStore.getState().markDirty()
        },
        undefined,
        undefined,
        false,
      )
    expect(useSessionStore.getState().hasPendingBridgeTasks).toBe(true)
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)

    // External writer advances project.json to revision 2 while the split is still in flight.
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-external', 0, 80)]))
    await controller.triggerCheck()
    expect(reloadSpy).not.toHaveBeenCalled()
    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')

    // Once the split commits and marks dirty, the deferred check must transition to conflict, not reload.
    for (let i = 0; i < 20 && !releaseCommand; i += 1) {
      await Promise.resolve()
    }
    expect(releaseCommand).not.toBeNull()
    releaseCommand!()
    await pendingSplit
    await useSessionStore.getState().flush()
    for (let i = 0; i < 20 && useExternalProjectSyncStore.getState().status !== 'conflict'; i += 1) {
      await Promise.resolve()
    }

    expect(useSessionStore.getState().hasPendingBridgeTasks).toBe(false)
    expect(reloadSpy).not.toHaveBeenCalled()
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 2,
    })
    expect(harness.openWithJournalSpy).toHaveBeenCalledTimes(1)
    controller.dispose()
  })

  it('preserves active composition when it still exists after external reload', async () => {
    const harness = installMockHost(1)
    const compBefore = {
      id: 'comp-title',
      name: 'Title Comp',
      editorKind: 'composite-2d' as const,
      tracks: [makeTrack('comp-t1')],
      items: [makeClip('comp-clip-1', 0, 50)],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 90,
    }
    const baseProject = makeProject(1, [makeClip('clip-a', 0, 120)], {
      timeline: {
        tracks: [makeTrack()],
        items: [makeClip('clip-a', 0, 120)],
        transitions: [],
        keyframes: [],
        markers: [],
        scrollPosition: 0,
        zoomLevel: 1,
        currentFrame: 0,
        compositions: [compBefore],
      },
    })
    diskProjectJson = JSON.stringify(baseProject)
    useCompositionsStore.getState().setCompositions([compBefore])
    useCompositionNavigationStore.getState().enterComposition('comp-title', 'Title Comp')
    usePlaybackStore.getState().setCurrentFrame(25)
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)

    const compAfter = {
      ...compBefore,
      items: [makeClip('comp-clip-1', 0, 50), makeClip('comp-clip-2', 50, 30)],
    }
    const updatedProject = makeProject(2, [makeClip('clip-a', 0, 120)], {
      timeline: {
        tracks: [makeTrack()],
        items: [makeClip('clip-a', 0, 120)],
        transitions: [],
        keyframes: [],
        markers: [],
        scrollPosition: 0,
        zoomLevel: 1,
        currentFrame: 0,
        compositions: [compAfter],
      },
    })
    diskProjectJson = JSON.stringify(updatedProject)

    const redrawSpy = vi.fn()
    usePreviewBridgeStore.getState().setRequestRedraw(redrawSpy)

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })
    await controller.triggerCheck()

    expect(useCompositionNavigationStore.getState().activeCompositionId).toBe('comp-title')
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['comp-clip-1', 'comp-clip-2'])
    expect(usePlaybackStore.getState().currentFrame).toBe(25)
    expect(redrawSpy).toHaveBeenCalledTimes(1)
    expect(harness.seekSpy).not.toHaveBeenCalled()

    controller.dispose()
  })

  it('retries transient unreadable JSON reads without corrupting state and covers pure sync decision matrix', async () => {
    let calls = 0
    const project = await readExternalProjectFromDisk(
      PROJECT_ID,
      async () => {
        calls += 1
        if (calls === 1) return '{"id":"proj-sync-1"'
        return JSON.stringify(makeProject(4, []))
      },
      async () => undefined,
    )
    expect(calls).toBe(2)
    expect(project?.revision).toBe(4)

    expect(
      decideExternalDiskSync({
        diskRevision: 3,
        localBaseRevision: 3,
        sessionRevision: 3,
        isDirty: false,
        isBusy: false,
      }),
    ).toEqual({ action: 'ignore' })
    expect(
      decideExternalDiskSync({
        diskRevision: 4,
        localBaseRevision: 3,
        sessionRevision: 3,
        isDirty: false,
        isBusy: true,
      }),
    ).toEqual({ action: 'defer' })
  })

  it('reclassifies plain contextBridge-cloned RevisionConflictError from saveProject across runProjectSave, autosave, and keepLocalEditsAndSave', async () => {
    const harness = installMockHost(1, 4)
    useSessionStore.setState({ sessionOpen: true, revision: 4 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-disk-2', 0, 60)]))

    harness.saveProjectSpy.mockRejectedValueOnce(
      new Error(
        'revision conflict: expected 1, found 2 ({"code":"revisionConflict","expected":1,"actual":2})',
      ),
    )

    const errorToast = vi.spyOn(toast, 'error').mockImplementation(() => '' as never)
    try {
      let caught: unknown
      try {
        await runProjectSave(PROJECT_ID, { fromAutoSave: true })
      } catch (err) {
        caught = err
      }
      expect(isRevisionConflictError(caught)).toBe(true)
      expect((caught as RevisionConflictError).expected).toBe(1)
      expect((caught as RevisionConflictError).actual).toBe(2)
      expect(useExternalProjectSyncStore.getState()).toMatchObject({
        status: 'conflict',
        projectId: PROJECT_ID,
        diskRevision: 2,
        localBaseRevision: 1,
        dismissed: false,
      })
      expect(errorToast).not.toHaveBeenCalled()

      harness.saveProjectSpy.mockRejectedValueOnce(
        new Error(
          'revision conflict: expected 1, found 2 ({"code":"revisionConflict","expected":1,"actual":2})',
        ),
      )
      await runAutoSaveAttempt(() => runProjectSave(PROJECT_ID, { fromAutoSave: true }), 1)
      expect(errorToast).not.toHaveBeenCalled()

      harness.saveProjectSpy.mockRejectedValueOnce(
        new Error(
          'revision conflict: expected 2, found 3 ({"code":"revisionConflict","expected":2,"actual":3})',
        ),
      )
      let secondConflict: unknown
      try {
        await keepLocalEditsAndSave(PROJECT_ID, { sleep: async () => undefined })
      } catch (err) {
        secondConflict = err
      }
      expect(isRevisionConflictError(secondConflict)).toBe(true)
      expect((secondConflict as RevisionConflictError).expected).toBe(2)
      expect((secondConflict as RevisionConflictError).actual).toBe(3)
      expect(useExternalProjectSyncStore.getState()).toMatchObject({
        status: 'conflict',
        projectId: PROJECT_ID,
        diskRevision: 3,
        localBaseRevision: 2,
        dismissed: false,
      })
    } finally {
      errorToast.mockRestore()
    }
  })

  it('never runs concurrent reloads when watcher events arrive during reloadExternalProjectNow or mid-reload bursts', async () => {
    const harness = installMockHost(1, 5)
    useSessionStore.setState({ sessionOpen: true, revision: 5 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 2, 1)
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-rev-2', 0, 40)]))

    let activeReloads = 0
    let maxConcurrentReloads = 0
    const reloadedRevisions: number[] = []
    let releaseFirstGate: (() => void) | null = null
    let enteredFirstGate: (() => void) | null = null
    const firstGateEntered = new Promise<void>((resolve) => {
      enteredFirstGate = resolve
    })
    let gatedOnce = false

    const gatedReload = async (projectId: string, project: Project): Promise<number> => {
      activeReloads += 1
      maxConcurrentReloads = Math.max(maxConcurrentReloads, activeReloads)
      reloadedRevisions.push(project.revision ?? 1)
      try {
        if (!gatedOnce) {
          gatedOnce = true
          enteredFirstGate?.()
          await new Promise<void>((resolve) => {
            releaseFirstGate = resolve
          })
        }
        return await reloadTimelineFromExternalProject(projectId, project)
      } finally {
        activeReloads -= 1
      }
    }

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      reloadProject: gatedReload,
      sleep: async () => undefined,
    })

    const manualReload = reloadExternalProjectNow(PROJECT_ID, {
      reloadProject: gatedReload,
      sleep: async () => undefined,
    })
    await firstGateEntered
    expect(useExternalProjectSyncStore.getState().status).toBe('reloading')

    diskProjectJson = JSON.stringify(makeProject(3, [makeClip('clip-rev-3', 0, 45)]))
    harness.emitDiskChange()
    harness.emitDiskChange()
    await new Promise((resolve) => setTimeout(resolve, 25))

    expect(activeReloads).toBe(1)
    expect(maxConcurrentReloads).toBe(1)
    expect(useExternalProjectSyncStore.getState().status).toBe('reloading')

    releaseFirstGate!()
    expect(await manualReload).toBe(true)

    await vi.waitFor(() => {
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-rev-3'])
    })
    expect(reloadedRevisions).toEqual([2, 3])
    expect(maxConcurrentReloads).toBe(1)
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')
    controller.dispose()
    setLastPersistedProjectRevision(PROJECT_ID, 3)

    let releaseBurstGate: (() => void) | null = null
    let enteredBurstGate: (() => void) | null = null
    const burstGateEntered = new Promise<void>((resolve) => {
      enteredBurstGate = resolve
    })
    let burstGatedOnce = false

    const burstController = createExternalProjectSyncController(PROJECT_ID, {
      reloadProject: async (projectId, project) => {
        activeReloads += 1
        maxConcurrentReloads = Math.max(maxConcurrentReloads, activeReloads)
        reloadedRevisions.push(project.revision ?? 1)
        try {
          if (!burstGatedOnce) {
            burstGatedOnce = true
            enteredBurstGate?.()
            await new Promise<void>((resolve) => {
              releaseBurstGate = resolve
            })
          }
          return await reloadTimelineFromExternalProject(projectId, project)
        } finally {
          activeReloads -= 1
        }
      },
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(4, [makeClip('clip-rev-4', 0, 50)]))
    const firstAuto = burstController.triggerCheck()
    await burstGateEntered
    expect(useExternalProjectSyncStore.getState().status).toBe('reloading')

    diskProjectJson = JSON.stringify(makeProject(5, [makeClip('clip-rev-5', 0, 55)]))
    const mid1 = burstController.triggerCheck()
    diskProjectJson = JSON.stringify(makeProject(6, [makeClip('clip-rev-6', 0, 60)]))
    const mid2 = burstController.triggerCheck()
    await new Promise((resolve) => setTimeout(resolve, 25))

    expect(activeReloads).toBe(1)
    expect(maxConcurrentReloads).toBe(1)
    expect(useExternalProjectSyncStore.getState().status).toBe('reloading')

    releaseBurstGate!()
    await Promise.all([firstAuto, mid1, mid2])

    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-rev-6'])
    expect(reloadedRevisions).toEqual([2, 3, 4, 6])
    expect(maxConcurrentReloads).toBe(1)
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')

    burstController.dispose()
  })

  it('defers external reloads while crash recovery is pending and resumes cleanly after recover or discard', async () => {
    const harness = installMockHost(1)
    mockJournalStatus = {
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 3,
      ignoredTruncatedTail: false,
    }
    const baseDoc = makeProject(1, [makeClip('clip-a', 0, 120)])
    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        baseDoc as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    expect(useSessionStore.getState().pendingRecovery).not.toBeNull()

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-external', 0, 60)]))
    harness.emitDiskChange()
    await new Promise((resolve) => setTimeout(resolve, 25))

    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useSessionStore.getState().pendingRecovery).not.toBeNull()
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a'])

    const recoveredDoc = makeProject(4, [makeClip('clip-recovered', 0, 90)])
    harness.recoverJournalSpy.mockResolvedValueOnce(4)
    harness.projectJsonSpy.mockResolvedValueOnce(JSON.stringify(recoveredDoc))
    await useSessionStore.getState().recoverPendingJournal()

    await vi.waitFor(() => {
      expect(useExternalProjectSyncStore.getState()).toMatchObject({
        status: 'conflict',
        projectId: PROJECT_ID,
        diskRevision: 2,
        localBaseRevision: 1,
        dismissed: false,
      })
    })
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-recovered'])
    controller.dispose()

    useTimelineSettingsStore.getState().markClean()
    useItemsStore.getState().setItems([makeClip('clip-a', 0, 120)])
    diskProjectJson = JSON.stringify(baseDoc)
    harness.openWithJournalSpy.mockClear()
    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        baseDoc as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    expect(useSessionStore.getState().pendingRecovery).not.toBeNull()

    const discardController = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-external-discard', 0, 70)]))
    harness.emitDiskChange()
    await new Promise((resolve) => setTimeout(resolve, 25))

    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()

    await useSessionStore.getState().discardPendingJournal()
    await vi.waitFor(() => {
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-external-discard'])
    })
    expect(harness.discardJournalSpy).toHaveBeenCalledTimes(1)
    expect(useSessionStore.getState().revision).toBe(2)
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')

    discardController.dispose()
  })

  it('preserves undo stack without reopening when sessionRevision exceeds diskRevision, and clears history while preventing silent overwrite when reopening is required', async () => {
    const harnessHigh = installMockHost(1, 5)
    useSessionStore.setState({
      sessionOpen: true,
      revision: 5,
      undoEntries: [{ command: { type: 'MOVE_ITEM', payload: {} }, timestamp: 1 } as never],
      undoDepth: 1,
      canUndo: true,
    })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-disk-2', 0, 50)]))

    await keepLocalEditsAndSave(PROJECT_ID, { sleep: async () => undefined })
    expect(harnessHigh.openWithJournalSpy).not.toHaveBeenCalled()
    expect(harnessHigh.saveProjectSpy).toHaveBeenCalledWith(
      `/tmp/ws/projects/${PROJECT_ID}/project.json`,
      expect.any(String),
      2,
    )
    expect(useSessionStore.getState().undoDepth).toBe(1)
    expect(useSessionStore.getState().canUndo).toBe(true)
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(5)

    const harnessLow = installMockHost(1, 2)
    useSessionStore.setState({
      sessionOpen: true,
      revision: 2,
      undoEntries: [{ command: { type: 'MOVE_ITEM', payload: {} }, timestamp: 1 } as never],
      undoDepth: 1,
      canUndo: true,
    })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(5, [makeClip('clip-disk-5', 0, 50)]))

    const baseOpen = harnessLow.openWithJournalSpy.getMockImplementation() as (
      json: string,
    ) => Promise<number>
    harnessLow.openWithJournalSpy.mockImplementationOnce(async (json: string) => {
      const rev = await baseOpen(json)
      diskProjectJson = JSON.stringify(makeProject(6, [makeClip('clip-concurrent-6', 0, 60)]))
      return rev
    })

    await expect(
      keepLocalEditsAndSave(PROJECT_ID, { sleep: async () => undefined }),
    ).rejects.toBeInstanceOf(RevisionConflictError)
    expect(harnessLow.openWithJournalSpy).toHaveBeenCalledTimes(1)
    expect(useSessionStore.getState().undoDepth).toBe(0)
    expect(useSessionStore.getState().canUndo).toBe(false)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 6,
      localBaseRevision: 5,
      dismissed: false,
    })

    useExternalProjectSyncStore.getState().dismissConflict(PROJECT_ID)
    await expect(saveTimeline(PROJECT_ID)).rejects.toBeInstanceOf(RevisionConflictError)
    expect(harnessLow.saveProjectSpy).toHaveBeenLastCalledWith(
      `/tmp/ws/projects/${PROJECT_ID}/project.json`,
      expect.any(String),
      1,
    )
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(6)
    expect((JSON.parse(diskProjectJson) as Project).timeline?.items.map((i) => i.id)).toEqual([
      'clip-concurrent-6',
    ])
  })

  it('returns to Main Timeline instead of entering a surviving nested comp when an external edit deletes the active top-level sequence', async () => {
    installMockHost(1)
    const nestedComp = {
      id: 'comp-nested',
      name: 'Nested Comp',
      editorKind: 'composite-2d' as const,
      tracks: [makeTrack('nested-t1')],
      items: [makeClip('nested-clip', 0, 30)],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 60,
    }
    const topSeq = {
      id: 'seq-top',
      name: 'Top Sequence',
      editorKind: 'sequence' as const,
      tracks: [makeTrack('seq-t1')],
      items: [],
      transitions: [],
      keyframes: [],
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 90,
    }
    useCompositionsStore.getState().setCompositions([topSeq, nestedComp])
    useSequencesStore.getState().setTopLevelSequenceIds(['seq-top'])
    useCompositionNavigationStore.getState().switchToSequence('seq-top')
    useCompositionNavigationStore.getState().enterComposition('comp-nested', 'Nested Comp')
    expect(useCompositionNavigationStore.getState().breadcrumbs.map((b) => b.compositionId)).toEqual([
      'seq-top',
      'comp-nested',
    ])

    const updatedProject = makeProject(2, [makeClip('clip-root', 0, 100)], {
      timeline: {
        tracks: [makeTrack()],
        items: [makeClip('clip-root', 0, 100)],
        transitions: [],
        keyframes: [],
        markers: [],
        scrollPosition: 0,
        zoomLevel: 1,
        currentFrame: 0,
        compositions: [nestedComp],
        topLevelSequenceIds: [],
      },
    })
    diskProjectJson = JSON.stringify(updatedProject)

    await reloadTimelineFromExternalProject(PROJECT_ID, updatedProject)

    expect(useCompositionNavigationStore.getState().activeCompositionId).toBeNull()
    expect(useCompositionNavigationStore.getState().breadcrumbs.map((b) => b.compositionId)).toEqual([
      null,
    ])
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-root'])
  })

  it('restores conflict state when reloadExternalProjectNow fails so autosave stays paused', async () => {
    installMockHost(1)
    diskProjectJson = JSON.stringify(makeProject(4, [makeClip('clip-rev-4', 0, 40)]))
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 4, 1)

    await expect(
      reloadExternalProjectNow(PROJECT_ID, {
        reloadProject: async () => {
          throw new Error('reload exploded')
        },
        sleep: async () => undefined,
      }),
    ).rejects.toThrow('reload exploded')

    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 4,
      localBaseRevision: 1,
      dismissed: false,
    })
  })
})
