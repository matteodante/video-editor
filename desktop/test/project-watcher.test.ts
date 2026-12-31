import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import type { WorkspaceProjectChangeEvent } from '@editor/host-bridge'
import {
  WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL,
  WORKSPACE_INDEX_WATCHERS_RESET_EVENT_CHANNEL,
  WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL,
  WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL,
} from '../packages/electron-main/src/channels.ts'
import { WorkspaceIndexWatcher } from '../packages/electron-main/src/index-watcher.ts'
import {
  assertValidProjectId,
  PROJECT_OPEN_MARKER_FILENAME,
  ProjectWatcherManager,
  type ProjectWatcherSender,
} from '../packages/electron-main/src/project-watcher.ts'
import { retryOnBusy, writeFileAtomic } from '../packages/electron-main/src/workspace-fs.ts'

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
      debounceMs: 150,
    })

    try {
      const ok = await manager.watch(sender, 'proj-atomic')
      assert.equal(ok, true)
      assert.equal(manager.activeWatchCount, 1)

      await fs.writeFile(path.join(projectDir, 'session.journal.ndjson'), '{"seq":1}\n', 'utf8')
      await fs.writeFile(path.join(projectDir, 'thumbnail.jpg'), 'jpeg-bytes', 'utf8')
      await new Promise((resolve) => setTimeout(resolve, 250))
      assert.equal(sender.sent.length, 0)

      // Single real writeFileAtomic (write + fsync + rename + dir fsync) is detected cleanly.
      await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-atomic', revision: 2 }))
      await waitFor(() => sender.sent.length === 1)
      assert.equal(sender.sent[0]!.channel, WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL)
      assert.equal(sender.sent[0]!.payload.projectId, 'proj-atomic')
      assert.ok(sender.sent[0]!.payload.size > 0)
      assert.ok(sender.sent[0]!.payload.mtimeMs > 0)

      // Stage temp files first so sequential fsync latency on slow disks cannot stretch the burst
      // past debounceMs between the four atomic rename-over-target replacements.
      const staged: string[] = []
      for (let rev = 3; rev <= 6; rev++) {
        const tmp = path.join(projectDir, `.burst-${rev}.tmp`)
        await fs.writeFile(tmp, JSON.stringify({ id: 'proj-atomic', revision: rev }), 'utf8')
        staged.push(tmp)
      }
      for (const tmp of staged) {
        await retryOnBusy(() => fs.rename(tmp, projectJson))
      }

      await waitFor(() => sender.sent.length >= 2)
      await new Promise((resolve) => setTimeout(resolve, 280))

      assert.equal(sender.sent.length, 2, 'rapid atomic rename burst coalesces into one event')
      assert.equal(sender.sent[1]!.channel, WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL)
      assert.equal(sender.sent[1]!.payload.projectId, 'proj-atomic')
      assert.ok(sender.sent[1]!.payload.size > 0)
      assert.ok(sender.sent[1]!.payload.mtimeMs > 0)

      manager.unwatch(sender.id, 'proj-atomic')
      assert.equal(manager.activeWatchCount, 0)

      await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-atomic', revision: 7 }))
      await new Promise((resolve) => setTimeout(resolve, 250))
      assert.equal(sender.sent.length, 2, 'no notifications after unwatch')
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

test('ProjectWatcherManager detects edits arriving between initial stat and fs.watch registration', async () => {
  await withTempWorkspace(async (wsDir) => {
    const projectDir = path.join(wsDir, 'projects', 'proj-window-race')
    await fs.mkdir(projectDir, { recursive: true })
    const projectJson = path.join(projectDir, 'project.json')
    await writeFileAtomic(projectJson, JSON.stringify({ id: 'proj-window-race', revision: 1 }))

    let statCalls = 0
    const sender = new FakeSender(50)
    const manager = new ProjectWatcherManager({
      resolveProjectDir: async (projectId) => path.join(wsDir, 'projects', projectId),
      debounceMs: 50,
      statFile: async (filePath) => {
        statCalls += 1
        const s = await fs.stat(filePath)
        if (statCalls === 1) {
          await writeFileAtomic(
            projectJson,
            JSON.stringify({ id: 'proj-window-race', revision: 2, changed: 'between-stat-and-watch' }),
          )
        }
        return s
      },
    })

    try {
      const ok = await manager.watch(sender, 'proj-window-race')
      assert.equal(ok, true)
      assert.equal(
        sender.sent.length,
        1,
        'post-watch re-stat must emit immediately for edits missed before fs.watch attached',
      )
      assert.equal(sender.sent[0]!.channel, WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL)
      assert.equal(sender.sent[0]!.payload.projectId, 'proj-window-race')
      assert.ok(statCalls >= 2)
    } finally {
      manager.dispose()
    }
  })
})

test('ProjectWatcherManager cleans up generationByKey entries on unwatch, sender destroy, render-process-gone, and failed watch', async () => {
  await withTempWorkspace(async (wsDir) => {
    const projectDir = path.join(wsDir, 'projects', 'proj-gen-cleanup')
    await fs.mkdir(projectDir, { recursive: true })
    await writeFileAtomic(
      path.join(projectDir, 'project.json'),
      JSON.stringify({ id: 'proj-gen-cleanup', revision: 1 }),
    )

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
      debounceMs: 40,
    })

    try {
      const sender1 = new FakeSender(101)
      assert.equal(await manager.watch(sender1, 'proj-gen-cleanup'), true)
      assert.equal(manager.activeWatchCount, 1)
      assert.equal(manager.trackedGenerationCount, 1)

      manager.unwatch(sender1.id, 'proj-gen-cleanup')
      assert.equal(manager.activeWatchCount, 0)
      assert.equal(manager.trackedGenerationCount, 0)

      assert.equal(await manager.watch(sender1, 'proj-does-not-exist'), false)
      assert.equal(manager.trackedGenerationCount, 0)

      blockNextResolve = true
      const racingWatch = manager.watch(sender1, 'proj-gen-cleanup')
      await waitFor(() => releaseResolve !== null)
      manager.unwatch(sender1.id, 'proj-gen-cleanup')
      assert.equal(manager.trackedGenerationCount, 0)
      releaseResolve!()
      assert.equal(await racingWatch, false)
      assert.equal(manager.activeWatchCount, 0)
      assert.equal(manager.trackedGenerationCount, 0)

      for (let i = 0; i < 10; i++) {
        const ephemeral = new FakeSender(200 + i)
        assert.equal(await manager.watch(ephemeral, 'proj-gen-cleanup'), true)
        if (i % 2 === 0) {
          ephemeral.emit('render-process-gone')
        } else {
          ephemeral.destroy()
        }
      }
      assert.equal(manager.activeWatchCount, 0)
      assert.equal(manager.trackedGenerationCount, 0)

      let shouldThrow = true
      const throwingManager = new ProjectWatcherManager({
        resolveProjectDir: async (projectId) => {
          if (shouldThrow) {
            shouldThrow = false
            throw new Error('no active workspace')
          }
          return path.join(wsDir, 'projects', projectId)
        },
        debounceMs: 40,
      })
      try {
        await assert.rejects(() => throwingManager.watch(sender1, 'proj-gen-cleanup'), /no active workspace/)
        assert.equal(throwingManager.trackedGenerationCount, 0)
      } finally {
        throwingManager.dispose()
      }
    } finally {
      manager.dispose()
    }
  })
})

