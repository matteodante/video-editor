import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { withLocalModelPacks } from './local-model-packs'
import type { Dialog, IpcMain } from 'electron'
import * as fs from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ModelDownloadProgress } from '@editor/host-bridge'
import {
  decodeSubtitleBytes,
  DOWNLOAD_CANCELLED,
  downloadModel,
  downloadToPart,
  writeAll,
  isAllowedModelHost,
  registerAiIpc,
  registerCaptionsIpc,
  removeEarlierWhisperCache,
  resolveShippedAi,
} from './ai-host'
import {
  AI_DOWNLOAD_MODEL_CHANNEL,
  AI_MODELS_CHANNEL,
  AI_PAUSES_CHANNEL,
  AI_SCENE_CUTS_CHANNEL,
  AI_SONG_BEATS_CHANNEL,
  AI_TRANSCRIBE_CHANNEL,
  AI_TRANSCRIBE_CANCEL_CHANNEL,
  AI_TRANSCRIBE_PROGRESS_CHANNEL,
  CAPTIONS_OPEN_FILE_CHANNEL,
  CAPTIONS_SAVE_FILE_CHANNEL,
  CAPTIONS_WRITE_BESIDE_CHANNEL,
} from './channels'
import type { EngineHost, VisionModelInfo } from './engine-host'

describe('resolveShippedAi: the runtime', () => {
  const shellDir = path.resolve('/repo/video-editor/desktop/apps/standalone/dist')
  const dylib = (root: string) => path.join(root, 'vendor/onnxruntime/macos-arm64/libonnxruntime.dylib')
  const resolve = (existing: readonly string[], overrides: Partial<Parameters<typeof resolveShippedAi>[0]> = {}) =>
    resolveShippedAi({
      isPackaged: false,
      resourcesPath: path.resolve('/App.app/Contents/Resources'),
      shellDir,
      env: {},
      platform: 'darwin',
      existsSync: (p) => existing.includes(p),
      ...overrides,
    }).runtimePath

  it('prefers EDITOR_ONNXRUNTIME_PATH, even when missing', () => {
    expect(resolve([], { env: { EDITOR_ONNXRUNTIME_PATH: '/opt/ort/lib.dylib' }, isPackaged: true })).toBe(
      path.resolve('/opt/ort/lib.dylib'),
    )
  })

  it('uses the copy in the packaged resources', () => {
    expect(resolve([], { isPackaged: true })).toBe(
      path.resolve('/App.app/Contents/Resources/onnxruntime/libonnxruntime.dylib'),
    )
    expect(resolve([], { isPackaged: true, platform: 'win32' })).toBe(
      path.resolve('/App.app/Contents/Resources/onnxruntime/onnxruntime.dll'),
    )
  })

  it('finds the vendored runtime at the monorepo root in development', () => {
    expect(resolve([dylib(path.resolve('/repo'))])).toBe(dylib(path.resolve('/repo')))
  })

  it('names the vendored runtime beside vendor/ffmpeg when it was not fetched', () => {
    const editorRoot = path.resolve('/repo/video-editor')
    expect(resolve([path.join(editorRoot, 'vendor/ffmpeg')])).toBe(dylib(editorRoot))
  })

  it('falls back to a path under the shell when nothing is vendored', () => {
    expect(resolve([])).toBe(dylib(shellDir))
  })
})

describe('resolveShippedAi: the models', () => {
  const resolve = (isPackaged: boolean, existing: readonly string[] = [], env: NodeJS.ProcessEnv = {}) =>
    resolveShippedAi({
      isPackaged,
      resourcesPath: path.resolve('/App.app/Contents/Resources'),
      shellDir: path.resolve('/repo/video-editor/desktop/apps/standalone/dist'),
      env,
      existsSync: (p) => existing.includes(p),
    }).bundledModelsDir

  it('uses the models in the packaged resources, the fetched ones in development, and EDITOR_MODELS_DIR over both', () => {
    const fetched = path.resolve('/repo/vendor/models')
    expect(resolve(true)).toBe(path.resolve('/App.app/Contents/Resources/models'))
    expect(resolve(false, [fetched])).toBe(fetched)
    expect(resolve(true, [], { EDITOR_MODELS_DIR: '/opt/models' })).toBe(path.resolve('/opt/models'))
  })
})

type FakeRoute = (signal: AbortSignal) => Response

function fakeFetch(routes: Record<string, FakeRoute>): { fetch: typeof fetch; requested: string[] } {
  const requested: string[] = []
  const fetchImpl = async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const url = String(input instanceof Request ? input.url : input)
    requested.push(url)
    expect(init?.redirect).toBe('manual')
    const route = routes[url]
    if (!route) throw new Error(`unexpected request ${url}`)
    return route(init!.signal!)
  }
  return { fetch: fetchImpl, requested }
}

const bytes = (...values: number[]) => new Uint8Array(values)
const body = (...chunks: Uint8Array[]) =>
  new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(chunk)
      controller.close()
    },
  })
const redirect = (location: string): FakeRoute => () => new Response(null, { status: 302, headers: { location } })

let tmp = ''
beforeEach(async () => {
  tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-ai-host-'))
})
afterEach(async () => {
  await fs.rm(tmp, { recursive: true, force: true })
})

