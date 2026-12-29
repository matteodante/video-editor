import { createRequire } from 'node:module'
import { handleMediaAndExportMessage } from './engine-worker-media-export'
import { handlePlaybackMessage } from './engine-worker-playback'
import { handlePluginsAndVfxMessage } from './engine-worker-plugins-vfx'
import { handleSessionMessage } from './engine-worker-session'
import { createWorkerState, type EngineAddon, type WorkerContext } from './engine-worker-types'

const addonPath = process.env.EDITOR_ENGINE_ADDON
if (!addonPath) throw new Error('EDITOR_ENGINE_ADDON is not set')

const addon = createRequire(__filename)(addonPath) as EngineAddon
const port = (process as unknown as { parentPort: Electron.ParentPort }).parentPort
if (!port) throw new Error('engine-worker must run inside an Electron utilityProcess')
addon.prewarmPlayback?.()

const DEVICE_LOST_EXIT_CODE = 75
setInterval(() => {
  if (!addon.gpuDeviceLost?.()) return
  process.stderr.write('[engine-worker] the playback device was lost (a driver reset): restarting the engine\n')
  process.exit(DEVICE_LOST_EXIT_CODE)
}, 1000).unref()

const ctx: WorkerContext = {
  addon,
  port,
  state: createWorkerState(),
}

port.on('message', async (event: Electron.MessageEvent) => {
  const msg = event.data as Record<string, unknown>
  const id = typeof msg.id === 'number' ? msg.id : undefined
  const reply = (payload: Record<string, unknown>) => {
    if (id !== undefined) port.postMessage({ ...payload, id })
  }
  try {
    const handled =
      handlePlaybackMessage(ctx, msg, reply) ||
      handleSessionMessage(ctx, msg, reply) ||
      (await handleMediaAndExportMessage(ctx, msg, reply)) ||
      (await handlePluginsAndVfxMessage(ctx, msg, reply))
    if (!handled) {
      throw new Error(`unknown engine worker message: ${String(msg.type)}`)
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    if (id !== undefined) port.postMessage({ type: 'error', id, message })
    else port.postMessage({ type: 'commandError', what: String(msg.type), message })
  }
})

port.postMessage({ type: 'ready', pid: process.pid })
