import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import type { WorkspaceProjectChangeEvent } from '@editor/host-bridge'
import { WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL } from '../packages/electron-main/src/channels.ts'
import {
  assertValidProjectId,
  ProjectWatcherManager,
  type ProjectWatcherSender,
} from '../packages/electron-main/src/project-watcher.ts'
import { writeFileAtomic } from '../packages/electron-main/src/workspace-fs.ts'

class FakeSender extends EventEmitter implements ProjectWatcherSender {
  readonly id: number
  readonly sent: Array<{ channel: string; payload: WorkspaceProjectChangeEvent }> = []
  private destroyed = false

  constructor(id: number) {
    super()
    this.id = id
  }

  isDestroyed(): boolean {
    return this.destroyed
  }

  send(channel: string, payload: unknown): void {
    this.sent.push({ channel, payload: payload as WorkspaceProjectChangeEvent })
  }

  destroy(): void {
    this.destroyed = true
    this.emit('destroyed')
  }
}

async function withTempWorkspace(run: (wsDir: string) => Promise<void>): Promise<void> {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-project-watch-'))
  try {
    await run(root)
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
}

async function waitFor(predicate: () => boolean, timeoutMs = 3000): Promise<void> {
  const deadline = Date.now() + timeoutMs
  while (!predicate()) {
    if (Date.now() >= deadline) {
      throw new Error(`Timed out after ${timeoutMs}ms waiting for condition`)
    }
    await new Promise((resolve) => setTimeout(resolve, 25))
  }
}

test('ProjectWatcherManager detects atomic rename-over-target writes, debounces bursts, and ignores unrelated files', async () => {
  await withTempWorkspace(async (wsDir) => {
    const projectDir = path.join(wsDir, 'projects', 'proj-atomic')
    await fs.mkdir(projectDir, { recursive: true })
    const projectJson = path.join(projectDir, 'project.json')
    await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-atomic', revision: 1 }))

    const sender = new FakeSender(1)
    const manager = new ProjectWatcherManager({
      resolveProjectDir: async (projectId) => path.join(wsDir, 'projects', projectId),
      debounceMs: 120,
    })

    try {
      const ok = await manager.watch(sender, 'proj-atomic')
      assert.equal(ok, true)
      assert.equal(manager.activeWatchCount, 1)

      await fs.writeFile(path.join(projectDir, 'session.journal.ndjson'), '{"seq":1}\n', 'utf8')
      await fs.writeFile(path.join(projectDir, 'thumbnail.jpg'), 'jpeg-bytes', 'utf8')
      await new Promise((resolve) => setTimeout(resolve, 220))
      assert.equal(sender.sent.length, 0)

      for (let rev = 2; rev <= 5; rev++) {
        await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-atomic', revision: rev }))
      }

      await waitFor(() => sender.sent.length >= 1)
      await new Promise((resolve) => setTimeout(resolve, 220))

      assert.equal(sender.sent.length, 1, 'rapid atomic rename burst coalesces into one event')
      assert.equal(sender.sent[0]!.channel, WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL)
      assert.equal(sender.sent[0]!.payload.projectId, 'proj-atomic')
      assert.ok(sender.sent[0]!.payload.size > 0)
      assert.ok(sender.sent[0]!.payload.mtimeMs > 0)

      manager.unwatch(sender.id, 'proj-atomic')
      assert.equal(manager.activeWatchCount, 0)

      await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-atomic', revision: 6 }))
      await new Promise((resolve) => setTimeout(resolve, 220))
      assert.equal(sender.sent.length, 1, 'no notifications after unwatch')
    } finally {
      manager.dispose()
    }
  })
})

test('ProjectWatcherManager cleans up watchers on navigation, renderer crash, destroy, and racing unwatch', async () => {
  await withTempWorkspace(async (wsDir) => {
    const projectDir = path.join(wsDir, 'projects', 'proj-clean')
    await fs.mkdir(projectDir, { recursive: true })
    await writeFileAtomic(path.join(projectDir, 'project.json'), JSON.stringify({ id: 'proj-clean', revision: 1 }))

    let releaseResolve: (() => void) | null = null
    let blockNextResolve = false

    const manager = new ProjectWatcherManager({
      resolveProjectDir: async (projectId) => {
        if (blockNextResolve) {
          blockNextResolve = false
          await new Promise<void>((resolve) => {
            releaseResolve = resolve
          })
        }
        return path.join(wsDir, 'projects', projectId)
      },
      debounceMs: 50,
    })

    try {
      const senderA = new FakeSender(10)
      assert.equal(await manager.watch(senderA, 'proj-clean'), true)
      assert.equal(manager.activeWatchCount, 1)
      senderA.emit('did-start-navigation', { isMainFrame: true, isSameDocument: true })
      assert.equal(manager.activeWatchCount, 1, 'same-document navigation keeps watcher')
      senderA.emit('did-start-navigation', { isMainFrame: true, isSameDocument: false })
      assert.equal(manager.activeWatchCount, 0, 'cross-document navigation closes watcher')

      assert.equal(await manager.watch(senderA, 'proj-clean'), true)
      assert.equal(manager.activeWatchCount, 1)
      senderA.emit('render-process-gone')
      assert.equal(manager.activeWatchCount, 0)

      const senderB = new FakeSender(20)
      assert.equal(await manager.watch(senderB, 'proj-clean'), true)
      assert.equal(manager.activeWatchCount, 1)
      senderB.destroy()
      assert.equal(manager.activeWatchCount, 0)

      const senderC = new FakeSender(30)
      blockNextResolve = true
      const pendingWatch = manager.watch(senderC, 'proj-clean')
      await waitFor(() => releaseResolve !== null)
      manager.unwatch(senderC.id, 'proj-clean')
      releaseResolve!()
      assert.equal(await pendingWatch, false)
      assert.equal(manager.activeWatchCount, 0)
    } finally {
      manager.dispose()
    }
  })
})

test('assertValidProjectId rejects empty and path-traversal project IDs', () => {
  assert.equal(assertValidProjectId('proj-123'), 'proj-123')
  assert.throws(() => assertValidProjectId(''), /Invalid project ID/)
  assert.throws(() => assertValidProjectId('..'), /Invalid project ID/)
  assert.throws(() => assertValidProjectId('../escape'), /Invalid project ID/)
  assert.throws(() => assertValidProjectId('a/b'), /Invalid project ID/)
  assert.throws(() => assertValidProjectId('a\\b'), /Invalid project ID/)
})

test('ProjectWatcherManager retries transient EBUSY/EPERM/ENOENT stat errors during flush without dropping changes', async () => {
  await withTempWorkspace(async (wsDir) => {
    const projectDir = path.join(wsDir, 'projects', 'proj-transient')
    await fs.mkdir(projectDir, { recursive: true })
    const projectJson = path.join(projectDir, 'project.json')
    await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-transient', revision: 1 }))

    const transientCodes = ['EBUSY', 'EPERM', 'ENOENT'] as const
    let statCalls = 0
    let transientFailures = 0

    const sender = new FakeSender(40)
    const manager = new ProjectWatcherManager({
      resolveProjectDir: async (projectId) => path.join(wsDir, 'projects', projectId),
      debounceMs: 40,
      statRetryDelaysMs: [15, 15, 15],
      statFile: async (filePath) => {
        statCalls += 1
        if (statCalls >= 2 && transientFailures < transientCodes.length) {
          const code = transientCodes[transientFailures++]!
          const err = new Error(`simulated ${code}`) as NodeJS.ErrnoException
          err.code = code
          throw err
        }
        return fs.stat(filePath)
      },
    })

    try {
      assert.equal(await manager.watch(sender, 'proj-transient'), true)
      await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-transient', revision: 2 }))

      await waitFor(() => sender.sent.length === 1)
      assert.equal(transientFailures, transientCodes.length)
      assert.equal(sender.sent[0]!.channel, WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL)
      assert.equal(sender.sent[0]!.payload.projectId, 'proj-transient')
      assert.ok(sender.sent[0]!.payload.size > 0)
    } finally {
      manager.dispose()
    }
  })
})