describe('downloadToPart', () => {
  it('handles short writes and rejects a stalled writer', async () => {
    const output: number[] = []
    await writeAll({ write: async (data) => {
      output.push(data[0]!)
      return { bytesWritten: 1 }
    } }, bytes(1, 2, 3))
    expect(output).toEqual([1, 2, 3])
    await expect(writeAll({ write: async () => ({ bytesWritten: 0 }) }, bytes(1))).rejects.toThrow(/progress/)
  })

  it('resumes a partial transfer and cancels an unconsumed error response', async () => {
    const partPath = path.join(tmp, 'partial')
    await fs.writeFile(partPath, bytes(1, 2))
    const cancel = vi.fn()
    let calls = 0
    await downloadToPart({
      url: 'https://huggingface.co/m', partPath, signal: new AbortController().signal, maxBytes: 4,
      fetch: async (_url, init) => {
        expect(new Headers(init?.headers).get('Range')).toBe('bytes=2-')
        if (++calls === 1) return new Response(new ReadableStream({ cancel }), { status: 503 })
        return new Response(bytes(3, 4), { status: 206, headers: { 'Content-Range': 'bytes 2-3/4' } })
      },
    })
    expect(cancel).toHaveBeenCalledOnce()
    expect([...(await fs.readFile(partPath))]).toEqual([1, 2, 3, 4])
  })

  it('follows allowed https redirects (huggingface.co -> cdn-lfs.hf.co) and reports bytes received', async () => {
    const { fetch, requested } = fakeFetch({
      'https://huggingface.co/onnx-community/a.onnx': redirect('https://cdn-lfs.hf.co/blob/a'),
      'https://cdn-lfs.hf.co/blob/a': () => new Response(body(bytes(1, 2), bytes(3)), { status: 200 }),
    })
    const partPath = path.join(tmp, 'm/a.onnx.part')
    const received: number[] = []
    await downloadToPart({
      url: 'https://huggingface.co/onnx-community/a.onnx',
      partPath,
      signal: new AbortController().signal,
      fetch,
      maxBytes: 3,
      onBytes: (n) => received.push(n),
    })
    expect(requested).toEqual(['https://huggingface.co/onnx-community/a.onnx', 'https://cdn-lfs.hf.co/blob/a'])
    expect([...(await fs.readFile(partPath))]).toEqual([1, 2, 3])
    expect(received).toEqual([2, 3])
  })

  it('refuses a redirect to plain http and leaves no .part file', async () => {
    const { fetch, requested } = fakeFetch({
      'https://huggingface.co/a.onnx': redirect('http://cdn-lfs.hf.co/blob/a'),
    })
    const partPath = path.join(tmp, 'a.onnx.part')
    await fs.writeFile(partPath, 'stale')
    await expect(
      downloadToPart({ url: 'https://huggingface.co/a.onnx', partPath, signal: new AbortController().signal, fetch }),
    ).rejects.toThrow(/not https/)
    expect(requested).toEqual(['https://huggingface.co/a.onnx'])
    await expect(fs.stat(partPath)).rejects.toThrow()
  })

  it('refuses redirects to arbitrary https hosts and leaves no .part file (#47)', async () => {
    const { fetch, requested } = fakeFetch({
      'https://huggingface.co/a.onnx': redirect('https://evil.example/blob/a'),
    })
    const partPath = path.join(tmp, 'a.onnx.part')
    await fs.writeFile(partPath, 'stale')
    await expect(
      downloadToPart({ url: 'https://huggingface.co/a.onnx', partPath, signal: new AbortController().signal, fetch }),
    ).rejects.toThrow(/disallowed host/)
    expect(requested).toEqual(['https://huggingface.co/a.onnx'])
    await expect(fs.stat(partPath)).rejects.toThrow()
    expect(isAllowedModelHost('cdn-lfs-us-1.huggingface.co')).toBe(true)
    expect(isAllowedModelHost('cas-bridge.xethub.hf.co')).toBe(true)
    expect(isAllowedModelHost('huggingface.co.evil.example')).toBe(false)
  })

  it('refuses downloads whose Content-Length or streamed body exceeds maxBytes (#47)', async () => {
    const partPath = path.join(tmp, 'big.onnx.part')
    const declaredBig = fakeFetch({
      'https://huggingface.co/big.onnx': () =>
        new Response(body(bytes(1, 2)), { status: 200, headers: { 'content-length': '100' } }),
    })
    await expect(
      downloadToPart({
        url: 'https://huggingface.co/big.onnx',
        partPath,
        signal: new AbortController().signal,
        fetch: declaredBig.fetch,
        maxBytes: 10,
      }),
    ).rejects.toThrow(/exceeds maximum size/)
    await expect(fs.stat(partPath)).rejects.toThrow()

    const streamedBig = fakeFetch({
      'https://huggingface.co/stream.onnx': () => new Response(body(bytes(1, 2, 3), bytes(4, 5, 6)), { status: 200 }),
    })
    await expect(
      downloadToPart({
        url: 'https://huggingface.co/stream.onnx',
        partPath,
        signal: new AbortController().signal,
        fetch: streamedBig.fetch,
        maxBytes: 4,
      }),
    ).rejects.toThrow(/exceeds maximum size/)
    await expect(fs.stat(partPath)).rejects.toThrow()
  })

  it('rejects an HTTP error', async () => {
    const { fetch } = fakeFetch({ 'https://huggingface.co/a.onnx': () => new Response('gone', { status: 404 }) })
    await expect(
      downloadToPart({
        url: 'https://huggingface.co/a.onnx',
        partPath: path.join(tmp, 'a.onnx.part'),
        signal: new AbortController().signal,
        fetch,
      }),
    ).rejects.toThrow(/HTTP 404/)
  })

  it('deletes the .part file when cancelled mid-stream', async () => {
    const controller = new AbortController()
    const { fetch } = fakeFetch({
      'https://huggingface.co/a.onnx': (signal) =>
        new Response(
          new ReadableStream<Uint8Array>({
            start(stream) {
              stream.enqueue(bytes(1, 2, 3))
              signal.addEventListener('abort', () => stream.error(signal.reason))
            },
          }),
          { status: 200 },
        ),
    })
    const partPath = path.join(tmp, 'a.onnx.part')
    await expect(
      downloadToPart({
        url: 'https://huggingface.co/a.onnx',
        partPath,
        signal: controller.signal,
        fetch,
        onBytes: () => controller.abort(),
      }),
    ).rejects.toThrow(DOWNLOAD_CANCELLED)
    await expect(fs.stat(partPath)).rejects.toThrow()
  })
})

