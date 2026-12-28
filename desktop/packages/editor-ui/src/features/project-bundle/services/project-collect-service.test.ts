import { afterEach, describe, expect, it, vi } from 'vitest'
import type { HostBridge, ProjectCollectRequest, ProjectCollectSummary } from '@editor/host-bridge'
import { COLLECT_HANDLE_PRESETS, collectProjectToFolder } from './project-collect-service'
import { runBundleExport } from '../components/bundle-export-dialog'
import { getBundleExtension, getSnapshotJsonExtension, isSupportedBundleFilename } from '../types/bundle'
import { getEditorExtensions, setEditorExtensions } from '@/extensions'

vi.mock('@/infrastructure/storage', () => ({
  getProject: vi.fn(async (id: string) => ({
    schemaVersion: '2.1',
    id,
    name: 'Test Project',
    metadata: { width: 1920, height: 1080, fps: 30 },
    timeline: { tracks: [], items: [], transitions: [], keyframes: [], compositions: [] },
  })),
  getProjectMediaIds: vi.fn(async () => ['m1', 'm2']),
  loadProjectThumbnail: vi.fn(async () => null),
  readAnimationPresets: vi.fn(async () => []),
}))

vi.mock('@/features/project-bundle/deps/media-library', () => ({
  computeContentHashFromBuffer: vi.fn(async () => 'deadbeef'),
  importMediaLibraryService: vi.fn(async () => ({
    mediaLibraryService: {
      getMedia: vi.fn(async (id: string) =>
        id === 'm1'
          ? { id: 'm1', fileName: 'a.mp4', fileSize: 4, mimeType: 'video/mp4', storageType: 'path', filePath: '/media/a.mp4' }
          : { id: 'm2', fileName: 'b.png', fileSize: 4, mimeType: 'image/png', storageType: 'workspace', opfsPath: 'media/b.png' },
      ),
      getMediaFile: vi.fn(async () => new Blob([new Uint8Array([1, 2, 3, 4])])),
    },
  })),
}))

