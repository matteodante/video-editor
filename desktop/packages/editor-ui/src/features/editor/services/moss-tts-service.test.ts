import { afterEach, describe, expect, it, vi } from 'vitest'
import { mossTtsService } from './moss-tts-service'

vi.mock('@/shared/utils/host-policy', () => ({ featureEnabled: () => true }))
vi.mock('@/shared/utils/moss-cache', () => ({ supportsMossCache: () => true }))

afterEach(async () => {
  await mossTtsService.unload()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('MOSS worker recovery', () => {
  it.each(['error', 'messageerror', 'timeout'])('unlocks synthesis after %s', async (failure) => {
    vi.useFakeTimers()
    vi.stubGlobal('window', globalThis)
    vi.stubGlobal('document', {})
    const workers: TestWorker[] = []
    class TestWorker extends EventTarget {
      terminate = vi.fn()
      constructor() {
        super()
        workers.push(this)
        queueMicrotask(() => this.send({ type: 'ready' }))
      }
      send(data: object) {
        this.dispatchEvent(new MessageEvent('message', { data: { source: 'freecut-moss-tts-worker', ...data } }))
      }
      postMessage({ requestId, action }: { requestId: string; action: string }) {
        if (action === 'warmup') this.send({ type: 'response', requestId, ok: true })
        if (action === 'synthesize' && workers.length === 2) {
          this.send({ type: 'response', requestId, ok: false, error: 'Second request arrived' })
        }
      }
    }
    vi.stubGlobal('Worker', TestWorker)
    const run = () => mossTtsService.generateSpeechFile({ text: 'Hello', voice: 'Ava', speed: 1 })
    const pending = expect(run()).rejects.toThrow(/worker failed|Timed out/)
    await vi.advanceTimersByTimeAsync(1)
    if (failure === 'timeout') await vi.advanceTimersByTimeAsync(300_000)
    else workers[0]!.dispatchEvent(new Event(failure))
    await pending
    expect(workers[0]!.terminate).toHaveBeenCalledOnce()
    await expect(run()).rejects.toThrow('Second request arrived')
    expect(workers).toHaveLength(2)
  })
})

interface Store {
  MODEL_REPOS: { requiredFiles: string[] }[]
  ensureExternalBrowserOnnxModels(): Promise<{ downloaded: boolean }>
  isExternalBrowserOnnxModelComplete(): Promise<boolean>
}

it('never accepts a partial or corrupt MOSS pack and can retry after a broken download', async () => {
  const modules = import.meta.glob('../../../../public/moss-tts/browser_model_store.js')
  await Object.values(modules)[0]!()
  const store = (globalThis as unknown as { NanoReaderBrowserModelStore: Store }).NanoReaderBrowserModelStore
  const files = new Map<string, Blob>()
  // All required basenames are unique in the two repositories.
  const directory = {
    getDirectoryHandle: async () => directory,
    removeEntry: async (name: string) => files.delete(name),
    getFileHandle: async (name: string, { create = false } = {}) => {
      if (!files.has(name)) {
        if (!create) throw new DOMException('Missing', 'NotFoundError')
        files.set(name, new Blob())
      }
      let data: BlobPart[] = []
      return {
        getFile: async () => files.get(name),
        createWritable: async () => ({
          truncate: () => { data = [] },
          write: (chunk: BlobPart) => data.push(chunk),
          abort: () => {},
          close: () => files.set(name, new Blob(data)),
        }),
      }
    },
  }
  vi.stubGlobal('navigator', { storage: { getDirectory: async () => directory } })
  const sha256 = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'
  const tree = store.MODEL_REPOS.flatMap((repo) => repo.requiredFiles.map((path) => ({
    path, size: 3, lfs: { oid: sha256 },
  })))
  let content = ''
  vi.stubGlobal('fetch', async (url: string) => url.includes('/tree/') ? Response.json(tree) : new Response(content))
  await expect(store.ensureExternalBrowserOnnxModels()).rejects.toThrow(/size mismatch/)
  expect(files.size).toBe(0)
  content = 'abc'
  await expect(store.ensureExternalBrowserOnnxModels()).resolves.toMatchObject({ downloaded: true })
  expect(await store.isExternalBrowserOnnxModelComplete()).toBe(true)
  files.set('tokenizer.model', new Blob(['bad']))
  expect(await store.isExternalBrowserOnnxModelComplete()).toBe(false)
  content = 'bad'
  await expect(store.ensureExternalBrowserOnnxModels()).rejects.toThrow(/checksum mismatch/)
  expect(files.has('verified-files-v1.json')).toBe(false)
  content = 'abc'
  await expect(store.ensureExternalBrowserOnnxModels()).resolves.toMatchObject({ downloaded: true })
  await expect(store.ensureExternalBrowserOnnxModels()).resolves.toMatchObject({ downloaded: false })
})