describe('downloadToPart over Node fetch', () => {
  let server: http.Server
  let origin = ''
  beforeAll(async () => {
    server = http.createServer((req, res) => {
      if (req.url === '/a.onnx') {
        res.writeHead(302, { location: '/blob/a' }).end()
      } else if (req.url === '/blob/a') {
        res.writeHead(200)
        res.write(Buffer.from([1, 2]))
        setTimeout(() => res.end(Buffer.from([3])), 10)
      } else if (req.url === '/slow') {
        res.writeHead(200)
        res.write(Buffer.from([1, 2, 3]))
      } else {
        res.writeHead(404).end()
      }
    })
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
    const address = server.address()
    origin = `http://127.0.0.1:${typeof address === 'object' && address ? address.port : 0}`
  })
  afterAll(async () => {
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
  })
  const localFetch: typeof fetch = (input, init) =>
    fetch(String(input instanceof Request ? input.url : input).replace('https://huggingface.co', origin), init)

  it('reads a relative manual redirect and streams the body', async () => {
    const partPath = path.join(tmp, 'a.onnx.part')
    await downloadToPart({
      url: 'https://huggingface.co/a.onnx',
      partPath,
      signal: new AbortController().signal,
      fetch: localFetch,
    })
    expect([...(await fs.readFile(partPath))]).toEqual([1, 2, 3])
  })

  it('aborts a body that is still arriving', async () => {
    const controller = new AbortController()
    const partPath = path.join(tmp, 'slow.part')
    await expect(
      downloadToPart({
        url: 'https://huggingface.co/slow',
        partPath,
        signal: controller.signal,
        fetch: localFetch,
        onBytes: () => controller.abort(),
      }),
    ).rejects.toThrow(DOWNLOAD_CANCELLED)
    await expect(fs.stat(partPath)).rejects.toThrow()
  })
})

