import { afterEach, describe, expect, it, vi } from 'vitest'
import { chooseExportDestination } from './destination'

describe('chooseExportDestination on the desktop', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  function stubDesktop() {
    const writeBeside = vi.fn(async () => '/out/cut.srt')
    vi.stubGlobal('window', {
      editorHost: {
        files: {
          pickSavePath: vi.fn(async () => '/out/cut.mp4'),
          statPaths: vi.fn(async () => ({ '/out/cut.mp4': { size: 42 } })),
        },
        captions: { writeBeside },
      },
    })
    return writeBeside
  }

  it('writes the sidecar cues beside the chosen video through the engine', async () => {
    const writeBeside = stubDesktop()
    const choice = await chooseExportDestination({ container: 'mp4', baseName: 'cut', native: true })
    if (choice.status !== 'chosen') throw new Error(`expected a destination, got ${choice.status}`)
    const cues = [{ start: 1, end: 2, text: 'Hello' }]

    expect(await choice.destination.commit({ cues })).toBe(42)
    expect(writeBeside).toHaveBeenCalledWith(cues, '/out/cut.mp4')
  })

  it('writes no subtitle file without sidecar cues', async () => {
    const writeBeside = stubDesktop()
    const choice = await chooseExportDestination({ container: 'mp4', baseName: 'cut', native: true })
    if (choice.status !== 'chosen') throw new Error(`expected a destination, got ${choice.status}`)

    expect(await choice.destination.commit()).toBe(42)
    expect(writeBeside).not.toHaveBeenCalled()
  })
})
