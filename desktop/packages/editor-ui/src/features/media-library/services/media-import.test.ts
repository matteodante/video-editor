import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { extractValidMediaFileEntriesFromDataTransfer } from '../utils/file-drop'
import { mediaLibraryService } from './media-library-service'
import { useMediaLibraryStore } from '../stores/media-library-store'
import { registerMediaLibraryServiceLoader } from '../stores/media-library-service-access'
import { i18n } from '@/i18n'
import { resolveMediaUrl } from '../utils/media-resolver'

const db = vi.hoisted(() => ({
  associateMediaWithProject: vi.fn(),
  createMedia: vi.fn(),
  deleteMedia: vi.fn(),
  getAllMediaMetadata: vi.fn(async () => [] as unknown[]),
  getMedia: vi.fn(),
  readMediaSource: vi.fn(),
  getProjectMediaIds: vi.fn(async () => [] as string[]),
  writeMediaSourceLink: vi.fn(),
  saveThumbnail: vi.fn(),
}))
vi.mock('../deps/storage', async (original) => ({ ...await original<object>(), ...db }))
vi.mock('@/infrastructure/side-work/import-media', () => ({ queueImportSideWork: vi.fn() }))

const original = new File(['audio'], 'voice.wav', { type: 'audio/x-wav' })
const source = '/card/voice.wav'
const probe = vi.fn(async (path: string) => {
  if (path.endsWith('broken.mp4')) throw new Error('Invalid data')
  return { mediaType: 'audio', duration: 2, audioCodec: 'pcm_s16le', audioChannels: 1 }
})
const picked = { path: source, name: original.name, size: original.size, mtimeMs: original.lastModified }
const copy = { ...picked, workspaceMediaId: 'copy', path: '/workspace/media/copy/voice.wav' }

function transfer(file: File, permission = 'granted') {
  const handle = {
    kind: 'file', name: file.name,
    getFile: async () => new File([file], file.name, { type: file.type, lastModified: file.lastModified }),
    queryPermission: async () => permission, requestPermission: async () => permission,
  }
  return {
    items: [{ kind: 'file', getAsFile: () => file, getAsFileSystemHandle: async () => handle }],
  } as unknown as DataTransfer
}