describe('downloadModel', () => {
  const model = (dir: string): VisionModelInfo => ({
    id: 'whisper-test',
    label: 'Whisper Test',
    licence: 'MIT',
    installed: false,
    missing: ['b.onnx', 'c.json'],
    downloadBytes: 6,
    installedBytes: 1,
    path: dir,
    files: [
      { name: 'a.onnx', url: 'https://huggingface.co/a.onnx', sha256: 'aa', bytes: 1 },
      { name: 'b.onnx', url: 'https://huggingface.co/b.onnx', sha256: 'bb', bytes: 3 },
      { name: 'c.json', url: 'https://huggingface.co/c.json', sha256: 'cc', bytes: 2 },
    ],
  })

  it('downloads only the missing files and installs each once its .part file is complete', async () => {
    const modelDir = path.join(tmp, 'models/whisper-test')
    const { fetch, requested } = fakeFetch({
      'https://huggingface.co/b.onnx': () => new Response(body(bytes(1, 2, 3)), { status: 200 }),
      'https://huggingface.co/c.json': () => new Response(body(bytes(4, 5)), { status: 200 }),
    })
    const installed: Array<{ name: string; part: number[] }> = []
    const progress: ModelDownloadProgress[] = []
    await downloadModel({
      host: {
        visionModels: async () => [model(modelDir)],
        visionInstallPart: async (_root, modelId, fileName) => {
          expect(modelId).toBe('whisper-test')
          const part = path.join(modelDir, `${fileName}.part`)
          installed.push({ name: fileName, part: [...(await fs.readFile(part))] })
          await fs.rename(part, path.join(modelDir, fileName))
        },
      },
      modelsRoot: path.join(tmp, 'models'),
      modelId: 'whisper-test',
      signal: new AbortController().signal,
      fetch,
      onProgress: (p) => progress.push(p),
    })
    expect(requested).toEqual(['https://huggingface.co/b.onnx', 'https://huggingface.co/c.json'])
    expect(installed).toEqual([
      { name: 'b.onnx', part: [1, 2, 3] },
      { name: 'c.json', part: [4, 5] },
    ])
    expect(progress[0]).toEqual({ modelId: 'whisper-test', receivedBytes: 0, totalBytes: 5 })
    expect(progress.at(-1)).toEqual({ modelId: 'whisper-test', receivedBytes: 5, totalBytes: 5 })
  })

  it('aborts a model file that streams more bytes than its manifest declares (#47)', async () => {
    const modelDir = path.join(tmp, 'models/whisper-test')
    const { fetch } = fakeFetch({
      'https://huggingface.co/b.onnx': () => new Response(body(bytes(1, 2, 3, 4)), { status: 200 }),
    })
    let installed = false
    await expect(
      downloadModel({
        host: {
          visionModels: async () => [model(modelDir)],
          visionInstallPart: async () => {
            installed = true
          },
        },
        modelsRoot: path.join(tmp, 'models'),
        modelId: 'whisper-test',
        signal: new AbortController().signal,
        fetch,
        onProgress: () => {},
      }),
    ).rejects.toThrow(/exceeds maximum size/)
    expect(installed).toBe(false)
  })

  it('stops at a checksum mismatch the engine reports', async () => {
    const modelDir = path.join(tmp, 'models/whisper-test')
    const { fetch, requested } = fakeFetch({
      'https://huggingface.co/b.onnx': () => new Response(body(bytes(9, 9, 9)), { status: 200 }),
    })
    await expect(
      downloadModel({
        host: {
          visionModels: async () => [model(modelDir)],
          visionInstallPart: async (_root, _id, fileName) => {
            await fs.rm(path.join(modelDir, `${fileName}.part`))
            throw new Error(`checksum mismatch for ${fileName}`)
          },
        },
        modelsRoot: path.join(tmp, 'models'),
        modelId: 'whisper-test',
        signal: new AbortController().signal,
        fetch,
        onProgress: () => {},
      }),
    ).rejects.toThrow('checksum mismatch for b.onnx')
    expect(requested).toEqual(['https://huggingface.co/b.onnx'])
  })

  it('rejects an unknown model before any request', async () => {
    const { fetch, requested } = fakeFetch({})
    await expect(
      downloadModel({
        host: { visionModels: async () => [model(tmp)], visionInstallPart: async () => {} },
        modelsRoot: tmp,
        modelId: '../escape',
        signal: new AbortController().signal,
        fetch,
        onProgress: () => {},
      }),
    ).rejects.toThrow('unknown model')
    expect(requested).toEqual([])
  })
})

type Handler = (event: unknown, ...args: unknown[]) => unknown

function fakeIpc() {
  const handlers = new Map<string, Handler>()
  const sent: Array<{ channel: string; payload: unknown }> = []
  const event = { sender: { isDestroyed: () => false, send: (channel: string, payload: unknown) => sent.push({ channel, payload }) } }
  return {
    ipcMain: { handle: (channel: string, fn: Handler) => handlers.set(channel, fn) } as unknown as IpcMain,
    sent,
    invoke: (channel: string, ...args: unknown[]) => Promise.resolve(handlers.get(channel)!(event, ...args)),
  }
}

describe('removeEarlierWhisperCache', () => {
  it('deletes the Whisper folders of the earlier Node worker and leaves the engine models', async () => {
    const write = async (rel: string) => {
      await fs.mkdir(path.dirname(path.join(tmp, rel)), { recursive: true })
      await fs.writeFile(path.join(tmp, rel), 'x')
    }
    await write('onnx-community/whisper-base_timestamped/onnx/encoder_model.onnx')
    await write('onnx-community/whisper-large-v3-turbo/config.json')
    await write('whisper-base/onnx/encoder_model.onnx')

    expect((await removeEarlierWhisperCache(tmp)).sort()).toEqual(['whisper-base_timestamped', 'whisper-large-v3-turbo'])
    expect((await fs.readdir(tmp)).sort()).toEqual(['whisper-base'])
    expect(await fs.readdir(path.join(tmp, 'whisper-base/onnx'))).toEqual(['encoder_model.onnx'])
  })

  it('keeps other files in the folder and does nothing without one', async () => {
    await fs.mkdir(path.join(tmp, 'onnx-community/whisper-tiny'), { recursive: true })
    await fs.writeFile(path.join(tmp, 'onnx-community/notes.txt'), 'x')

    expect(await removeEarlierWhisperCache(tmp)).toEqual(['whisper-tiny'])
    expect(await fs.readdir(path.join(tmp, 'onnx-community'))).toEqual(['notes.txt'])
    expect(await removeEarlierWhisperCache(path.join(tmp, 'missing'))).toEqual([])
  })
})

