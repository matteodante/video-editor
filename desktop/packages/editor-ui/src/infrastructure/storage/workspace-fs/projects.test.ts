import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { WorkspaceFs } from '../../../../../electron-main/src/workspace-fs'
import type { Project } from '@/types/project'
import { createProject, getAllProjects } from './projects'
import { setWorkspaceRoot } from './root'

let dir: string
let workspace: string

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

beforeEach(async () => {
  dir = await mkdtemp(path.join(tmpdir(), 'editor-projects-index-'))
  workspace = path.join(dir, 'Projects')
  const fs = new WorkspaceFs({
    userDataDir: path.join(dir, 'user'),
    cacheDir: path.join(dir, 'cache'),
    scheme: 'editor',
    defaultWorkspace: workspace,
  })
  await fs.ensureInitialized()
  await writeFile(
    path.join(workspace, '.freecut-workspace.json'),
    JSON.stringify({ schemaVersion: '2.0', createdAt: 1 }),
  )
  vi.stubGlobal('window', { editorHost: { workspace: fs } })
  setWorkspaceRoot(workspace)
})

afterEach(async () => {
  setWorkspaceRoot(null)
  vi.unstubAllGlobals()
  await rm(dir, { recursive: true, force: true })
})

test('getAllProjects reconciles a concurrently created project missing from non-empty index.json', async () => {
  await createProject(makeProject('app-1', 'From App', 100))

  // Simulate a CLI project written to disk whose index.json entry was overwritten by a concurrent writer.
  const cliDir = path.join(workspace, 'projects', 'cli-2')
  await mkdir(cliDir, { recursive: true })
  await writeFile(path.join(cliDir, 'project.json'), JSON.stringify(makeProject('cli-2', 'From CLI', 200)))

  // Also create a half-written directory (no project.json) and a trashed project folder.
  await mkdir(path.join(workspace, 'projects', 'half-written'), { recursive: true })
  const trashedDir = path.join(workspace, 'projects', 'trashed-3')
  await mkdir(trashedDir, { recursive: true })
  await writeFile(path.join(trashedDir, 'project.json'), JSON.stringify(makeProject('trashed-3', 'Trashed', 300)))
  await writeFile(path.join(trashedDir, '.freecut-trashed.json'), JSON.stringify({ trashedAt: 301 }))

  const listed = await getAllProjects()
  expect(listed.map((p) => p.id)).toEqual(['cli-2', 'app-1'])

  const persisted = JSON.parse(await readFile(path.join(workspace, 'index.json'), 'utf8'))
  expect(persisted.projects.map((p: { id: string }) => p.id)).toEqual(['cli-2', 'app-1'])
})

test('getAllProjects prunes removed folders from index.json and avoids rewriting when index matches disk', async () => {
  await createProject(makeProject('keep-1', 'Keep', 100))
  await createProject(makeProject('gone-2', 'Gone', 200))

  // Delete gone-2 directly on disk without updating index.json.
  await rm(path.join(workspace, 'projects', 'gone-2'), { recursive: true, force: true })
  const listed = await getAllProjects()
  expect(listed.map((p) => p.id)).toEqual(['keep-1'])

  const indexPath = path.join(workspace, 'index.json')
  const indexAfterFirst = await readFile(indexPath, 'utf8')
  expect(JSON.parse(indexAfterFirst).projects.map((p: { id: string }) => p.id)).toEqual(['keep-1'])
  const statBefore = await stat(indexPath)

  // Second call on a clean, matching index must not rewrite index.json.
  const second = await getAllProjects()
  expect(second.map((p) => p.id)).toEqual(['keep-1'])
  const statAfter = await stat(indexPath)
  expect(statAfter.mtimeMs).toBe(statBefore.mtimeMs)
  expect(await readFile(indexPath, 'utf8')).toBe(indexAfterFirst)
})
