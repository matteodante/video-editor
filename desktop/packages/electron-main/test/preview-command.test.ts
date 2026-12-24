import { beforeEach, describe, expect, it, vi } from 'vitest'
import { DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL, DOCUMENT_PREVIEW_COMMAND_CHANNEL } from '../src/channels'
import { documentBridge, registerDocumentIpc, type DocumentHost } from '../src/document-ipc'
import { handlePlaybackMessage, syncPlaybackWithSession } from '../src/engine-worker-playback'
import { createWorkerState, type NativePlayback, type WorkerContext } from '../src/engine-worker-types'

const orbit = (yawDeg: number) => ({
  op: 'steerCamera' as const,
  composition_id: null,
  camera_id: 'eye',
  frame: 12,
  move: { type: 'orbit' as const, yawDeg, pitchDeg: 0 },
  keyed: [],
})

describe('previewCommand in the engine worker', () => {
  let calls: string[]
  let posted: unknown[]
  let ctx: WorkerContext

  const send = (msg: Record<string, unknown>) => handlePlaybackMessage(ctx, msg, vi.fn())
  const preview = (yawDeg: number, compositionId?: string) =>
    send({ type: 'previewCommand', commandJson: JSON.stringify(orbit(yawDeg)), compositionId })
  const settled = () => new Promise((resolve) => setImmediate(resolve))

  beforeEach(() => {
    calls = []
    posted = []
    const playback = {
      previewCommand: (_session: unknown, json: string, compositionId?: string) => {
        const { yawDeg } = (JSON.parse(json) as ReturnType<typeof orbit>).move
        if (yawDeg < 0) throw new Error('the track of camera `eye` is locked')
        calls.push(`preview:${yawDeg}:${compositionId ?? 'root'}`)
      },
      clearPreviewPatch: () => calls.push('clear'),
      syncFromSession: () => calls.push('sync'),
    }
    const state = createWorkerState()
    state.session = {} as WorkerContext['state']['session']
    state.playback = playback as unknown as NativePlayback
    ctx = {
      addon: {} as WorkerContext['addon'],
      port: { postMessage: (message: unknown) => posted.push(message) } as unknown as WorkerContext['port'],
      state,
    }
  })

  it('draws only the newest of a burst', async () => {
    for (const yaw of [1, 2, 3]) preview(yaw, 'comp-1')
    expect(calls).toEqual([])
    await settled()
    expect(calls).toEqual(['preview:3:comp-1'])
    await settled()
    expect(calls).toHaveLength(1)
    ctx.state.activeCompositionId = 'comp-2'
    preview(4)
    await settled()
    expect(calls).toEqual(['preview:3:comp-1', 'preview:4:comp-2'])
  })

  it('drops a preview that a commit or a clear overtook', async () => {
    preview(1)
    syncPlaybackWithSession(ctx)
    preview(2)
    send({ type: 'clearPreviewPatch', compositionId: null })
    await settled()
    expect(calls).toEqual(['sync', 'clear'])
  })

  it('reports a command the engine refuses and goes on', async () => {
    preview(-1)
    await settled()
    expect(posted).toEqual([
      { type: 'commandError', what: 'previewCommand', message: 'the track of camera `eye` is locked' },
    ])
    preview(5)
    await settled()
    expect(calls).toEqual(['preview:5:root'])
  })
})

describe('the document channels', () => {
  it('carry a command from the window to the engine host', () => {
    const listeners = new Map<string, (event: unknown, payload: unknown) => void>()
    const host = {
      documentSnapshot: vi.fn(),
      documentPatch: vi.fn(),
      previewCommand: vi.fn(),
      clearPreviewPatch: vi.fn(),
    } satisfies DocumentHost
    const ipcMain = { on: (channel: string, listener: never) => listeners.set(channel, listener) }
    registerDocumentIpc(ipcMain as never, () => host, (media) => media ?? {})
    const bridge = documentBridge({
      send: (channel: string, payload: unknown) => listeners.get(channel)?.({}, structuredClone(payload)),
    })
    bridge.previewCommand?.(orbit(9), 'comp-1')
    expect(host.previewCommand).toHaveBeenCalledWith(JSON.stringify(orbit(9)), 'comp-1')
    bridge.clearPreviewPatch?.()
    expect(host.clearPreviewPatch).toHaveBeenCalledWith(undefined)
    expect([...listeners.keys()]).toEqual(
      expect.arrayContaining([DOCUMENT_PREVIEW_COMMAND_CHANNEL, DOCUMENT_CLEAR_PREVIEW_PATCH_CHANNEL]),
    )
  })
})