describe('registerAiIpc', () => {
  it('remembers cancellation before the local pack is verified', async () => {
    const ipc = fakeIpc()
    const transcribeMedia = vi.fn()
    const host = { visionModels: async () => [{ id: 'm', files: [] }], transcribeMedia, transcribeCancel: vi.fn() }
    registerAiIpc({ ipcMain: ipc.ipcMain, getHost: () => host as unknown as EngineHost,
      modelsRoot: tmp, bundledModelsDir: tmp, runtimePath: '/ort', offlineOnly: true })
    const pending = ipc.invoke(AI_TRANSCRIBE_CHANNEL, { jobId: 'j', modelId: 'm', absPath: '/clip.mp4' })
    await ipc.invoke(AI_TRANSCRIBE_CANCEL_CHANNEL, 'j')
    await expect(pending).rejects.toThrow(/cancelled/)
    expect(transcribeMedia).not.toHaveBeenCalled()
  })

  it('transcribes in the engine with the models root and runtime path, pushing polled progress', async () => {
    const ipc = fakeIpc()
    const requests: unknown[] = []
    let polled: () => void = () => {}
    const firstPoll = new Promise<void>((resolve) => (polled = resolve))
    const host = {
      transcribeProgress: async () => {
        polled()
        return { stage: 'transcribing', progress: 0.5 }
      },
      transcribeMedia: async (req: unknown) => {
        requests.push(req)
        await firstPoll
        return JSON.stringify({ language: 'en', segments: [{ text: 'hi', start: 0, end: 1, words: [] }] })
      },
    } as unknown as EngineHost
    registerAiIpc({ ipcMain: ipc.ipcMain, getHost: () => host, modelsRoot: '/data/models', bundledModelsDir: '/app/models', runtimePath: '/ort/lib.dylib' })

    const transcript = await ipc.invoke(AI_TRANSCRIBE_CHANNEL, {
      jobId: 'job-1',
      absPath: '/media/clip.mp4',
      modelId: 'whisper-base',
      language: 'en',
    })

    expect(transcript).toEqual({ language: 'en', segments: [{ text: 'hi', start: 0, end: 1, words: [] }] })
    expect(requests).toEqual([
      {
        jobId: 'job-1',
        path: path.resolve('/media/clip.mp4'),
        modelsRoot: '/data/models',
        runtimePath: '/ort/lib.dylib',
        modelId: 'whisper-base',
        language: 'en',
        allowOverBudget: undefined,
      },
    ])
    expect(ipc.sent).toContainEqual({
      channel: AI_TRANSCRIBE_PROGRESS_CHANNEL,
      payload: { key: 'job-1', progress: { stage: 'transcribing', progress: 0.5 } },
    })
  })

  it('asks the engine for pauses with the transcript as JSON', async () => {
    const ipc = fakeIpc()
    const calls: unknown[] = []
    const host = {
      transcriptPauses: async (...args: unknown[]) => {
        calls.push(args)
        return [{ start: 1, end: 2 }]
      },
    } as unknown as EngineHost
    registerAiIpc({ ipcMain: ipc.ipcMain, getHost: () => host, modelsRoot: '/m', bundledModelsDir: '/b', runtimePath: '/r' })
    const transcript = { segments: [], silences: [{ start: 1, end: 2 }] }

    const pauses = await ipc.invoke(AI_PAUSES_CHANNEL, transcript, 0.5, { start: 0, end: 10 })

    expect(pauses).toEqual([{ start: 1, end: 2 }])
    expect(calls).toEqual([[JSON.stringify(transcript), 0.5, { start: 0, end: 10 }]])
  })

  it('finds the beats with the models the app ships with', async () => {
    const ipc = fakeIpc()
    const calls: unknown[] = []
    const host = {
      songBeats: async (...args: unknown[]) => {
        calls.push(args)
        return null
      },
    } as unknown as EngineHost
    registerAiIpc({ ipcMain: ipc.ipcMain, getHost: () => host, modelsRoot: '/m', bundledModelsDir: '/b', runtimePath: '/r' })

    expect(await ipc.invoke(AI_SONG_BEATS_CHANNEL, '/media/song.wav')).toBeNull()
    expect(calls).toEqual([[path.resolve('/media/song.wav'), '/b', '/r']])
  })

  it('asks the engine for the scene cuts of the file at its full path', async () => {
    const ipc = fakeIpc()
    const host = { sceneCuts: async (file: string) => (file === path.resolve('/media/take.mp4') ? [1.5, 4] : []) }
    registerAiIpc({
      ipcMain: ipc.ipcMain,
      getHost: () => host as unknown as EngineHost,
      modelsRoot: '/m',
      bundledModelsDir: '/b',
      runtimePath: '/r',
    })

    expect(await ipc.invoke(AI_SCENE_CUTS_CHANNEL, '/media/take.mp4')).toEqual([1.5, 4])
  })
})

