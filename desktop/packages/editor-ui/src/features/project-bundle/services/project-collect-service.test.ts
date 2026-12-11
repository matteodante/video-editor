import { afterEach, describe, expect, it, vi } from 'vitest'
import type { HostBridge, ProjectCollectRequest, ProjectCollectSummary } from '@editor/host-bridge'
import { COLLECT_HANDLE_PRESETS, collectProjectToFolder } from './project-collect-service'

vi.mock('@/infrastructure/storage', () => ({
  getProject: vi.fn(async (id: string) => ({
    schemaVersion: '2.1',
    id,
    name: 'Test Project',
    metadata: { width: 1920, height: 1080, fps: 30 },
    timeline: { tracks: [], items: [], transitions: [], keyframes: [], compositions: [] },
  })),
  getProjectMediaIds: vi.fn(async () => ['m1', 'm2']),
}))

vi.mock('@/features/project-bundle/deps/media-library', () => ({
  importMediaLibraryService: vi.fn(async () => ({
    mediaLibraryService: {
      getMedia: vi.fn(async (id: string) =>
        id === 'm1'
          ? { id: 'm1', storageType: 'path', filePath: '/media/a.mp4' }
          : { id: 'm2', storageType: 'workspace', opfsPath: 'media/b.png' },
      ),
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
})