test('ProjectWatcherManager.unwatchAll notifies live senders on reset channel and allows re-watching the same project ID in a new workspace', async () => {
  await withTempWorkspace(async (root) => {
    const ws1 = path.join(root, 'ws1')
    const ws2 = path.join(root, 'ws2')
    const ws1ProjectDir = path.join(ws1, 'projects', 'proj-same')
    const ws2ProjectDir = path.join(ws2, 'projects', 'proj-same')
    await fs.mkdir(ws1ProjectDir, { recursive: true })
    await fs.mkdir(ws2ProjectDir, { recursive: true })
    const ws1Json = path.join(ws1ProjectDir, 'project.json')
    const ws2Json = path.join(ws2ProjectDir, 'project.json')
    await writeFileAtomic(ws1Json, JSON.stringify({ id: 'proj-same', revision: 1 }))
    await writeFileAtomic(ws2Json, JSON.stringify({ id: 'proj-same', revision: 1 }))

    let activeWs = ws1
    const sender = new FakeSender(60)
    const manager = new ProjectWatcherManager({
      resolveProjectDir: async (projectId) => path.join(activeWs, 'projects', projectId),
      debounceMs: 50,
    })

    try {
      assert.equal(await manager.watch(sender, 'proj-same'), true)
      assert.equal(manager.activeWatchCount, 1)

      activeWs = ws2
      manager.unwatchAll()

      assert.equal(manager.activeWatchCount, 0)
      assert.equal(manager.trackedGenerationCount, 0)
      const resets = sender.sent.filter(
        (m) => m.channel === WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL,
      )
      assert.equal(resets.length, 1)

      await writeFileAtomic(ws1Json, JSON.stringify({ id: 'proj-same', revision: 2 }))
      await new Promise((resolve) => setTimeout(resolve, 140))
      assert.equal(
        sender.sent.filter((m) => m.channel === WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL).length,
        0,
        'old workspace writes must not emit after unwatchAll',
      )

      assert.equal(await manager.watch(sender, 'proj-same'), true)
      await writeFileAtomic(ws2Json, JSON.stringify({ id: 'proj-same', revision: 2 }))
      await waitFor(
        () =>
          sender.sent.filter((m) => m.channel === WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL).length ===
          1,
      )
      const changeEvent = sender.sent.find(
        (m) => m.channel === WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL,
      )
      assert.equal(changeEvent?.payload.projectId, 'proj-same')
    } finally {
      manager.dispose()
    }

    assert.equal(
      sender.sent.filter((m) => m.channel === WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL).length,
      1,
      'dispose must not emit an extra reset event',
    )
  })
})

