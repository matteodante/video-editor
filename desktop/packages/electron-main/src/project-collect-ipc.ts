import type { IpcMain, UtilityProcess } from 'electron'
import type { ProjectCollectRequest, ProjectCollectSummary } from '@editor/host-bridge'
import { PROJECT_COLLECT_CHANNEL } from './channels'

const COLLECT_TIMEOUT_MS = 10 * 60 * 1000
const WORKER_READY_TIMEOUT_MS = 15_000
const MAX_WORKER_LOG_CHARS = 16 * 1024

function appendBoundedLog(buf: string, chunk: unknown): string {
  const text = Buffer.isBuffer(chunk) ? chunk.toString('utf8') : String(chunk ?? '')
  if (!text) return buf
  const combined = buf + text
  return combined.length > MAX_WORKER_LOG_CHARS
    ? combined.slice(combined.length - MAX_WORKER_LOG_CHARS)
    : combined
}

export type ProjectCollectRunner = (request: ProjectCollectRequest) => Promise<ProjectCollectSummary>

export interface UtilityProcessForkLike {
  fork(
    modulePath: string,
    args?: string[],
    options?: { env?: NodeJS.ProcessEnv; stdio?: 'pipe' | 'inherit' | 'ignore' },
  ): UtilityProcess
}

export function validateCollectRequest(request: ProjectCollectRequest): void {
  if (!request || typeof request !== 'object') {
    throw new Error('Collect project request is missing')
  }
  if (typeof request.projectJson !== 'string' || request.projectJson.trim().length === 0) {
    throw new Error('Collect project request requires projectJson')
  }
  if (typeof request.destinationDir !== 'string' || request.destinationDir.trim().length === 0) {
    throw new Error('Collect project request requires a destinationDir')
  }
  if (request.mode !== 'full' && request.mode !== 'trimmed') {
    throw new Error(`Invalid collect mode: ${String(request.mode)}`)
  }
  if (
    request.handleFrames !== undefined &&
    (!Number.isFinite(request.handleFrames) || request.handleFrames < 0 || request.handleFrames > 6000)
  ) {
    throw new Error(`Invalid handleFrames: ${String(request.handleFrames)}`)
  }
}

/**
 * Executes native Rust `collectProjectFiles` inside a dedicated short-lived Electron `utilityProcess`
 * so zero FFmpeg/native code runs in the Electron main process and active playback is never blocked.
 */
export function runCollectInUtilityProcess(
  utilityProcessApi: UtilityProcessForkLike,
  workerScript: string,
  addonPath: string,
  request: ProjectCollectRequest,
): Promise<ProjectCollectSummary> {
  validateCollectRequest(request)
  return new Promise<ProjectCollectSummary>((resolve, reject) => {
    const child = utilityProcessApi.fork(workerScript, [], {
      env: { ...process.env, EDITOR_ENGINE_ADDON: addonPath },
      stdio: 'pipe',
    })

    let stdoutTail = ''
    let stderrTail = ''
    child.stdout?.on('data', (chunk: unknown) => {
      stdoutTail = appendBoundedLog(stdoutTail, chunk)
    })
    child.stderr?.on('data', (chunk: unknown) => {
      stderrTail = appendBoundedLog(stderrTail, chunk)
    })

    let settled = false
    let readyTimer: ReturnType<typeof setTimeout> | null = setTimeout(() => {
      finish(new Error('Collect worker timed out starting up'))
    }, WORKER_READY_TIMEOUT_MS)
    let workTimer: ReturnType<typeof setTimeout> | null = null

    const cleanup = () => {
      if (readyTimer !== null) {
        clearTimeout(readyTimer)
        readyTimer = null
      }
      if (workTimer !== null) {
        clearTimeout(workTimer)
        workTimer = null
      }
      try {
        child.kill()
      } catch {
        // Already exited.
      }
    }

    const finish = (err: Error | null, summary?: ProjectCollectSummary) => {
      if (settled) return
      settled = true
      cleanup()
      if (err) reject(err)
      else if (summary) resolve(summary)
      else reject(new Error('Collect worker returned an empty summary'))
    }

    child.on('message', (raw: unknown) => {
      const msg = raw as Record<string, unknown>
      if (msg.type === 'ready') {
        if (readyTimer !== null) {
          clearTimeout(readyTimer)
          readyTimer = null
        }
        workTimer = setTimeout(() => {
          finish(new Error('Collect Project Files timed out'))
        }, COLLECT_TIMEOUT_MS)
        child.postMessage({
          type: 'collectProjectFiles',
          id: 1,
          request,
        })
        return
      }
      if (msg.type === 'collectProjectFilesResult' && msg.id === 1) {
        finish(null, msg.summary as ProjectCollectSummary)
        return
      }
      if (msg.type === 'error' && msg.id === 1) {
        finish(new Error(String(msg.message ?? 'Collect Project Files failed')))
      }
    })

    child.on('exit', (code) => {
      if (!settled) {
        const detail = stderrTail.trim() || stdoutTail.trim()
        const suffix = detail ? `: ${detail.slice(-512)}` : ''
        finish(new Error(`Collect worker exited unexpectedly (code ${code})${suffix}`))
      }
    })
  })
}

export function registerProjectCollectIpc(deps: {
  readonly ipcMain: Pick<IpcMain, 'handle'>
  readonly utilityProcess?: UtilityProcessForkLike
  readonly workerScript: string
  readonly addonPath: string
  readonly runCollect?: ProjectCollectRunner
}): void {
  const { ipcMain, utilityProcess: utilityProcessApi, workerScript, addonPath } = deps
  const runner: ProjectCollectRunner =
    deps.runCollect ??
    ((request) => {
      if (!utilityProcessApi) {
        return Promise.reject(new Error('utilityProcess is unavailable for Collect Project Files'))
      }
      return runCollectInUtilityProcess(utilityProcessApi, workerScript, addonPath, request)
    })

  ipcMain.handle(PROJECT_COLLECT_CHANNEL, async (_e, request: ProjectCollectRequest) => {
    validateCollectRequest(request)
    return runner(request)
  })
}