describe('media import', () => {
  let unregister: () => void

  beforeEach(async () => {
    await i18n.changeLanguage('en')
    vi.clearAllMocks()
    vi.stubGlobal('requestAnimationFrame', (run: FrameRequestCallback) => run(0))
    vi.stubGlobal('window', {
      editorHost: {
        media: { probe },
        files: {
          getPathForFile: (file: File) => file === original ? source : '',
          mediaUrl: async (path: string) => 'editor://app/' + path,
          pickMediaFiles: async () => [copy],
        },
      },
    })
    unregister = registerMediaLibraryServiceLoader(() => import('./media-library-service'))
    useMediaLibraryStore.setState({
      currentProjectId: 'project', mediaItems: [], mediaById: {}, error: 'stale',
      notification: { type: 'error', message: 'previous error' },
    })
  })

  afterEach(() => {
    useMediaLibraryStore.getState().clearNotification()
    unregister()
    vi.unstubAllGlobals()
  })

  it('probes the path captured from the drop even when each getFile returns a new file', async () => {
    const { entries } = await extractValidMediaFileEntriesFromDataTransfer(transfer(original))
    expect(entries[0]).toMatchObject({ sourcePath: source, mediaType: 'audio' })
    const store = useMediaLibraryStore.getState()
    const result = await store.importHandlesForPlacement([entries[0]!.handle])
    expect(result).toMatchObject([{ storageType: 'path', filePath: source, duration: 2 }])
    expect(probe).toHaveBeenCalledWith(source)
    expect(useMediaLibraryStore.getState()).toMatchObject({ notification: null, error: null })
  })

  it('does not probe a denied handle, and clears that failure on the next successful pick', async () => {
    const { entries } = await extractValidMediaFileEntriesFromDataTransfer(transfer(original, 'denied'))
    const store = useMediaLibraryStore.getState()
    expect(await store.importHandles([entries[0]!.handle])).toEqual([])
    expect(probe).not.toHaveBeenCalled()
    expect(useMediaLibraryStore.getState().notification?.message).toContain(original.name)
    expect(await store.importMedia({ storageMode: 'copy' })).toMatchObject([{ id: 'copy', storageType: 'workspace' }])
    expect(useMediaLibraryStore.getState().notification).toBeNull()
  })

  it('probes the independent file and keeps good selections when a sibling fails', async () => {
    const broken = { ...picked, name: 'broken.mp4', workspaceMediaId: 'bad', path: '/workspace/media/bad/broken.mp4' }
    const result = await mediaLibraryService.importPickedMedia([broken, copy], 'project')
    expect(result[0]).toContain('broken.mp4')
    expect(result[1]).toMatchObject({ storageType: 'workspace', id: 'copy', filePath: undefined })
    expect(probe).toHaveBeenCalledWith(copy.path)
    expect(db.associateMediaWithProject.mock.calls).toEqual([['project', 'copy']])
    expect(db.deleteMedia.mock.calls).toEqual([['bad']])
    expect(db.writeMediaSourceLink).not.toHaveBeenCalled()
  })

  it('streams a workspace source via its native resolved path without reading the whole file', async () => {
    const filePath = String.raw`D:\workspace\media\copy\voice.wav`
    const media = { id: 'copy', storageType: 'workspace', fileName: 'voice.wav', fileSize: 9_000_000_000 }
    db.getMedia.mockResolvedValueOnce(media)
    const resolvePath = vi.fn(async () => filePath)
    vi.stubGlobal('window', {
      editorHost: {
        workspace: { resolvePath },
        files: {
          statPaths: async () => ({ [filePath]: { path: filePath } }),
          mediaUrl: async () => 'editor://app/__native_media/voice',
        },
      },
    })
    expect(await resolveMediaUrl('copy')).toBe('editor://app/__native_media/voice')
    expect(resolvePath).toHaveBeenCalledWith('media/copy/voice.wav')
    expect(db.readMediaSource).not.toHaveBeenCalled()
  })

  it('does not reuse a workspace copy or a different path for an identical name and size', async () => {
    const metadata = { fileName: original.name, fileSize: original.size, fileLastModified: original.lastModified }
    db.getAllMediaMetadata.mockResolvedValueOnce([
      { ...metadata, id: 'copy', storageType: 'workspace' },
      { ...metadata, id: 'other', storageType: 'path', filePath: '/other/voice.wav' },
    ])
    const result = await mediaLibraryService.importPickedMedia([picked], 'project')
    expect(result).toMatchObject([{ storageType: 'path', filePath: source }])
    expect(db.writeMediaSourceLink).toHaveBeenCalledOnce()
  })

  it.each(['picker', 'drop'])('checks size and modification time before reusing a path on %s', async (mode) => {
    const { entries } = await extractValidMediaFileEntriesFromDataTransfer(transfer(original))
    const link = async () => mode === 'picker'
      ? (await mediaLibraryService.importPickedMedia([{ ...picked, mtimeMs: picked.mtimeMs + 0.75 }], 'project'))[0]
      : mediaLibraryService.importMediaWithHandle(entries[0]!.handle, 'project')
    const previous = {
      id: 'old', storageType: 'path', filePath: source, fileName: original.name,
      fileSize: original.size, fileLastModified: mode === 'drop' ? picked.mtimeMs + 0.75 : picked.mtimeMs,
      duration: 10, thumbnailId: 'old-poster',
    }
    db.getAllMediaMetadata.mockResolvedValueOnce([previous])
    expect(await link()).toMatchObject({ id: 'old', duration: 10 })
    expect(probe).not.toHaveBeenCalled()

    for (const change of [{ fileSize: original.size + 1 }, { fileLastModified: original.lastModified - 1 }]) {
      db.getAllMediaMetadata.mockResolvedValueOnce([{ ...previous, ...change }])
      const replacement = await link()
      expect(replacement).not.toHaveProperty('id', 'old')
      expect(replacement).toMatchObject({ fileSize: original.size, duration: 2, thumbnailId: undefined })
    }
    expect(db.createMedia).toHaveBeenCalledTimes(2)
    expect(db.writeMediaSourceLink).toHaveBeenCalledTimes(2)
  })

  it('distinguishes two native timestamps within the same millisecond', async () => {
    db.getAllMediaMetadata.mockResolvedValueOnce([{
      id: 'old', storageType: 'path', filePath: source, fileSize: picked.size,
      fileLastModified: picked.mtimeMs + 0.25, duration: 10,
    }])
    const result = await mediaLibraryService.importPickedMedia([{ ...picked, mtimeMs: picked.mtimeMs + 0.75 }], 'project')
    expect(result).toMatchObject([{ duration: 2 }])
  })
})
