import { beforeEach, expect, test, vi } from 'vitest'
import type { Project } from '@/types/project'
import { createProject, getAllProjects } from './projects'
import { setWorkspaceRoot } from './root'

function makeProject(id: string, name: string, updatedAt: number): Project {
  return {
    id,
    name,
    description: '',
    metadata: { width: 1920, height: 1080, fps: 30 },
    createdAt: updatedAt,
    updatedAt,
    duration: 0,
    schemaVersion: '2.1',
    revision: 1,
  } as unknown as Project
}

interface FakeWorkspace {
  files: Map<string, string>
  dirs: Set<string>
  writeCounts: Map<string, number>
}

function createFakeWorkspace(): FakeWorkspace {
  const files = new Map<string, string>()
  const dirs = new Set<string>(['', 'projects'])
  const writeCounts = new Map<string, number>()

  const norm = (relPath: string) => relPath.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '')
  const ensureParents = (relPath: string) => {
    const parts = norm(relPath).split('/').filter(Boolean)
    let cur = ''
    for (let i = 0; i < parts.length - 1; i += 1) {
      cur = cur ? `${cur}/${parts[i]}` : parts[i]!
      dirs.add(cur)
    }
  }

  const workspaceBridge = {
    readText: async (relPath: string) => {
      const key = norm(relPath)
      const val = files.get(key)
      if (val === undefined) {
        const err = new Error(`ENOENT: ${key}`) as Error & { code?: string }
        err.code = 'ENOENT'
        throw err
      }
      return val
    },
    writeText: async (relPath: string, text: string) => {
      const key = norm(relPath)
      ensureParents(key)
      files.set(key, text)
      writeCounts.set(key, (writeCounts.get(key) ?? 0) + 1)
    },
    stat: async (relPath: string) => {
      const key = norm(relPath)
      if (files.has(key)) return { exists: true, isFile: true, isDirectory: false, size: files.get(key)!.length, mtimeMs: 1 }
      if (dirs.has(key)) return { exists: true, isFile: false, isDirectory: true, size: 0, mtimeMs: 1 }
      return { exists: false, isFile: false, isDirectory: false, size: 0, mtimeMs: 0 }
    },
    list: async (relPath: string) => {
      const prefix = norm(relPath)
      const seen = new Map<string, 'file' | 'directory'>()
      const scan = (entryPath: string, kind: 'file' | 'directory') => {
        if (!entryPath) return
        if (prefix === '') {
          const [head, ...rest] = entryPath.split('/')
          if (head) seen.set(head, rest.length > 0 ? 'directory' : kind)
          return
        }
        if (!entryPath.startsWith(`${prefix}/`)) return
        const sub = entryPath.slice(prefix.length + 1)
        const [head, ...rest] = sub.split('/')
        if (head) seen.set(head, rest.length > 0 ? 'directory' : kind)
      }
      for (const d of dirs) scan(d, 'directory')
      for (const f of files.keys()) scan(f, 'file')
      return [...seen.entries()].map(([name, kind]) => ({ name, kind }))
    },
    ensureDir: async (relPath: string) => {
      const key = norm(relPath)
      ensureParents(`${key}/_`)
      dirs.add(key)
    },
    remove: async (relPath: string) => {
      const key = norm(relPath)
      files.delete(key)
      dirs.delete(key)
      for (const f of [...files.keys()]) {
        if (f.startsWith(`${key}/`)) files.delete(f)
      }
      for (const d of [...dirs]) {
        if (d.startsWith(`${key}/`)) dirs.delete(d)
      }
    },
  }

  vi.stubGlobal('window', { editorHost: { workspace: workspaceBridge } })
  setWorkspaceRoot('/fake-workspace')
  return { files, dirs, writeCounts }
}

let fake: FakeWorkspace

beforeEach(() => {
  vi.unstubAllGlobals()
  fake = createFakeWorkspace()
})

test('getAllProjects reconciles a concurrently created project missing from non-empty index.json', async () => {
  await createProject(makeProject('app-1', 'From App', 100))

  // Simulate a CLI project on disk whose index.json entry was overwritten by another writer.
  fake.dirs.add('projects/cli-2')
  fake.files.set('projects/cli-2/project.json', JSON.stringify(makeProject('cli-2', 'From CLI', 200)))

  // Also include a half-written directory (no project.json) and a trashed project directory.
  fake.dirs.add('projects/half-written')
  fake.dirs.add('projects/trashed-3')
  fake.files.set('projects/trashed-3/project.json', JSON.stringify(makeProject('trashed-3', 'Trashed', 300)))
  fake.files.set('projects/trashed-3/.freecut-trashed.json', JSON.stringify({ trashedAt: 301 }))

  const listed = await getAllProjects()
  expect(listed.map((p) => p.id)).toEqual(['cli-2', 'app-1'])

  const persisted = JSON.parse(fake.files.get('index.json') ?? '{}')
  expect(persisted.projects.map((p: { id: string }) => p.id)).toEqual(['cli-2', 'app-1'])
})

test('getAllProjects prunes removed folders from index.json and avoids rewriting when index matches disk', async () => {
  await createProject(makeProject('keep-1', 'Keep', 100))
  await createProject(makeProject('gone-2', 'Gone', 200))

  // Remove gone-2 from disk without updating index.json.
  fake.dirs.delete('projects/gone-2')
  fake.files.delete('projects/gone-2/project.json')

  const listed = await getAllProjects()
  expect(listed.map((p) => p.id)).toEqual(['keep-1'])
  const writesAfterReconcile = fake.writeCounts.get('index.json') ?? 0

  // Second listing on a clean matching index must not rewrite index.json.
  const second = await getAllProjects()
  expect(second.map((p) => p.id)).toEqual(['keep-1'])
  expect(fake.writeCounts.get('index.json')).toBe(writesAfterReconcile)
})

test('getAllProjects keys reconciled index entries by folder name so copied folders do not rewrite repeatedly', async () => {
  fake.dirs.add('projects/copied-folder')
  fake.files.set(
    'projects/copied-folder/project.json',
    JSON.stringify(makeProject('original-internal-id', 'Copied Film', 500)),
  )

  const first = await getAllProjects()
  expect(first.map((p) => p.name)).toEqual(['Copied Film'])
  const writesAfterFirst = fake.writeCounts.get('index.json') ?? 0
  expect(writesAfterFirst).toBe(1)

  const second = await getAllProjects()
  expect(second.map((p) => p.name)).toEqual(['Copied Film'])
  expect(fake.writeCounts.get('index.json')).toBe(writesAfterFirst)
})
