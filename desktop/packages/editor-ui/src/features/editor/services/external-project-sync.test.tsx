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

const updateProjectMock = vi.fn(
  async (
    _id: string,
    updates: Partial<Project>,
    options?: { readonly expectedBaseRevision?: number },
  ) => {
    const current = JSON.parse(diskProjectJson) as Project
    if (
      options?.expectedBaseRevision !== undefined &&
      (current.revision ?? 1) !== options.expectedBaseRevision
    ) {
      throw new RevisionConflictError(
        `revision conflict: expected ${options.expectedBaseRevision}, found ${current.revision ?? 1}`,
        { expected: options.expectedBaseRevision, actual: current.revision ?? 1 },
      )
    }
    const next = { ...current, ...updates }
    diskProjectJson = JSON.stringify(next)
    return next
  },
)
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
    updateProject: (
      id: string,
      updates: Partial<Project>,
      options?: { readonly expectedBaseRevision?: number },
    ) => updateProjectMock(id, updates, options),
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
  getLastPersistedProjectRevision,
  reloadTimelineFromExternalProject,
  saveTimeline,
  setLastPersistedProjectRevision,
  TimelineSaveAbortedError,
  useCompositionsStore,
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
  useTimelineSettingsStore,
  type ReloadExternalProjectResult,
} from '@/features/editor/deps/timeline-store'
import { useProjectStore } from '@/features/editor/deps/projects'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { useZoomStore } from '@/features/timeline/stores/zoom-store'
import {
  createExternalProjectSyncController,
  decideExternalDiskSync,
  isEditorBusyForExternalSync,
  copyConflictVersion,
  keepLocalEditsAndSave,
  readExternalProjectFromDisk,
  reloadExternalProjectNow,
  saveDivergentJournalAsCopy,
  useExternalProjectSyncStore,
} from './external-project-sync'
import {
  ExternalProjectConflictBanner,
  ExternalProjectConflictCollapsedBanner,
  runExternalProjectReload,
} from '../components/external-project-conflict-notice'
import { createSerializedProjectSaver, runProjectSave } from '../components/editor'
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
  resolvePathSpy: ReturnType<typeof vi.fn>
  applyCommandSpy: ReturnType<typeof vi.fn>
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

  // The engine holds the project it opened, whatever is written to the disk later.
  let openedJson: string | null = null
  const openWithJournalSpy = vi.fn(async (projectJson: string) => {
    openedJson = projectJson
    const parsed = JSON.parse(projectJson) as { revision?: number }
    engineRevision = parsed.revision ?? 1
    persistedRevision = engineRevision
    return engineRevision
  })
  const checkJournalSpy = vi.fn(async () => mockJournalStatus)
  const recoverJournalSpy = vi.fn(async () => engineRevision)
  const discardJournalSpy = vi.fn(async () => true)
  const projectJsonSpy = vi.fn(async () => openedJson ?? diskProjectJson)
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

  const resolvePathSpy = vi.fn(async (rel: string) => `/tmp/ws/${rel}`)
  const applyCommandSpy = vi.fn(async () => {
    engineRevision += 1
    return makeDelta(engineRevision, 'mock')
  })

  const mockHost: Partial<HostBridge> = {
    playback: {
      play: vi.fn(),
      stop: stopSpy,
      seek: seekSpy,
    },
    session: {
      applyCommand: applyCommandSpy,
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
      resolvePath: resolvePathSpy,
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
    resolvePathSpy,
    applyCommandSpy,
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
    const notice = vi.spyOn(toast, 'info')
    useSessionStore.setState({ sessionOpen: true, revision: 1, canUndo: true })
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
    // The person did not ask for this reload, and it costs them their undo history.
    await vi.waitFor(() => expect(notice).toHaveBeenCalledTimes(1))
    expect(notice.mock.calls[0]![1]).toHaveProperty('description')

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

    const tx = useSessionStore.getState().openTransaction('test-external-sync')
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-drag-after', 0, 90)]))

    harness.emitDiskChange()
    await new Promise((resolve) => setTimeout(resolve, 20))

    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a'])
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()

    tx.cancel()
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
    expect(reloaded).toBe('reloaded')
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

    // Start an interactive keyframe drag transaction (isDirty still false).
    const tx = useSessionStore.getState().openTransaction('test-external-drag')
    useItemsStore.getState()._updateItem('clip-a', { from: 23 })

    releaseResolvePath!(`/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`)
    await checkPromise

    // Reload must have aborted and deferred without overwriting the active transaction preview!
    expect(useSessionStore.getState().transactionDepth).toBe(1)
    expect(useItemsStore.getState().itemById['clip-a']?.from).toBe(23)
    expect(useItemsStore.getState().itemById['clip-external']).toBeUndefined()
    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')

    tx.cancel()
    controller.dispose()
  })

  it('defers external reload while a non-optimistic command is pending and transitions to conflict once it is stored', async () => {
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

    // A command under way is a change to save, and the check still waits for its answer.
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
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)

    // External writer advances project.json to revision 2 while the split is still in flight.
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-external', 0, 80)]))
    await controller.triggerCheck()
    expect(reloadSpy).not.toHaveBeenCalled()
    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')

    // Once the split commits, the deferred check must transition to conflict, not reload.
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

    const gatedReload = async (
      projectId: string,
      project: Project,
      options?: { readonly allowDiscardDirty?: boolean },
    ): Promise<ReloadExternalProjectResult> => {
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
        return await reloadTimelineFromExternalProject(projectId, project, options)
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
    expect(await manualReload).toBe('reloaded')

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
      reloadProject: async (projectId, project, options) => {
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
          return await reloadTimelineFromExternalProject(projectId, project, options)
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
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 2, 1)

    await keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 2, sleep: async () => undefined })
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
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 5, 1)

    const baseOpen = harnessLow.openWithJournalSpy.getMockImplementation() as (
      json: string,
    ) => Promise<number>
    harnessLow.openWithJournalSpy.mockImplementationOnce(async (json: string) => {
      const rev = await baseOpen(json)
      diskProjectJson = JSON.stringify(makeProject(6, [makeClip('clip-concurrent-6', 0, 60)]))
      return rev
    })

    await expect(
      keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 5, sleep: async () => undefined }),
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
      items: [
        {
          id: 'nested-holder',
          type: 'composition' as const,
          trackId: 'seq-t1',
          from: 0,
          durationInFrames: 60,
          label: 'Nested Comp',
          compositionId: 'comp-nested',
          compositionWidth: 1920,
          compositionHeight: 1080,
        },
      ],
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

  it('keeps a compact persistent conflict strip visible when dismissed so paused auto-save is never hidden', () => {
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 7, 1)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 7,
      dismissed: false,
    })

    useExternalProjectSyncStore.getState().dismissConflict(PROJECT_ID)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 7,
      dismissed: true,
    })
    const collapsedMarkup = renderToStaticMarkup(
      <ExternalProjectConflictCollapsedBanner
        diskRevision={7}
        busy={false}
        onReload={() => {}}
        onKeepLocal={() => {}}
        onReopen={() => {}}
      />,
    )
    expect(collapsedMarkup).toContain('data-testid="external-project-conflict-collapsed"')
    expect(collapsedMarkup).toContain('data-testid="external-project-conflict-reopen"')
    expect(collapsedMarkup).toContain('data-testid="external-project-conflict-collapsed-reload"')
    expect(collapsedMarkup).toContain('data-testid="external-project-conflict-collapsed-keep"')
    expect(collapsedMarkup).toContain('(r7)')

    useExternalProjectSyncStore.getState().reopenConflict(PROJECT_ID)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 7,
      dismissed: false,
    })
  })

  it('aborts in-flight recoverPendingJournal when switching projects mid-recovery', async () => {
    const harness = installMockHost(1)
    mockJournalStatus = {
      exists: true,
      recoverable: true,
      baseRevision: 1,
      entryCount: 2,
      ignoredTruncatedTail: false,
    }
    const projectA = makeProject(1, [makeClip('clip-a', 0, 120)])
    await useSessionStore
      .getState()
      .openSessionForProject(
        PROJECT_ID,
        projectA as never,
        `/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`,
      )
    expect(useSessionStore.getState().pendingRecovery).not.toBeNull()

    let releaseRecover: ((rev: number) => void) | null = null
    harness.recoverJournalSpy.mockImplementationOnce(
      () =>
        new Promise<number>((resolve) => {
          releaseRecover = resolve
        }),
    )

    const recoverPromise = useSessionStore.getState().recoverPendingJournal()
    await vi.waitFor(() => {
      expect(releaseRecover).not.toBeNull()
    })

    // User switches away to Project B before recoverJournal finishes.
    useSessionStore.getState().resetSession()
    useItemsStore.getState().setItems([makeClip('clip-b-active', 0, 80)])

    releaseRecover!(3)
    const result = await recoverPromise

    expect(result).toBeNull()
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-b-active'])
    expect(useSessionStore.getState().sessionOpen).toBe(false)
  })

  it('aborts in-flight external reload across project switch (A -> B and A -> B -> A) without clobbering the active project or journal', async () => {
    const harness = installMockHost(1)
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)

    let releaseResolveA: ((value: string) => void) | null = null
    harness.resolvePathSpy.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          releaseResolveA = resolve
        }),
    )

    const reloadA = reloadTimelineFromExternalProject(
      PROJECT_ID,
      makeProject(2, [makeClip('clip-a-rev2', 0, 50)]),
    )
    await vi.waitFor(() => {
      expect(releaseResolveA).not.toBeNull()
    })

    const projectBId = 'proj-sync-2'
    const projectB = makeProject(7, [makeClip('clip-b-1', 0, 80)], { id: projectBId, name: 'Project B' })
    useSessionStore.getState().resetSession()
    useProjectStore.getState().setCurrentProject(projectB)
    useItemsStore.getState().setItems([makeClip('clip-b-1', 0, 80)])
    useSessionStore.setState({ sessionOpen: true, revision: 7 })
    setLastPersistedProjectRevision(projectBId, 7)

    releaseResolveA!(`/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`)
    await reloadA

    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useProjectStore.getState().currentProject?.id).toBe(projectBId)
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-b-1'])
    expect(useSessionStore.getState().revision).toBe(7)
    expect(getLastPersistedProjectRevision(projectBId)).toBe(7)
    expect(getLastPersistedProjectRevision(PROJECT_ID)).toBe(1)

    const projectA = makeProject(1, [makeClip('clip-a-fresh', 0, 100)])
    useSessionStore.getState().resetSession()
    useProjectStore.getState().setCurrentProject(projectA)
    useItemsStore.getState().setItems([makeClip('clip-a-fresh', 0, 100)])
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)

    let releaseAbaResolve: ((value: string) => void) | null = null
    harness.resolvePathSpy.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          releaseAbaResolve = resolve
        }),
    )

    const staleReloadA = reloadTimelineFromExternalProject(
      PROJECT_ID,
      makeProject(2, [makeClip('clip-a-stale-aba', 0, 40)]),
    )
    await vi.waitFor(() => {
      expect(releaseAbaResolve).not.toBeNull()
    })

    useProjectStore.getState().setCurrentProject(projectB)
    useProjectStore.getState().setCurrentProject(projectA)
    useItemsStore.getState().setItems([makeClip('clip-a-fresh', 0, 100)])

    releaseAbaResolve!(`/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`)
    await staleReloadA

    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a-fresh'])
    expect(getLastPersistedProjectRevision(PROJECT_ID)).toBe(1)
    expect(useTimelineSettingsStore.getState().isTimelineLoading).toBe(false)
    clearPersistedProjectRevision(projectBId)
  })

  it('refuses to overwrite an unconfirmed newer disk revision when clicking Keep my edits & save from a stale conflict banner', async () => {
    const harness = installMockHost(1, 5)
    useSessionStore.setState({
      sessionOpen: true,
      revision: 5,
      undoEntries: [{ command: { type: 'MOVE_ITEM', payload: {} }, timestamp: 1 } as never],
      undoDepth: 1,
      canUndo: true,
    })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()

    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 2, 1)
    diskProjectJson = JSON.stringify(makeProject(3, [makeClip('clip-disk-3', 0, 60)]))

    let caught: unknown
    try {
      await keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 2, sleep: async () => undefined })
    } catch (err) {
      caught = err
    }
    expect(isRevisionConflictError(caught)).toBe(true)
    expect((caught as RevisionConflictError).expected).toBe(2)
    expect((caught as RevisionConflictError).actual).toBe(3)
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(3)
    expect((JSON.parse(diskProjectJson) as Project).timeline?.items.map((i) => i.id)).toEqual([
      'clip-disk-3',
    ])
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 3,
      dismissed: false,
    })

    useExternalProjectSyncStore.getState().dismissConflict(PROJECT_ID)
    const watcherController = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 3, 1)
    useExternalProjectSyncStore.getState().dismissConflict(PROJECT_ID)
    diskProjectJson = JSON.stringify(makeProject(4, [makeClip('clip-disk-4', 0, 60)]))
    await watcherController.triggerCheck()
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 4,
      localBaseRevision: 1,
      dismissed: false,
    })
    watcherController.dispose()
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    diskProjectJson = JSON.stringify(makeProject(3, [makeClip('clip-disk-3', 0, 60)]))

    useSessionStore.setState({
      sessionOpen: true,
      revision: 2,
      undoEntries: [{ command: { type: 'MOVE_ITEM', payload: {} }, timestamp: 1 } as never],
      undoDepth: 1,
      canUndo: true,
    })
    harness.openWithJournalSpy.mockClear()
    await expect(
      keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 2, sleep: async () => undefined }),
    ).rejects.toBeInstanceOf(RevisionConflictError)
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useSessionStore.getState().undoDepth).toBe(1)

    await keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 3, sleep: async () => undefined })
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(4)
    expect(useExternalProjectSyncStore.getState().status).toBe('idle')
  })

  it('treats direct Rust Session commands without isDirty as divergent and defers external sync while applyCommand is in flight', async () => {
    expect(
      decideExternalDiskSync({
        diskRevision: 3,
        localBaseRevision: 1,
        sessionRevision: 2,
        isDirty: false,
        isBusy: false,
        sessionOpen: true,
      }),
    ).toEqual({ action: 'conflict', diskRevision: 3, localBaseRevision: 1 })
    expect(
      decideExternalDiskSync({
        diskRevision: 2,
        localBaseRevision: 1,
        sessionRevision: 2,
        isDirty: false,
        isBusy: false,
        sessionOpen: true,
      }),
    ).toEqual({ action: 'conflict', diskRevision: 2, localBaseRevision: 1 })

    const harness = installMockHost(1, 1)
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markClean()

    let releaseCommand: (() => void) | null = null
    harness.applyCommandSpy.mockImplementationOnce(async () => {
      await new Promise<void>((resolve) => {
        releaseCommand = resolve
      })
      return {
        revision: 2,
        command: 'addCamera',
        compositionId: null,
        changes: ['metadata'],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    })
    harness.projectJsonSpy.mockResolvedValueOnce(
      JSON.stringify(makeProject(2, [makeClip('clip-a', 0, 120)])),
    )

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    const cmdPromise = useSessionStore
      .getState()
      .dispatchCommand(
        {
          op: 'addCamera',
          id: 'cam-1',
          name: 'Camera 1',
          from: 0,
          duration_in_frames: 120,
          mode: 'oneNode',
          focal_length_mm: 50,
          position: [0, 0, -1000],
          point_of_interest: [0, 0, 0],
        } as never,
        { type: 'ADD_CAMERA' },
      )

    await vi.waitFor(() => {
      expect(releaseCommand).not.toBeNull()
    })
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
    expect(useSessionStore.getState().hasPendingBridgeTasks).toBe(true)
    expect(isEditorBusyForExternalSync(PROJECT_ID)).toBe(true)

    diskProjectJson = JSON.stringify(makeProject(3, [makeClip('clip-external-3', 0, 60)]))
    harness.emitDiskChange()
    await new Promise((resolve) => setTimeout(resolve, 25))

    expect(useExternalProjectSyncStore.getState().status).toBe('deferred')
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a'])

    releaseCommand!()
    await cmdPromise

    expect(useSessionStore.getState().hasPendingBridgeTasks).toBe(false)
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
    await vi.waitFor(() => {
      expect(useExternalProjectSyncStore.getState()).toMatchObject({
        status: 'conflict',
        projectId: PROJECT_ID,
        diskRevision: 3,
        localBaseRevision: 1,
        dismissed: false,
      })
    })
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-a'])

    controller.dispose()
  })

  it('passes expectedBaseRevision to atomic fallback updateProject and rejects TOCTOU disk bumps without clobbering', async () => {
    installMockHost(1, 1)
    useSessionStore.setState({ sessionOpen: false, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(1, [makeClip('clip-a', 0, 120)]))

    updateProjectMock.mockImplementationOnce(async (id, updates, options) => {
      diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-cli-rev2', 0, 45)]))
      const current = JSON.parse(diskProjectJson) as Project
      if (
        options?.expectedBaseRevision !== undefined &&
        (current.revision ?? 1) !== options.expectedBaseRevision
      ) {
        throw new RevisionConflictError(
          `revision conflict: expected ${options.expectedBaseRevision}, found ${current.revision ?? 1}`,
          { expected: options.expectedBaseRevision, actual: current.revision ?? 1 },
        )
      }
      return { ...current, ...updates, id }
    })

    await expect(saveTimeline(PROJECT_ID)).rejects.toBeInstanceOf(RevisionConflictError)
    expect(updateProjectMock).toHaveBeenCalledWith(
      PROJECT_ID,
      expect.objectContaining({ revision: 1 }),
      { expectedBaseRevision: 1 },
    )
    expect(useTimelineSettingsStore.getState().isDirty).toBe(true)
    expect(getLastPersistedProjectRevision(PROJECT_ID)).toBe(1)
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(2)
    expect((JSON.parse(diskProjectJson) as Project).timeline?.items.map((i) => i.id)).toEqual([
      'clip-cli-rev2',
    ])
  })

  it('detaches the old session and holds isTimelineLoading before hydrating external edits so masterBusDb subscriptions cannot clobber the reload', async () => {
    const harness = installMockHost(1, 1)
    const rev1 = makeProject(1, [makeClip('clip-old', 0, 120)], {
      timeline: {
        tracks: [makeTrack()],
        items: [makeClip('clip-old', 0, 120)],
        transitions: [],
        keyframes: [],
        markers: [],
        masterBusDb: 0,
        scrollPosition: 0,
        zoomLevel: 1,
        currentFrame: 0,
      },
    })
    useProjectStore.setState({ currentProject: rev1, projects: [rev1] })
    usePlaybackStore.getState().setMasterBusDb(0)
    useSessionStore.setState({
      sessionOpen: true,
      revision: 1,
      lastCommittedDoc: {
        schemaVersion: '2.1',
        id: PROJECT_ID,
        name: rev1.name,
        revision: 1,
        metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#000000' },
        timeline: {
          tracks: [makeTrack()],
          items: [makeClip('clip-old', 0, 120)],
          transitions: [],
          keyframes: [],
          markers: [],
          compositions: [],
          masterBusDb: 0,
        },
      },
    })

    let prevMasterBusDb = usePlaybackStore.getState().masterBusDb
    let loadingObservedDuringHydration = false
    const unsubPlayback = usePlaybackStore.subscribe((s) => {
      if (s.masterBusDb !== prevMasterBusDb) {
        prevMasterBusDb = s.masterBusDb
        loadingObservedDuringHydration = useTimelineSettingsStore.getState().isTimelineLoading
        const sess = useSessionStore.getState()
        if (sess.sessionOpen && sess.lastCommittedDoc?.timeline.masterBusDb !== s.masterBusDb) {
          void sess.dispatchCommand(
            { op: 'setProjectMetadata', master_bus_db: s.masterBusDb },
            { type: 'SET_MASTER_BUS_DB', payload: { db: s.masterBusDb } },
          )
        }
      }
    })

    const rev2 = makeProject(2, [makeClip('clip-external', 0, 90)], {
      timeline: {
        tracks: [makeTrack()],
        items: [makeClip('clip-external', 0, 90)],
        transitions: [],
        keyframes: [],
        markers: [],
        masterBusDb: -6,
        scrollPosition: 0,
        zoomLevel: 1,
        currentFrame: 0,
      },
    })

    try {
      const result = await reloadTimelineFromExternalProject(PROJECT_ID, rev2)
      expect(result).toEqual({ status: 'reloaded', revision: 2 })
      expect(loadingObservedDuringHydration).toBe(true)
      expect(useTimelineSettingsStore.getState().isTimelineLoading).toBe(false)
      expect(harness.applyCommandSpy).not.toHaveBeenCalled()
      expect(usePlaybackStore.getState().masterBusDb).toBe(-6)
      expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-external'])
    } finally {
      unsubPlayback()
    }
  })

  it('aborts automatic reload and surfaces conflict if a local command completes during resolvePath()', async () => {
    const harness = installMockHost(1, 1)
    const rev1 = makeProject(1, [makeClip('clip-a', 0, 120)])
    useProjectStore.setState({ currentProject: rev1, projects: [rev1] })
    useItemsStore.setState({
      tracks: [makeTrack()],
      items: [makeClip('clip-a', 0, 120)],
    })
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markClean()

    let releaseResolvePath: (() => void) | null = null
    let resolvePathEntered: (() => void) | null = null
    const resolvePathGate = new Promise<void>((resolve) => {
      resolvePathEntered = resolve
    })
    harness.resolvePathSpy.mockImplementationOnce(async (relPath: string) => {
      resolvePathEntered?.()
      await new Promise<void>((resolve) => {
        releaseResolvePath = resolve
      })
      return `/workspace/${relPath}`
    })

    const controller = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(3, [makeClip('clip-from-mcp', 0, 60)]))
    const checkPromise = controller.triggerCheck()
    await resolvePathGate

    useSessionStore.setState({ revision: 2 })
    useItemsStore.setState({
      tracks: [makeTrack()],
      items: [makeClip('clip-local-cmd', 0, 120)],
    })

    releaseResolvePath!()
    await checkPromise

    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(useItemsStore.getState().items.map((i) => i.id)).toEqual(['clip-local-cmd'])
    expect(useSessionStore.getState().revision).toBe(2)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 3,
      localBaseRevision: 1,
      dismissed: false,
    })

    controller.dispose()
  })

  it('aborts keepLocalEditsAndSave without writing project B into project A when switching projects mid-save', async () => {
    const harness = installMockHost(1, 1)
    const projectA = makeProject(1, [makeClip('clip-a-local', 0, 120)])
    const projectB: Project = {
      ...makeProject(10, [makeClip('clip-b-secret', 0, 90)]),
      id: 'proj-sync-B',
      name: 'Project B',
    }
    useProjectStore.setState({ currentProject: projectA, projects: [projectA, projectB] })
    useItemsStore.setState({
      tracks: [makeTrack()],
      items: [makeClip('clip-a-local', 0, 120)],
    })
    useSessionStore.setState({
      sessionOpen: true,
      revision: 1,
      canUndo: true,
      undoDepth: 1,
    })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    useExternalProjectSyncStore.getState().setSyncState({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 2,
      localBaseRevision: 1,
      dismissed: false,
    })
    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-a-disk-rev2', 0, 45)]))

    let releaseResolvePath: (() => void) | null = null
    let resolvePathEntered: (() => void) | null = null
    const resolvePathGate = new Promise<void>((resolve) => {
      resolvePathEntered = resolve
    })
    harness.resolvePathSpy.mockImplementationOnce(async (relPath: string) => {
      resolvePathEntered?.()
      await new Promise<void>((resolve) => {
        releaseResolvePath = resolve
      })
      return `/workspace/${relPath}`
    })

    const keepPromise = keepLocalEditsAndSave(PROJECT_ID, {
      expectedDiskRevision: 2,
      sleep: async () => undefined,
    })
    await resolvePathGate

    useProjectStore.setState({ currentProject: projectB, projects: [projectA, projectB] })
    useItemsStore.setState({
      tracks: [makeTrack()],
      items: [makeClip('clip-b-secret', 0, 90)],
    })
    useSessionStore.setState({
      sessionOpen: true,
      revision: 10,
      canUndo: true,
      undoDepth: 3,
    })
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: 'proj-sync-B' })

    releaseResolvePath!()
    const saved = await keepPromise

    expect(saved).toBe(false)
    expect(harness.openWithJournalSpy).not.toHaveBeenCalled()
    expect(harness.saveProjectSpy).not.toHaveBeenCalled()
    expect(updateProjectMock).not.toHaveBeenCalled()
    expect((JSON.parse(diskProjectJson) as Project).timeline?.items.map((i) => i.id)).toEqual([
      'clip-a-disk-rev2',
    ])
    expect(useSessionStore.getState().undoDepth).toBe(3)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'idle',
      projectId: 'proj-sync-B',
    })
  })

  it('throws TimelineSaveAbortedError on mid-save unmount so runProjectSave never shows false success and autosave stays silent', async () => {
    const harness = installMockHost(1, 1)
    const rev1 = makeProject(1, [makeClip('clip-a', 0, 120)])
    useProjectStore.setState({ currentProject: rev1, projects: [rev1] })
    useItemsStore.setState({ tracks: [makeTrack()], items: [makeClip('clip-a', 0, 120)] })
    useSessionStore.setState({ sessionOpen: true, revision: 2 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(rev1)

    let releaseResolvePath: (() => void) | null = null
    let resolvePathEntered: (() => void) | null = null
    const resolvePathGate = new Promise<void>((resolve) => {
      resolvePathEntered = resolve
    })
    harness.resolvePathSpy.mockImplementationOnce(async (relPath: string) => {
      resolvePathEntered?.()
      await new Promise<void>((resolve) => {
        releaseResolvePath = resolve
      })
      return `/workspace/${relPath}`
    })

    const toastSuccessSpy = vi.spyOn(toast, 'success')
    const toastErrorSpy = vi.spyOn(toast, 'error')
    toastSuccessSpy.mockClear()
    toastErrorSpy.mockClear()

    const savePromise = runProjectSave(PROJECT_ID)
    await resolvePathGate

    useSessionStore.getState().resetSession()
    useProjectStore.setState({ currentProject: null })

    releaseResolvePath!()
    await expect(savePromise).rejects.toBeInstanceOf(TimelineSaveAbortedError)
    expect(harness.saveProjectSpy).not.toHaveBeenCalled()
    expect(toastSuccessSpy).not.toHaveBeenCalled()
    expect(toastErrorSpy).not.toHaveBeenCalled()

    await runAutoSaveAttempt(async () => {
      throw new TimelineSaveAbortedError(PROJECT_ID)
    }, 5)
    expect(toastErrorSpy).not.toHaveBeenCalled()
  })

  it('serializes Save-and-exit behind an in-flight autosave and re-saves edits made mid-autosave before unmount', async () => {
    let releaseFirstSave: (() => void) | null = null
    let firstSaveEntered: (() => void) | null = null
    const firstSaveGate = new Promise<void>((resolve) => {
      firstSaveEntered = resolve
    })
    const persistedEdits: string[] = []
    let currentEdit = 'edit-1'
    const rev1 = makeProject(1, [makeClip('clip-a', 0, 120)])
    useProjectStore.setState({ currentProject: rev1, projects: [rev1] })
    useTimelineSettingsStore.getState().markDirty()

    const runSaveMock = vi.fn(async (_id: string, options?: { fromAutoSave?: boolean }) => {
      const capturedEdit = currentEdit
      const capturedDirtyVersion = useTimelineSettingsStore.getState().dirtyVersion
      if (options?.fromAutoSave) {
        firstSaveEntered?.()
        await new Promise<void>((resolve) => {
          releaseFirstSave = resolve
        })
      }
      persistedEdits.push(capturedEdit)
      useTimelineSettingsStore.getState().markClean(capturedDirtyVersion)
    })

    const performSave = createSerializedProjectSaver(PROJECT_ID, runSaveMock)

    const autoSavePromise = performSave({ fromAutoSave: true })
    await firstSaveGate

    currentEdit = 'edit-2'
    useTimelineSettingsStore.getState().markDirty()

    let saveAndExitResolved = false
    const saveAndExitPromise = performSave().then(() => {
      saveAndExitResolved = true
    })

    await Promise.resolve()
    await Promise.resolve()
    expect(saveAndExitResolved).toBe(false)

    releaseFirstSave!()
    await Promise.all([autoSavePromise, saveAndExitPromise])

    expect(saveAndExitResolved).toBe(true)
    expect(runSaveMock).toHaveBeenCalledTimes(2)
    expect(persistedEdits).toEqual(['edit-1', 'edit-2'])
    expect(useTimelineSettingsStore.getState().isDirty).toBe(false)

    // Pre-backup save skips redundant save when the project is already clean.
    await performSave({ fromAutoSave: true, skipIfClean: true })
    expect(runSaveMock).toHaveBeenCalledTimes(2)

    // Pre-backup save propagates both read-only errors and real disk failures to backup callers,
    // including when waiting behind an in-flight autosave that fails.
    useTimelineSettingsStore.getState().markDirty()
    const readOnlySave = createSerializedProjectSaver(PROJECT_ID, async () => {
      throw new Error('expired')
    })
    await expect(readOnlySave({ fromAutoSave: true, skipIfClean: true })).rejects.toThrow('expired')

    const diskCrashSave = createSerializedProjectSaver(PROJECT_ID, async () => {
      throw new Error('ENOSPC: disk full')
    })
    await expect(diskCrashSave({ fromAutoSave: true, skipIfClean: true })).rejects.toThrow('ENOSPC: disk full')

    let failInFlight: ((err: Error) => void) | null = null
    const inFlightFailingSave = createSerializedProjectSaver(PROJECT_ID, () =>
      new Promise<void>((_resolve, reject) => {
        failInFlight = reject
      }),
    )
    const pendingAuto = inFlightFailingSave({ fromAutoSave: true })
    const waitingBackup = inFlightFailingSave({ fromAutoSave: true, skipIfClean: true })
    failInFlight!(new Error('expired'))
    await expect(pendingAuto).rejects.toThrow('expired')
    await expect(waitingBackup).rejects.toThrow('expired')
  })

  it('stops without recheck loop or cancelling project B save when project A controller sees project B open', async () => {
    const harness = installMockHost(1, 1)
    const projectB: Project = {
      ...makeProject(1, [makeClip('clip-b', 0, 90)]),
      id: 'proj-sync-B',
      name: 'Project B',
    }
    useProjectStore.setState({ currentProject: projectB, projects: [projectB] })
    useItemsStore.setState({ tracks: [makeTrack()], items: [makeClip('clip-b', 0, 90)] })
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    setLastPersistedProjectRevision('proj-sync-B', 1)
    useTimelineSettingsStore.getState().markClean()
    diskProjectJson = JSON.stringify(projectB)
    const projectADiskJson = JSON.stringify(makeProject(2, [makeClip('clip-a-ext', 0, 60)]))
    harness.readTextSpy.mockImplementation(async (relPath: string) =>
      relPath.includes(PROJECT_ID) ? projectADiskJson : diskProjectJson,
    )

    let releaseResolveB: (() => void) | null = null
    let resolveBEntered: (() => void) | null = null
    const resolveBGate = new Promise<void>((resolve) => {
      resolveBEntered = resolve
    })
    harness.resolvePathSpy.mockImplementationOnce(async (relPath: string) => {
      resolveBEntered?.()
      await new Promise<void>((resolve) => {
        releaseResolveB = resolve
      })
      return `/workspace/${relPath}`
    })

    const saveBPromise = saveTimeline('proj-sync-B')
    await resolveBGate

    const controllerA = createExternalProjectSyncController(PROJECT_ID, {
      sleep: async () => undefined,
    })
    await controllerA.triggerCheck()

    expect(harness.readTextSpy).toHaveBeenCalledTimes(1)

    releaseResolveB!()
    await saveBPromise
    expect(harness.saveProjectSpy).toHaveBeenCalledWith(
      '/workspace/projects/proj-sync-B/project.json',
      expect.any(String),
      1,
    )

    controllerA.dispose()
  })

  it('aborts queued manual save without writing after Discard or switching to dirty project B', async () => {
    const harness = installMockHost(1, 1)
    const projectA = makeProject(1, [makeClip('clip-a-discarded', 0, 120)])
    const projectB: Project = {
      ...makeProject(1, [makeClip('clip-b-secret', 0, 90)]),
      id: 'proj-sync-B',
      name: 'Project B',
    }
    useProjectStore.setState({ currentProject: projectA, projects: [projectA, projectB] })
    useItemsStore.setState({ tracks: [makeTrack()], items: [makeClip('clip-a-discarded', 0, 120)] })
    useSessionStore.setState({ sessionOpen: true, revision: 2 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(1, [makeClip('clip-a-on-disk', 0, 120)]))

    let releaseResolvePath: (() => void) | null = null
    let resolvePathEntered: (() => void) | null = null
    const resolvePathGate = new Promise<void>((resolve) => {
      resolvePathEntered = resolve
    })
    harness.resolvePathSpy.mockImplementationOnce(async (relPath: string) => {
      resolvePathEntered?.()
      await new Promise<void>((resolve) => {
        releaseResolvePath = resolve
      })
      return `/workspace/${relPath}`
    })

    const toastSuccessSpy = vi.spyOn(toast, 'success')
    toastSuccessSpy.mockClear()
    updateProjectMock.mockClear()

    const performSave = createSerializedProjectSaver(PROJECT_ID)
    const autoSavePromise = performSave({ fromAutoSave: true })
    await resolvePathGate

    const queuedCmdSPromise = performSave()
    useSessionStore.getState().resetSession()
    useProjectStore.setState({ currentProject: null })

    releaseResolvePath!()
    await expect(autoSavePromise).rejects.toBeInstanceOf(TimelineSaveAbortedError)
    await expect(queuedCmdSPromise).rejects.toBeInstanceOf(TimelineSaveAbortedError)
    expect(harness.saveProjectSpy).not.toHaveBeenCalled()
    expect(updateProjectMock).not.toHaveBeenCalled()
    expect(toastSuccessSpy).not.toHaveBeenCalled()

    let releaseFirstSave: (() => void) | null = null
    let firstSaveEntered: (() => void) | null = null
    const firstSaveGate = new Promise<void>((resolve) => {
      firstSaveEntered = resolve
    })
    useProjectStore.setState({ currentProject: projectA, projects: [projectA, projectB] })
    const runSaveSpy = vi.fn(async () => {
      firstSaveEntered?.()
      await new Promise<void>((resolve) => {
        releaseFirstSave = resolve
      })
    })
    const performSaveSwitch = createSerializedProjectSaver(PROJECT_ID, runSaveSpy)
    const firstPromise = performSaveSwitch({ fromAutoSave: true })
    await firstSaveGate
    const queuedOnSwitch = performSaveSwitch()

    useProjectStore.setState({ currentProject: projectB, projects: [projectA, projectB] })
    useTimelineSettingsStore.getState().markDirty()
    releaseFirstSave!()

    await firstPromise
    await expect(queuedOnSwitch).rejects.toBeInstanceOf(TimelineSaveAbortedError)
    expect(runSaveSpy).toHaveBeenCalledTimes(1)
  })

  it('throws TimelineSaveAbortedError without success toast when saveSession returns null after session closes while queued', async () => {
    const harness = installMockHost(1, 1)
    const rev1 = makeProject(1, [makeClip('clip-a', 0, 120)])
    useProjectStore.setState({ currentProject: rev1, projects: [rev1] })
    useItemsStore.setState({ tracks: [makeTrack()], items: [makeClip('clip-a', 0, 120)] })
    useSessionStore.setState({ sessionOpen: true, revision: 2 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(rev1)

    let releaseCommand: (() => void) | null = null
    let commandEntered: (() => void) | null = null
    const commandGate = new Promise<void>((resolve) => {
      commandEntered = resolve
    })
    harness.applyCommandSpy.mockImplementationOnce(async () => {
      commandEntered?.()
      await new Promise<void>((resolve) => {
        releaseCommand = resolve
      })
      return {
        revision: 3,
        command: 'setProjectMetadata',
        changes: [],
        affectedItemIds: [],
        affectedFrameRanges: [],
      }
    })

    let cmdPromise: Promise<unknown> | null = null
    harness.resolvePathSpy.mockImplementationOnce(async (relPath: string) => {
      cmdPromise = useSessionStore
        .getState()
        .dispatchCommand(
          { op: 'setProjectMetadata', master_bus_db: -3 },
          { type: 'SET_MASTER_BUS_DB', payload: { db: -3 } },
        )
      await commandGate
      return `/workspace/${relPath}`
    })

    const toastSuccessSpy = vi.spyOn(toast, 'success')
    toastSuccessSpy.mockClear()

    const savePromise = runProjectSave(PROJECT_ID)
    await commandGate
    await new Promise((resolve) => setTimeout(resolve, 10))

    useSessionStore.getState().resetSession()
    releaseCommand!()
    await cmdPromise

    await expect(savePromise).rejects.toBeInstanceOf(TimelineSaveAbortedError)
    expect(harness.saveProjectSpy).not.toHaveBeenCalled()
    expect(toastSuccessSpy).not.toHaveBeenCalled()
  })

  it('does not overwrite Project B sync state when reloadExternalProjectNow(A) finishes reading after switching A -> B', async () => {
    const harness = installMockHost(1, 1)
    const projectA = makeProject(1, [makeClip('clip-a', 0, 120)])
    const projectB: Project = {
      ...makeProject(5, [makeClip('clip-b', 0, 90)]),
      id: 'proj-sync-B',
      name: 'Project B',
    }
    useProjectStore.setState({ currentProject: projectA, projects: [projectA, projectB] })
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 2, 1)

    let releaseReadA: ((text: string) => void) | null = null
    harness.readTextSpy.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          releaseReadA = resolve
        }),
    )

    const reloadAPromise = reloadExternalProjectNow(PROJECT_ID, { sleep: async () => undefined })
    await vi.waitFor(() => {
      expect(releaseReadA).not.toBeNull()
    })

    // User switches to Project B while readExternalProjectFromDisk('A') is still in flight.
    useProjectStore.setState({ currentProject: projectB, projects: [projectA, projectB] })
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: 'proj-sync-B' })

    releaseReadA!(JSON.stringify(makeProject(2, [makeClip('clip-a-disk-2', 0, 60)])))
    expect(await reloadAPromise).toBe('superseded')

    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'idle',
      projectId: 'proj-sync-B',
    })
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict('proj-sync-B', 6, 5)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: 'proj-sync-B',
      diskRevision: 6,
      localBaseRevision: 5,
      dismissed: false,
    })
  })

  it('preserves concurrent conflict state when an in-flight automatic reload aborts, aborts keepLocalEditsAndSave when closed, and guards saveSession revision on reset', async () => {
    const harness = installMockHost(1, 1)
    const rev1 = makeProject(1, [makeClip('clip-a', 0, 120)])
    useProjectStore.setState({ currentProject: rev1, projects: [rev1] })
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markClean()

    let releaseReload: ((result: ReloadExternalProjectResult) => void) | null = null
    const controller = createExternalProjectSyncController(PROJECT_ID, {
      reloadProject: () =>
        new Promise<ReloadExternalProjectResult>((resolve) => {
          releaseReload = resolve
        }),
      sleep: async () => undefined,
    })

    diskProjectJson = JSON.stringify(makeProject(2, [makeClip('clip-disk-2', 0, 60)]))
    const checkPromise = controller.triggerCheck()
    await vi.waitFor(() => {
      expect(releaseReload).not.toBeNull()
    })

    // Concurrent manual save reports conflict while a transaction keeps editor busy.
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 2, 1)
    const tx = useSessionStore.getState().openTransaction('test-external-conflict')
    releaseReload!({ status: 'aborted', reason: 'local-edits' })
    await checkPromise

    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'conflict',
      projectId: PROJECT_ID,
      diskRevision: 2,
      localBaseRevision: 1,
    })
    tx.cancel()
    controller.dispose()

    // Closed project (currentProject === null) must abort keepLocalEditsAndSave without ghost conflict.
    useProjectStore.setState({ currentProject: null })
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: null })
    diskProjectJson = JSON.stringify(makeProject(9, [makeClip('clip-disk-9', 0, 60)]))
    expect(
      await keepLocalEditsAndSave(PROJECT_ID, {
        expectedDiskRevision: 2,
        sleep: async () => undefined,
      }),
    ).toBe(false)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({
      status: 'idle',
      projectId: null,
    })

    // saveSession completing after resetSession() must not overwrite revision on the reset store.
    useProjectStore.setState({ currentProject: rev1, projects: [rev1] })
    useSessionStore.setState({ sessionOpen: true, revision: 4 })
    let releaseSave: ((rev: number) => void) | null = null
    harness.saveProjectSpy.mockImplementationOnce(
      () =>
        new Promise<number>((resolve) => {
          releaseSave = resolve
        }),
    )
    const saveSessionPromise = useSessionStore
      .getState()
      .saveSession(`/tmp/ws/projects/${PROJECT_ID}/project.json`, '{}', 1)
    await vi.waitFor(() => {
      expect(releaseSave).not.toBeNull()
    })
    useSessionStore.getState().resetSession()
    expect(useSessionStore.getState().revision).toBe(0)
    releaseSave!(4)
    expect(await saveSessionPromise).toBe(4)
    expect(useSessionStore.getState().revision).toBe(0)
    expect(useSessionStore.getState().sessionOpen).toBe(false)
  })

  it('removes redundant .conflict-r<base> backups created by Keep my edits & save reopen while preserving pre-existing and unresolved conflict backups', async () => {
    const harness = installMockHost(1, 2)
    const dirFiles = new Set<string>(['project.json', 'session.journal.ndjson'])
    let journalDirty = true
    let journalBaseRev = 1

    const allocateConflictBackupName = (baseRev: number): string => {
      const first = `session.journal.conflict-r${baseRev}.ndjson`
      if (!dirFiles.has(first)) return first
      let suffix = 2
      while (dirFiles.has(`session.journal.conflict-r${baseRev}-${suffix}.ndjson`)) {
        suffix += 1
      }
      return `session.journal.conflict-r${baseRev}-${suffix}.ndjson`
    }

    const baseOpen = harness.openWithJournalSpy.getMockImplementation() as (
      json: string,
    ) => Promise<number>
    const openWithConflictBackup = async (json: string): Promise<number> => {
      const parsed = JSON.parse(json) as { revision?: number }
      const nextRev = parsed.revision ?? 1
      if (journalDirty && journalBaseRev > 0 && nextRev > journalBaseRev) {
        dirFiles.add(allocateConflictBackupName(journalBaseRev))
      }
      journalDirty = false
      journalBaseRev = nextRev
      return await baseOpen(json)
    }
    harness.openWithJournalSpy.mockImplementation(openWithConflictBackup)
    harness.discardJournalSpy.mockImplementation(async (filePath: string) => {
      const name = filePath.split(/[/\\]/).pop() ?? ''
      return dirFiles.delete(name)
    })
    window.editorHost!.workspace!.list = vi.fn(async () =>
      [...dirFiles].map((name) => ({ name, kind: 'file' as const })),
    )

    useSessionStore.setState({ sessionOpen: true, revision: 2 })
    setLastPersistedProjectRevision(PROJECT_ID, 1)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(5, [makeClip('clip-disk-5', 0, 60)]))
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 5, 1)

    await keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 5, sleep: async () => undefined })
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(6)
    expect([...dirFiles].filter((n) => n.includes('.conflict-r'))).toEqual([])

    dirFiles.add('session.journal.conflict-r1.ndjson')
    journalDirty = true
    journalBaseRev = 1
    useSessionStore.setState({ sessionOpen: true, revision: 6 })
    setLastPersistedProjectRevision(PROJECT_ID, 6)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(8, [makeClip('clip-disk-8', 0, 60)]))
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 8, 6)

    await keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 8, sleep: async () => undefined })
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(9)
    expect([...dirFiles].filter((n) => n.includes('.conflict-r'))).toEqual([
      'session.journal.conflict-r1.ndjson',
    ])

    dirFiles.delete('session.journal.conflict-r1.ndjson')
    journalDirty = true
    journalBaseRev = 9
    useSessionStore.setState({ sessionOpen: true, revision: 10 })
    setLastPersistedProjectRevision(PROJECT_ID, 9)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(12, [makeClip('clip-disk-12', 0, 60)]))
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 12, 9)

    harness.openWithJournalSpy.mockImplementationOnce(async (json: string) => {
      const rev = await openWithConflictBackup(json)
      diskProjectJson = JSON.stringify(makeProject(13, [makeClip('clip-disk-13', 0, 60)]))
      return rev
    })

    await expect(
      keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 12, sleep: async () => undefined }),
    ).rejects.toBeInstanceOf(RevisionConflictError)
    expect([...dirFiles].filter((n) => n.includes('.conflict-r'))).toEqual([
      'session.journal.conflict-r9.ndjson',
    ])

    await keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 13, sleep: async () => undefined })
    expect((JSON.parse(diskProjectJson) as Project).revision).toBe(14)
    expect([...dirFiles].filter((n) => n.includes('.conflict-r'))).toEqual([])

    journalDirty = true
    journalBaseRev = 14
    useSessionStore.setState({ sessionOpen: true, revision: 15 })
    setLastPersistedProjectRevision(PROJECT_ID, 14)
    useTimelineSettingsStore.getState().markDirty()
    diskProjectJson = JSON.stringify(makeProject(17, [makeClip('clip-disk-17', 0, 60)]))
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 17, 14)

    harness.openWithJournalSpy.mockImplementationOnce(async (json: string) => {
      const rev = await openWithConflictBackup(json)
      diskProjectJson = JSON.stringify(makeProject(18, [makeClip('clip-disk-18', 0, 60)]))
      return rev
    })
    await expect(
      keepLocalEditsAndSave(PROJECT_ID, { expectedDiskRevision: 17, sleep: async () => undefined }),
    ).rejects.toBeInstanceOf(RevisionConflictError)
    expect([...dirFiles].filter((n) => n.includes('.conflict-r'))).toEqual([
      'session.journal.conflict-r14.ndjson',
    ])

    expect(await reloadExternalProjectNow(PROJECT_ID, { sleep: async () => undefined })).toBe(
      'reloaded',
    )
    useTimelineSettingsStore.getState().markDirty()
    await saveTimeline(PROJECT_ID)
    expect([...dirFiles].filter((n) => n.includes('.conflict-r'))).toEqual([
      'session.journal.conflict-r14.ndjson',
    ])
  })

  it('stores either side of a conflict as a project of its own', async () => {
    const harness = installMockHost(1, 1)
    const current = makeProject(4, [makeClip('clip-a', 0, 120)])
    useProjectStore.setState({ currentProject: current, projects: [current] })
    diskProjectJson = JSON.stringify(makeProject(4, [makeClip('from-agent', 0, 60)]))
    vi.spyOn(window.editorHost!.session!, 'projectJson').mockResolvedValue(
      JSON.stringify(makeProject(1, [makeClip('by-hand', 0, 30)])),
    )
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    createProjectMock.mockClear()

    const mine = await copyConflictVersion(PROJECT_ID, 'mine', 'my edits')
    const disk = await copyConflictVersion(PROJECT_ID, 'disk', 'from disk')

    expect(mine?.name).toBe(`${current.name} (my edits)`)
    expect(mine?.timeline?.items.map((item) => item.id)).toEqual(['by-hand'])
    expect(disk?.name).toBe(`${current.name} (from disk)`)
    expect(disk?.timeline?.items.map((item) => item.id)).toEqual(['from-agent'])
    expect(createProjectMock).toHaveBeenCalledTimes(2)
    expect(useProjectStore.getState().projects.map((project) => project.id)).toEqual([
      disk!.id,
      mine!.id,
      PROJECT_ID,
    ])

    // An agent saved again after the question was asked: that version was not the one agreed to.
    await expect(copyConflictVersion(PROJECT_ID, 'disk', 'from disk', 3)).rejects.toThrow('found 4')
    expect(createProjectMock).toHaveBeenCalledTimes(2)
    expect(useExternalProjectSyncStore.getState()).toMatchObject({ status: 'conflict', diskRevision: 4 })

    harness.readTextSpy.mockImplementation(async () => '{invalid-json')
    expect(await copyConflictVersion(PROJECT_ID, 'disk', 'from disk')).toBeNull()
  })

  it('suppresses reloadFailed toast when reloadExternalProjectNow is superseded by project switch while still toasting real failures', async () => {
    const harness = installMockHost(1, 1)
    const projectA = makeProject(1, [makeClip('clip-a', 0, 120)])
    const projectB: Project = {
      ...makeProject(5, [makeClip('clip-b', 0, 90)]),
      id: 'proj-sync-B',
      name: 'Project B',
    }
    const t = (key: string) => key
    const toastSuccessSpy = vi.spyOn(toast, 'success')
    const toastErrorSpy = vi.spyOn(toast, 'error')
    toastSuccessSpy.mockClear()
    toastErrorSpy.mockClear()

    useProjectStore.setState({ currentProject: projectA, projects: [projectA, projectB] })
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 2, 1)

    let releaseRead: ((text: string) => void) | null = null
    harness.readTextSpy.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          releaseRead = resolve
        }),
    )
    const readSwitchPromise = runExternalProjectReload(PROJECT_ID, t, (id) =>
      reloadExternalProjectNow(id, { sleep: async () => undefined }),
    )
    await vi.waitFor(() => expect(releaseRead).not.toBeNull())
    useProjectStore.setState({ currentProject: projectB, projects: [projectA, projectB] })
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: 'proj-sync-B' })
    releaseRead!(JSON.stringify(makeProject(2, [makeClip('clip-a-2', 0, 60)])))

    expect(await readSwitchPromise).toBe('superseded')
    expect(toastErrorSpy).not.toHaveBeenCalled()
    expect(toastSuccessSpy).not.toHaveBeenCalled()

    useProjectStore.setState({ currentProject: projectA, projects: [projectA, projectB] })
    useSessionStore.setState({ sessionOpen: true, revision: 1 })
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: PROJECT_ID })
    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 3, 1)
    diskProjectJson = JSON.stringify(makeProject(3, [makeClip('clip-a-3', 0, 60)]))

    let releaseResolvePath: ((p: string) => void) | null = null
    harness.resolvePathSpy.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          releaseResolvePath = resolve
        }),
    )
    const hydrateSwitchPromise = runExternalProjectReload(PROJECT_ID, t, (id) =>
      reloadExternalProjectNow(id, { sleep: async () => undefined }),
    )
    await vi.waitFor(() => expect(releaseResolvePath).not.toBeNull())
    useProjectStore.setState({ currentProject: projectB, projects: [projectA, projectB] })
    useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId: 'proj-sync-B' })
    releaseResolvePath!(`/tmp/ws/projects/${PROJECT_ID}/session.journal.ndjson`)

    expect(await hydrateSwitchPromise).toBe('superseded')
    expect(toastErrorSpy).not.toHaveBeenCalled()
    expect(toastSuccessSpy).not.toHaveBeenCalled()

    useProjectStore.setState({ currentProject: projectA, projects: [projectA, projectB] })
    useExternalProjectSyncStore.getState().setSyncState({ status: 'reloading', projectId: PROJECT_ID })
    expect(
      await runExternalProjectReload(PROJECT_ID, t, (id) =>
        reloadExternalProjectNow(id, { sleep: async () => undefined }),
      ),
    ).toBe('superseded')
    expect(toastErrorSpy).not.toHaveBeenCalled()

    useExternalProjectSyncStore.getState().reportSaveRevisionConflict(PROJECT_ID, 4, 1)
    harness.readTextSpy.mockImplementation(async () => '{invalid-json')
    expect(
      await runExternalProjectReload(PROJECT_ID, t, (id) =>
        reloadExternalProjectNow(id, { sleep: async () => undefined }),
      ),
    ).toBe('failed')
    expect(toastErrorSpy).toHaveBeenCalledTimes(1)
    expect(toastErrorSpy).toHaveBeenCalledWith('editor.externalSync.reloadFailed')

    toastErrorSpy.mockClear()
    harness.readTextSpy.mockImplementation(async () => diskProjectJson)
    expect(
      await runExternalProjectReload(PROJECT_ID, t, (id) =>
        reloadExternalProjectNow(id, {
          reloadProject: async () => {
            throw new Error('disk exploded')
          },
          sleep: async () => undefined,
        }),
      ),
    ).toBe('failed')
    expect(toastErrorSpy).toHaveBeenCalledTimes(1)
    expect(toastErrorSpy).toHaveBeenCalledWith('editor.externalSync.reloadFailed')

    toastErrorSpy.mockClear()
    toastSuccessSpy.mockClear()
    expect(
      await runExternalProjectReload(PROJECT_ID, t, (id) =>
        reloadExternalProjectNow(id, { sleep: async () => undefined }),
      ),
    ).toBe('reloaded')
    expect(toastSuccessSpy).toHaveBeenCalledTimes(1)
    expect(toastSuccessSpy).toHaveBeenCalledWith('editor.externalSync.reloaded')
    expect(toastErrorSpy).not.toHaveBeenCalled()
  })
})