describe('project-collect-service', () => {
  const originalWindow = Object.getOwnPropertyDescriptor(globalThis, 'window')

  afterEach(() => {
    if (originalWindow) {
      Object.defineProperty(globalThis, 'window', originalWindow)
    } else {
      delete (globalThis as { window?: unknown }).window
    }
  })

  it('exposes standard frame-handle presets and delegates to HostBridge.projectCollect', async () => {
    expect(COLLECT_HANDLE_PRESETS).toEqual([0, 24, 48, 72])

    const calls: ProjectCollectRequest[] = []
    const summary: ProjectCollectSummary = {
      destinationDir: '/archive/proj',
      projectPath: '/archive/proj/project.json',
      manifestPath: '/archive/proj/collect-manifest.json',
      mode: 'trimmed',
      handleFrames: 48,
      totalBytes: 4096,
      collectedCount: 2,
      trimmedCount: 1,
      entries: [],
    }

    const mockHost: Partial<HostBridge> = {
      session: {
        projectJson: vi.fn(async () => '{"schemaVersion":"2.1","id":"p1"}'),
      } as unknown as HostBridge['session'],
      workspace: {
        resolvePath: vi.fn(async (rel: string) => `/workspace/${rel}`),
      } as unknown as HostBridge['workspace'],
      projectCollect: {
        collect: vi.fn(async (req: ProjectCollectRequest) => {
          calls.push(req)
          return summary
        }),
      },
    }

    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      writable: true,
      value: { editorHost: mockHost },
    })

    const beforeSpy = vi.fn(async () => {})
    const res = await collectProjectToFolder({
      projectId: 'p1',
      destinationDir: '/archive/proj',
      mode: 'trimmed',
      handleFrames: 48,
      onBeforeCollect: beforeSpy,
    })

    expect(beforeSpy).toHaveBeenCalledTimes(1)
    expect(res).toEqual(summary)
    expect(calls).toHaveLength(1)
    expect(calls[0]?.mode).toBe('trimmed')
    expect(calls[0]?.handleFrames).toBe(48)
    expect(calls[0]?.mediaFiles).toEqual({
      m1: '/media/a.mp4',
      m2: '/workspace/media/b.png',
    })
  })

  it('succeeds for both zip bundle backup and collect when pre-backup save is denied in read-only mode', async () => {
    const authorizeOperation = vi.fn(async (_action: 'edit' | 'export') => ({
      allowed: false,
      reason: 'expired',
    }))
    const writeSpy = vi.fn(async () => {})
    const deniedSave = vi.fn(async () => {
      const decision = await authorizeOperation('edit')
      if (!decision.allowed) throw new Error(decision.reason)
      await writeSpy()
    })

    // 1. BundleExportDialog path succeeds even when onBeforeExport rejects due to read-only denial.
    const stages: string[] = []
    const bundle = await runBundleExport({
      projectId: 'p1',
      onBeforeExport: deniedSave,
      onStageChange: (stage) => stages.push(stage),
    })
    expect(stages).toEqual(['saving', 'exporting'])
    expect(bundle.filename).toBe('Test_Project.veproj.zip')
    expect(bundle.size).toBeGreaterThan(0)
    expect(bundle.mediaCount).toBe(2)
    expect(writeSpy).not.toHaveBeenCalled()

    // Non-read-only save failures still abort bundle export.
    await expect(
      runBundleExport({
        projectId: 'p1',
        onBeforeExport: async () => {
          throw new Error('unexpected disk crash')
        },
      }),
    ).rejects.toThrow('unexpected disk crash')

    // 2. CollectProjectDialog path succeeds on persisted project even when edit/export are denied.
    const collectCalls: ProjectCollectRequest[] = []
    const summary: ProjectCollectSummary = {
      destinationDir: '/archive/readonly-backup',
      projectPath: '/archive/readonly-backup/project.json',
      manifestPath: '/archive/readonly-backup/collect-manifest.json',
      mode: 'full',
      handleFrames: 0,
      totalBytes: 1024,
      collectedCount: 2,
      trimmedCount: 0,
      entries: [],
    }
    const mockHost: Partial<HostBridge> = {
      session: {
        projectJson: vi.fn(async () => '{"schemaVersion":"2.1","id":"in-memory-unsaved"}'),
      } as unknown as HostBridge['session'],
      workspace: {
        resolvePath: vi.fn(async (rel: string) => `/workspace/${rel}`),
      } as unknown as HostBridge['workspace'],
      projectCollect: {
        collect: vi.fn(async (req: ProjectCollectRequest) => {
          collectCalls.push(req)
          return summary
        }),
      },
    }
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      writable: true,
      value: { editorHost: mockHost },
    })

    const collected = await collectProjectToFolder({
      projectId: 'p1',
      destinationDir: '/archive/readonly-backup',
      mode: 'full',
      handleFrames: 0,
      onBeforeCollect: deniedSave,
    })
    expect(collected).toEqual(summary)
    expect(collectCalls).toHaveLength(1)
    // Uses persisted project JSON from disk when pre-collect save was denied in read-only mode.
    expect(JSON.parse(collectCalls[0]!.projectJson).id).toBe('p1')
    expect(writeSpy).not.toHaveBeenCalled()

    // Non-read-only save failures still abort collect.
    await expect(
      collectProjectToFolder({
        projectId: 'p1',
        destinationDir: '/archive/readonly-backup',
        mode: 'full',
        handleFrames: 0,
        onBeforeCollect: async () => {
          throw new Error('unexpected disk crash')
        },
      }),
    ).rejects.toThrow('unexpected disk crash')

    // WorkspaceNotOwnedError also triggers the read-only persisted fallback for both bundle & collect.
    const workspaceNotOwned = Object.assign(new Error('workspace owned by another session'), {
      name: 'WorkspaceNotOwnedError',
    })
    const roBundle = await runBundleExport({
      projectId: 'p1',
      onBeforeExport: async () => {
        throw workspaceNotOwned
      },
    })
    expect(roBundle.filename).toBe('Test_Project.veproj.zip')

    const roCollected = await collectProjectToFolder({
      projectId: 'p1',
      destinationDir: '/archive/readonly-backup',
      mode: 'full',
      handleFrames: 0,
      onBeforeCollect: async () => {
        throw workspaceNotOwned
      },
    })
    expect(roCollected).toEqual(summary)
    expect(JSON.parse(collectCalls[1]!.projectJson).id).toBe('p1')
  })

  it('derives exported bundle and snapshot extensions from the host brand while accepting legacy bundles', async () => {
    const prev = getEditorExtensions()
    try {
      setEditorExtensions({
        ...prev,
        brand: { appName: 'Acme Studio', mcpServerName: 'acmestudio' },
      })
      expect(getBundleExtension()).toBe('.acmestudio.zip')
      expect(getSnapshotJsonExtension()).toBe('.acmestudio.json')
      expect(isSupportedBundleFilename('clip.acmestudio.zip')).toBe(true)
      expect(isSupportedBundleFilename('clip.veproj.zip')).toBe(true)
      expect(isSupportedBundleFilename('clip.freecut.zip')).toBe(true)
      expect(isSupportedBundleFilename('clip.txt')).toBe(false)

      const branded = await runBundleExport({ projectId: 'p1' })
      expect(branded.filename).toBe('Test_Project.acmestudio.zip')
    } finally {
      setEditorExtensions(prev)
    }
  })
})