describe('registerCaptionsIpc', () => {
  const saved = { open: process.env.EDITOR_OPEN_DIALOG_PATH, save: process.env.EDITOR_SAVE_DIALOG_PATH }
  afterEach(() => {
    for (const [key, value] of [
      ['EDITOR_OPEN_DIALOG_PATH', saved.open],
      ['EDITOR_SAVE_DIALOG_PATH', saved.save],
    ] as const) {
      if (value === undefined) delete process.env[key]
      else process.env[key] = value
    }
  })

  const register = (host: Partial<EngineHost>) => {
    const ipc = fakeIpc()
    registerCaptionsIpc({
      ipcMain: ipc.ipcMain,
      dialog: {} as Dialog,
      getHost: () => host as EngineHost,
      getWindow: () => null,
    })
    return ipc
  }

  it('opens a subtitle file, taking the format from its extension', async () => {
    const file = path.join(tmp, 'Clip.VTT')
    await fs.writeFile(file, 'WEBVTT\n\n00:00.000 --> 00:01.000\nhello\n')
    process.env.EDITOR_OPEN_DIALOG_PATH = file
    const parsed: Array<{ text: string; format: string }> = []
    const ipc = register({
      subtitlesParse: async (text, format) => {
        parsed.push({ text, format })
        return [{ start: 0, end: 1, text: 'hello' }]
      },
    })
    expect(await ipc.invoke(CAPTIONS_OPEN_FILE_CHANNEL)).toEqual({
      path: file,
      format: 'vtt',
      cues: [{ start: 0, end: 1, text: 'hello' }],
    })
    expect(parsed).toEqual([{ text: 'WEBVTT\n\n00:00.000 --> 00:01.000\nhello\n', format: 'vtt' }])
  })

  it('decodes UTF-8 BOM, UTF-16 LE/BE, and Windows-1252 subtitle files on import (#45)', async () => {
    // Windows-1252: "Café — €5" (0xE9 = é, 0x97 = —, 0x80 = €)
    const win1252 = Uint8Array.from([0x43, 0x61, 0x66, 0xe9, 0x20, 0x97, 0x20, 0x80, 0x35])
    expect(decodeSubtitleBytes(win1252)).toBe('Café — €5')

    // UTF-8 with BOM
    const utf8Bom = Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from('WEBVTT\n', 'utf8')])
    expect(decodeSubtitleBytes(utf8Bom)).toBe('WEBVTT\n')

    // UTF-16 LE with BOM
    const utf16Le = Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from('1\n00:00:00,000 --> 00:00:01,000\nCafé\n', 'utf16le')])
    expect(decodeSubtitleBytes(utf16Le)).toBe('1\n00:00:00,000 --> 00:00:01,000\nCafé\n')

    // UTF-16 BE with BOM ("Hi")
    const utf16Be = Uint8Array.from([0xfe, 0xff, 0x00, 0x48, 0x00, 0x69])
    expect(decodeSubtitleBytes(utf16Be)).toBe('Hi')

    // Verify IPC reads non-UTF-8 file cleanly without mangling bytes.
    const file = path.join(tmp, 'win1252.srt')
    await fs.writeFile(file, Buffer.concat([Buffer.from('1\n00:00:00,000 --> 00:00:01,000\n', 'ascii'), Buffer.from(win1252)]))
    process.env.EDITOR_OPEN_DIALOG_PATH = file
    const parsed: string[] = []
    const ipc = register({
      subtitlesParse: async (text) => {
        parsed.push(text)
        return [{ start: 0, end: 1, text: 'Café — €5' }]
      },
    })
    await ipc.invoke(CAPTIONS_OPEN_FILE_CHANNEL)
    expect(parsed).toEqual(['1\n00:00:00,000 --> 00:00:01,000\nCafé — €5'])
  })

  it('saves cues written by the engine to the chosen path', async () => {
    const file = path.join(tmp, 'out/captions.srt')
    process.env.EDITOR_SAVE_DIALOG_PATH = file
    const ipc = register({ subtitlesWrite: async (cues, format) => `${format}:${cues.length}` })
    expect(await ipc.invoke(CAPTIONS_SAVE_FILE_CHANNEL, [{ start: 0, end: 1, text: 'a' }], 'srt')).toBe(file)
    expect(await fs.readFile(file, 'utf8')).toBe('srt:1')
    await expect(ipc.invoke(CAPTIONS_SAVE_FILE_CHANNEL, [], 'txt')).rejects.toThrow('unsupported subtitle format')
  })

  it('writes the engine\'s SRT beside a video and never replaces an existing file', async () => {
    const dir = path.join(tmp, 'beside')
    await fs.mkdir(dir, { recursive: true })
    await fs.writeFile(path.join(dir, 'cut.srt'), 'kept')
    const written: Array<{ count: number; format: string }> = []
    const ipc = register({
      subtitlesWrite: async (cues, format) => {
        written.push({ count: cues.length, format })
        return `engine ${format} ${cues.map((c) => c.text).join('|')}`
      },
    })
    const cues = [{ start: 0, end: 1, text: 'a' }, { start: 1, end: 2, text: 'b' }]

    const first = await ipc.invoke(CAPTIONS_WRITE_BESIDE_CHANNEL, cues, path.join(dir, 'cut.mp4'))
    const second = await ipc.invoke(CAPTIONS_WRITE_BESIDE_CHANNEL, cues, path.join(dir, 'cut.mov'))

    expect(first).toBe(path.join(dir, 'cut (2).srt'))
    expect(second).toBe(path.join(dir, 'cut (3).srt'))
    expect(await fs.readFile(path.join(dir, 'cut.srt'), 'utf8')).toBe('kept')
    expect(await fs.readFile(first as string, 'utf8')).toBe('engine srt a|b')
    expect(written).toEqual([{ count: 2, format: 'srt' }, { count: 2, format: 'srt' }])
    await expect(ipc.invoke(CAPTIONS_WRITE_BESIDE_CHANNEL, cues, 'relative/cut.mp4')).rejects.toThrow('must be absolute')
  })

  it('gates caption file exports when OperationPolicy denies export while keeping open and timeline reads allowed', async () => {
    const file = path.join(tmp, 'in.srt')
    const outFile = path.join(tmp, 'out.srt')
    const videoFile = path.join(tmp, 'clip.mp4')
    await fs.writeFile(file, '1\n00:00:00,000 --> 00:00:01,000\nhi\n')
    process.env.EDITOR_OPEN_DIALOG_PATH = file
    process.env.EDITOR_SAVE_DIALOG_PATH = outFile
    const ipc = fakeIpc()
    const subtitlesWrite = vi.fn(async () => 'srt')
    registerCaptionsIpc({
      ipcMain: ipc.ipcMain,
      dialog: {} as Dialog,
      getHost: () => ({
        subtitlesParse: async () => [{ start: 0, end: 1, text: 'hi' }],
        subtitlesWrite,
        captionsForProject: async () => [{ start: 0, end: 1, text: 'hi' }],
      }) as unknown as EngineHost,
      getWindow: () => null,
      policy: { authorizeOperation: async () => ({ allowed: false, reason: 'expired' }) },
    })

    await expect(ipc.invoke(CAPTIONS_SAVE_FILE_CHANNEL, [{ start: 0, end: 1, text: 'hi' }], 'srt')).rejects.toThrow('expired')
    await expect(ipc.invoke(CAPTIONS_WRITE_BESIDE_CHANNEL, [{ start: 0, end: 1, text: 'hi' }], videoFile)).rejects.toThrow('expired')
    expect(subtitlesWrite).not.toHaveBeenCalled()
    await expect(fs.stat(outFile)).rejects.toThrow()
    await expect(fs.stat(path.join(tmp, 'clip.srt'))).rejects.toThrow()

    // Read-only caption import and timeline projection still succeed.
    expect(await ipc.invoke(CAPTIONS_OPEN_FILE_CHANNEL)).toMatchObject({ path: file, format: 'srt' })
  })
})

