import { afterEach, describe, expect, it, vi } from 'vitest'
import { chooseExportDestination, writeBlobToDestination } from './destination'

describe('chooseExportDestination on the desktop', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  function stubDesktop(chosenPath = '/out/cut.mp4') {
    const writeBeside = vi.fn(async () => '/out/cut.srt')
    const writeBinaryFile = vi.fn(async (_destPath: string, data: Uint8Array) => ({
      ok: true as const,
      bytesWritten: data.byteLength,
    }))
    vi.stubGlobal('window', {
      editorHost: {
        files: {
          pickSavePath: vi.fn(async () => chosenPath),
          statPaths: vi.fn(async () => ({ [chosenPath]: { size: 42 } })),
          writeBinaryFile,
        },
        captions: { writeBeside },
      },
    })
    return { writeBeside, writeBinaryFile }
  }

  it('writes the sidecar cues beside the chosen video through the engine', async () => {
    const { writeBeside } = stubDesktop()
    const choice = await chooseExportDestination({ container: 'mp4', baseName: 'cut', native: true })
    if (choice.status !== 'chosen') throw new Error(`expected a destination, got ${choice.status}`)
    const cues = [{ start: 1, end: 2, text: 'Hello' }]

    expect(await choice.destination.commit({ cues })).toBe(42)
    expect(writeBeside).toHaveBeenCalledWith(cues, '/out/cut.mp4')
  })

  it('writes no subtitle file without sidecar cues', async () => {
    const { writeBeside } = stubDesktop()
    const choice = await chooseExportDestination({ container: 'mp4', baseName: 'cut', native: true })
    if (choice.status !== 'chosen') throw new Error(`expected a destination, got ${choice.status}`)

    expect(await choice.destination.commit()).toBe(42)
    expect(writeBeside).not.toHaveBeenCalled()
  })

  it('writes Smart Copy blobs directly to an absolute OS path via window.editorHost.files.writeBinaryFile (ARCH2-01)', async () => {
    const targetPath = 'C:\\Exports\\Smart Copy\\final-cut.mp4'
    const { writeBinaryFile } = stubDesktop(targetPath)
    const choice = await chooseExportDestination({ container: 'mp4', baseName: 'final-cut' })
    if (choice.status !== 'chosen') throw new Error(`expected a destination, got ${choice.status}`)

    const payload = new Uint8Array([0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70])
    const blob = new Blob([payload], { type: 'video/mp4' })
    const written = await writeBlobToDestination(
      choice.destination,
      blob,
      new AbortController().signal,
    )

    expect(written).toBe(payload.byteLength)
    expect(writeBinaryFile).toHaveBeenCalledTimes(1)
    expect(writeBinaryFile).toHaveBeenCalledWith(targetPath, payload)
  })

  it('aborts writeBlobToDestination cleanly without writing when cancelled', async () => {
    const { writeBinaryFile } = stubDesktop('/Users/editor/Exports/cancelled.mp4')
    const choice = await chooseExportDestination({ container: 'mp4', baseName: 'cancelled' })
    if (choice.status !== 'chosen') throw new Error(`expected a destination, got ${choice.status}`)

    const controller = new AbortController()
    controller.abort()
    await expect(
      writeBlobToDestination(choice.destination, new Blob([new Uint8Array([1, 2, 3])]), controller.signal),
    ).rejects.toThrow('Export cancelled')
    expect(writeBinaryFile).not.toHaveBeenCalled()
  })
})
