import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useCompositionsStore } from '@/features/timeline/stores/compositions-store'
import { useProjectStore } from '@/features/media-library/deps/projects'
import { useMediaLibraryStore } from '../stores/media-library-store'
import { compoundClipThumbnailService } from './compound-clip-thumbnail-service'

const TINY_PNG_DATA_URL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2m0AAAAASUVORK5CYII='

describe('compoundClipThumbnailService', () => {
  const originalWindow = (globalThis as { window?: unknown }).window
  const originalCreateObjectURL = URL.createObjectURL
  const originalRevokeObjectURL = URL.revokeObjectURL

  beforeEach(() => {
    useCompositionsStore.getState().setCompositions([])
    useMediaLibraryStore.setState({ mediaItems: [] })
    URL.createObjectURL = vi.fn(() => 'blob:compound-thumb-1')
    URL.revokeObjectURL = vi.fn()
  })

  afterEach(() => {
    compoundClipThumbnailService.clearThumbnailCache('comp-thumb-1')
    if (originalWindow === undefined) {
      delete (globalThis as { window?: unknown }).window
    } else {
      ;(globalThis as { window?: unknown }).window = originalWindow
    }
    URL.createObjectURL = originalCreateObjectURL
    URL.revokeObjectURL = originalRevokeObjectURL
  })

  it('renders compound clip thumbnails via native host renderProjectFrame and caches by signature', async () => {
    const renderProjectFrame = vi.fn(
      async (_projectJson: string, _frame: number, _media?: Record<string, string>) =>
        TINY_PNG_DATA_URL,
    )
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { media: { renderProjectFrame } },
    }
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-thumb-1',
        name: 'Compound Clip 1',
        editorKind: 'composite-2d',
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 100,
        tracks: [],
        items: [],
        transitions: [],
        keyframes: [],
      },
    ])

    const url = await compoundClipThumbnailService.getThumbnailBlobUrl('comp-thumb-1')
    expect(url).toBe('blob:compound-thumb-1')
    expect(renderProjectFrame).toHaveBeenCalledTimes(1)
    const [projectJson, targetFrame] = renderProjectFrame.mock.calls[0]!
    const parsed = JSON.parse(projectJson) as {
      schemaVersion: string
      metadata: { width: number; height: number }
      timeline: { items: Array<{ compositionId: string }>; compositions: Array<{ id: string }> }
    }
    expect(parsed.schemaVersion).toBe('2.1')
    expect(parsed.metadata.width).toBeLessThanOrEqual(320)
    expect(parsed.metadata.height).toBeLessThanOrEqual(320)
    expect(parsed.timeline.items[0]?.compositionId).toBe('comp-thumb-1')
    expect(parsed.timeline.compositions[0]?.id).toBe('comp-thumb-1')
    expect(targetFrame).toBe(20)

    const cached = await compoundClipThumbnailService.getThumbnailBlobUrl('comp-thumb-1')
    expect(cached).toBe('blob:compound-thumb-1')
    expect(renderProjectFrame).toHaveBeenCalledTimes(1)
  })

  it('drops a picture that was being drawn when a copy of the project was opened', async () => {
    const composition = {
      id: 'comp-thumb-1',
      name: 'Compound Clip 1',
      editorKind: 'composite-2d' as const,
      fps: 30,
      width: 1920,
      height: 1080,
      durationInFrames: 100,
      tracks: [],
      items: [],
      transitions: [],
      keyframes: [],
    }
    const drawn: Array<(dataUrl: string) => void> = []
    const renderProjectFrame = vi.fn(() => new Promise<string>((resolve) => drawn.push(resolve)))
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { media: { renderProjectFrame } },
    }
    const open = (id: string) => useProjectStore.setState({ currentProject: { id } as never })
    try {
      open('original')
      useCompositionsStore.getState().setCompositions([composition])
      const first = compoundClipThumbnailService.getThumbnailBlobUrl('comp-thumb-1')
      await vi.waitFor(() => expect(drawn).toHaveLength(1))

      open('copy')
      const second = compoundClipThumbnailService.getThumbnailBlobUrl('comp-thumb-1')
      drawn[0]!(TINY_PNG_DATA_URL)
      expect(await first).toBeNull()
      expect(URL.createObjectURL).not.toHaveBeenCalled()

      await vi.waitFor(() => expect(drawn).toHaveLength(2))
      drawn[1]!(TINY_PNG_DATA_URL)
      expect(await second).toBe('blob:compound-thumb-1')
    } finally {
      useProjectStore.setState({ currentProject: null })
    }
  })

  it('returns null cleanly without throwing when native renderProjectFrame is absent', async () => {
    ;(globalThis as { window?: unknown }).window = { editorHost: {} }
    useCompositionsStore.getState().setCompositions([
      {
        id: 'comp-thumb-1',
        name: 'Compound Clip 1',
        editorKind: 'composite-2d',
        fps: 30,
        width: 1920,
        height: 1080,
        durationInFrames: 60,
        tracks: [],
        items: [],
        transitions: [],
        keyframes: [],
      },
    ])
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const url = await compoundClipThumbnailService.getThumbnailBlobUrl('comp-thumb-1')
    expect(url).toBeNull()
    expect(warnSpy).not.toHaveBeenCalled()
    warnSpy.mockRestore()
  })
})