describe('offline model packs', () => {
  const sha256 = createHash('sha256').update('good').digest('hex')

  it('refuses downloads and checks Whisper on listing and again before inference', async () => {
    const ipc = fakeIpc()
    const modelsRoot = path.join(tmp, 'user')
    const bundledModelsDir = path.join(tmp, 'bundled')
    const modelId = 'whisper-base'
    const name = 'encoder.onnx'
    const transcribeMedia = vi.fn(async () => '{"segments":[]}')
    const host = {
      visionModels: async () => [{ id: modelId, label: 'Whisper', installed: true, files: [{ name, sha256, bytes: 4 }] }],
      transcribeMedia,
    } as unknown as EngineHost
    const network = vi.fn(async () => { throw new Error('unexpected network') })
    registerAiIpc({ ipcMain: ipc.ipcMain, getHost: () => host, modelsRoot, bundledModelsDir,
      runtimePath: '/ort', offlineOnly: true, fetch: network })
    await expect(ipc.invoke(AI_DOWNLOAD_MODEL_CHANNEL, modelId)).rejects.toThrow('Offline')
    const request = { modelId, jobId: 'offline', absPath: '/clip.mp4' }
    for (const root of [modelsRoot, bundledModelsDir]) {
      await fs.mkdir(path.join(root, modelId), { recursive: true })
      await fs.writeFile(path.join(root, modelId, name), root === modelsRoot ? 'fake' : 'good')
    }
    expect(await ipc.invoke(AI_MODELS_CHANNEL)).toMatchObject([{ installed: true, readOnly: true }])
    await ipc.invoke(AI_TRANSCRIBE_CHANNEL, request)
    expect(transcribeMedia).toHaveBeenCalledWith(expect.objectContaining({ modelsRoot: bundledModelsDir }))
    await fs.writeFile(path.join(bundledModelsDir, modelId, name), 'fake')
    await expect(ipc.invoke(AI_TRANSCRIBE_CHANNEL, request)).rejects.toThrow('verified')
    expect(await ipc.invoke(AI_MODELS_CHANNEL)).toEqual([])
    await fs.writeFile(path.join(modelsRoot, modelId, name), 'good')
    expect(await ipc.invoke(AI_MODELS_CHANNEL)).toMatchObject([{ installed: true, readOnly: false }])
    expect(transcribeMedia).toHaveBeenCalledTimes(1)
    expect(network).not.toHaveBeenCalled()
  })

  it('serves only pinned, enabled files from a selected local root, rejecting tampering and links', async () => {
    const localModelsDir = path.join(tmp, 'packs')
    const repo = 'Xenova/clip-vit-base-patch32'
    const key = repo + '/config.json'
    const disabled = 'Xenova/clap-htsat-unfused/config.json'
    const link = repo + '/alias.json'
    const serve = withLocalModelPacks({
      offlineOnly: true, modelsRoot: path.join(tmp, 'user'), bundledModelsDir: path.join(tmp, 'bundled'),
      localModelsDir, disabledOptionalFeatures: ['clap'], localModelSha256: {
        [key]: sha256, [disabled]: sha256, [link]: sha256,
      },
    }, () => new Response('ui'))
    for (const file of [key, disabled, repo + '/unknown.json']) {
      await fs.mkdir(path.dirname(path.join(localModelsDir, file)), { recursive: true })
      await fs.writeFile(path.join(localModelsDir, file), 'good')
    }
    const get = (file: string) => serve(new Request('editor://app/__local_models/' + file))
    const result = await get(key)
    expect(result.headers.get('Content-Length')).toBe('4')
    expect(result.headers.get('Cross-Origin-Resource-Policy')).toBe('same-origin')
    expect(await result.text()).toBe('good')
    const deniedRes = await get(disabled)
    expect(deniedRes.status).toBe(404)
    expect(deniedRes.headers.get('Cross-Origin-Resource-Policy')).toBe('same-origin')
    expect((await get(repo + '/unknown.json')).status).toBe(404)
    expect((await get('toString')).status).toBe(404)
    expect((await get('constructor')).status).toBe(404)
    await fs.symlink(path.join(localModelsDir, key), path.join(localModelsDir, link))
    expect((await get(link)).status).toBe(404)
    await fs.writeFile(path.join(localModelsDir, key), 'fake')
    expect((await get(key)).status).toBe(404)
  })

  it('rejects non-GET/HEAD, serves HEAD, blocks kokoro/moss offline, and rejects FIFOs', async () => {
    const localModelsDir = path.join(tmp, 'packs-h2')
    const [key, kokoro, moss, fifo] = [
      'Xenova/clip-vit-base-patch32/config.json', 'onnx-community/kokoro-82m-v1.0-onnx/config.json',
      'openmoss-team/moss-tts-nano-100m-onnx/config.json', 'Xenova/clip-vit-base-patch32/pipe.bin',
    ]
    for (const file of [key, kokoro, moss]) {
      await fs.mkdir(path.dirname(path.join(localModelsDir, file)), { recursive: true })
      await fs.writeFile(path.join(localModelsDir, file), 'good')
    }
    if (process.platform !== 'win32') execFileSync('mkfifo', [path.join(localModelsDir, fifo)])
    const serve = withLocalModelPacks({
      offlineOnly: true, modelsRoot: path.join(tmp, 'u'), bundledModelsDir: path.join(tmp, 'b'),
      localModelsDir, localModelSha256: { [key]: sha256, [kokoro]: sha256, [moss]: sha256, [fifo]: sha256 },
    }, () => new Response('ui'))
    const req = (file: string, method = 'GET') => serve(new Request('editor://app/__local_models/' + file, { method }))
    const head = await req(key, 'HEAD')
    expect([head.status, head.headers.get('Content-Length'), head.headers.get('Content-Type'),
      head.headers.get('Cross-Origin-Resource-Policy'), await head.text()])
      .toEqual([200, '4', 'application/json', 'same-origin', ''])
    const post = await req(key, 'POST')
    expect([post.status, post.headers.get('Allow'), post.headers.get('Cross-Origin-Resource-Policy')])
      .toEqual([405, 'GET, HEAD', 'same-origin'])
    expect([(await req(kokoro)).status, (await req(moss)).status]).toEqual([404, 404])
    if (process.platform !== 'win32') {
      const fifoRes = await req(fifo)
      expect([fifoRes.status, fifoRes.headers.get('Cross-Origin-Resource-Policy')]).toEqual([404, 'same-origin'])
    }
  })
  it('prevents post-verification TOCTOU and leaks zero FileHandles on unconsumed large GETs', async () => {
    const localModelsDir = path.join(tmp, 'packs-toctou')
    const [smallKey, largeKey] = ['Xenova/clip-vit-base-patch32/small.json', 'Xenova/clip-vit-base-patch32/large.onnx']
    const [smallPath, largePath] = [path.join(localModelsDir, smallKey), path.join(localModelsDir, largeKey)]
    const largeBuf = Buffer.alloc(4 * 1024 * 1024 + 64, 0x41)
    const largeSha = createHash('sha256').update(largeBuf).digest('hex')
    await fs.mkdir(path.dirname(smallPath), { recursive: true })
    await fs.writeFile(smallPath, 'good')
    await fs.writeFile(largePath, largeBuf)
    const serve = withLocalModelPacks({
      offlineOnly: true, modelsRoot: path.join(tmp, 'u'), bundledModelsDir: path.join(tmp, 'b'),
      localModelsDir, localModelSha256: { [smallKey]: sha256, [largeKey]: largeSha },
    }, () => new Response('ui'))
    const get = (file: string) => serve(new Request('editor://app/__local_models/' + file))
    const smallRes = await get(smallKey)
    await fs.writeFile(smallPath, 'evil')
    expect(await smallRes.text()).toBe('good')
    const warnings: string[] = []
    const onWarn = (w: Error & { code?: string }) => warnings.push(w.code ?? w.message)
    process.on('warning', onWarn)
    try {
      const fdCount = async () => (process.platform !== 'win32' ? (await fs.readdir('/dev/fd')).length : 0)
      const fdsBefore = await fdCount()
      for (let i = 0; i < 8; i += 1) {
        const res = await get(largeKey)
        expect([res.status, res.headers.get('Content-Length')]).toEqual([200, String(largeBuf.length)])
      }
      expect(await fdCount()).toBeLessThanOrEqual(fdsBefore + 1)
      expect((await (await get(largeKey)).arrayBuffer()).byteLength).toBe(largeBuf.length)
      const reader = (await get(largeKey)).body!.getReader()
      expect((await reader.read()).done).toBe(false)
      const fh = await fs.open(largePath, 'r+')
      try { await fh.write(Buffer.from([0x42]), 0, 1, largeBuf.length - 1) } finally { await fh.close() }
      await expect((async () => { while (!(await reader.read()).done) {} })()).rejects.toThrow(/checksum|changed/)
      expect(warnings.filter((w) => w.includes('DEP0137'))).toEqual([])
    } finally {
      process.off('warning', onWarn)
    }
  })
})