test('ProjectWatcherManager maintains .project-open.json without triggering spurious change events', async () => {
  await withTempWorkspace(async (root) => {
    const projectDir = path.join(root, 'projects', 'proj-open')
    await fs.mkdir(projectDir, { recursive: true })
    await writeFileAtomic(path.join(projectDir, 'project.json'), JSON.stringify({ id: 'proj-open', revision: 1 }))

    const senderA = new FakeSender(71)
    const senderB = new FakeSender(72)
    const manager = new ProjectWatcherManager({
      resolveProjectDir: async () => projectDir,
      debounceMs: 40,
    })

    const markerPath = path.join(projectDir, PROJECT_OPEN_MARKER_FILENAME)
    try {
      assert.equal(await manager.watch(senderA, 'proj-open'), true)
      const marker = JSON.parse(await fs.readFile(markerPath, 'utf8'))
      assert.equal(marker.pid, process.pid)
      assert.equal(marker.projectId, 'proj-open')

      // Watching from a second sender and unwatching the first keeps the marker.
      assert.equal(await manager.watch(senderB, 'proj-open'), true)
      manager.unwatch(senderA.id, 'proj-open')
      const stillThere = JSON.parse(await fs.readFile(markerPath, 'utf8'))
      assert.equal(stillThere.pid, process.pid)

      // Unwatching the last sender removes the marker cleanly.
      manager.unwatch(senderB.id, 'proj-open')
      await assert.rejects(fs.stat(markerPath), { code: 'ENOENT' })

      // Neither creating nor deleting the marker should trigger a projectChanged event.
      await new Promise((resolve) => setTimeout(resolve, 120))
      assert.equal(
        senderA.sent.filter((m) => m.channel === WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL).length,
        0,
      )
      assert.equal(
        senderB.sent.filter((m) => m.channel === WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL).length,
        0,
      )
    } finally {
      manager.dispose()
    }
  })
})

test('WorkspaceIndexWatcher detects new and updated index.json, ignores unchanged content, and cleans up', async () => {
  await withTempWorkspace(async (root) => {
    const indexPath = path.join(root, 'index.json')
    const sender = new FakeSender(81)
    const watcher = new WorkspaceIndexWatcher({
      resolveWorkspaceDir: async () => root,
      debounceMs: 40,
    })

    try {
      // Start watching before index.json exists.
      assert.equal(await watcher.watch(sender), true)
      assert.equal(watcher.activeWatchCount, 1)

      // External CLI writes index.json for the first time -> fires event.
      await writeFileAtomic(
        indexPath,
        JSON.stringify({
          version: '1.0',
          updatedAt: 100,
          projects: [{ id: 'cli-1', name: 'CLI Film', updatedAt: 100 }],
        }),
      )
      await waitFor(
        () =>
          sender.sent.filter((m) => m.channel === WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL).length ===
          1,
      )

      // Rewriting index.json with the exact same projects list (only outer updatedAt changed) must NOT loop.
      await writeFileAtomic(
        indexPath,
        JSON.stringify({
          version: '1.0',
          updatedAt: 999,
          projects: [{ id: 'cli-1', name: 'CLI Film', updatedAt: 100 }],
        }),
      )
      await new Promise((resolve) => setTimeout(resolve, 140))
      assert.equal(
        sender.sent.filter((m) => m.channel === WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL).length,
        1,
        'unchanged project list must not re-fire indexChanged',
      )

      // Adding a second project fires a second event.
      await writeFileAtomic(
        indexPath,
        JSON.stringify({
          version: '1.0',
          updatedAt: 200,
          projects: [
            { id: 'cli-2', name: 'Second', updatedAt: 200 },
            { id: 'cli-1', name: 'CLI Film', updatedAt: 100 },
          ],
        }),
      )
      await waitFor(
        () =>
          sender.sent.filter((m) => m.channel === WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL).length ===
          2,
      )

      // Workspace reset notifies live sender and cleans up.
      watcher.unwatchAll()
      assert.equal(watcher.activeWatchCount, 0)
      assert.equal(
        sender.sent.filter((m) => m.channel === WORKSPACE_INDEX_WATCHERS_RESET_EVENT_CHANNEL)
          .length,
        1,
      )
    } finally {
      watcher.dispose()
    }
  })
})
