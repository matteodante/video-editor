import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { expect } from 'vitest'
import { installExampleProjects } from '../src/example-projects'

interface Item {
  mediaId?: string
  compositionId?: string
}

/** Installs a shipped library into an empty one and checks that what arrives is complete, small and free of local paths. */
export async function expectShippedLibrary(examplesDir: string, projectId: string, maxBytes: number): Promise<void> {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'shipped-examples-'))
  try {
    const workspaceDir = path.join(root, 'workspace')
    const userDataDir = path.join(root, 'profile')
    await fs.mkdir(workspaceDir)
    await fs.mkdir(userDataDir)
    expect(await installExampleProjects({ examplesDir, workspaceDir, userDataDir })).toEqual([projectId])
    expect(await installExampleProjects({ examplesDir, workspaceDir, userDataDir })).toEqual([])

    const folder = path.join(workspaceDir, 'projects', projectId)
    const project = JSON.parse(await fs.readFile(path.join(folder, 'project.json'), 'utf8'))
    expect((await fs.stat(path.join(folder, 'thumbnail.jpg'))).size).toBeGreaterThan(1000)

    const { timeline } = project
    const compositions = new Set(timeline.compositions.map((c: { id: string }) => c.id))
    const items: Item[] = [timeline, ...timeline.compositions].flatMap((t: { items: Item[] }) => t.items)
    const used = new Set(items.flatMap((i) => (i.mediaId ? [i.mediaId] : [])))
    expect([...used].sort()).toEqual(Object.keys(project.media).sort())
    for (const item of items) if (item.compositionId) expect(compositions).toContain(item.compositionId)

    let bytes = 0
    for (const entry of await fs.readdir(examplesDir, { recursive: true, withFileTypes: true })) {
      if (!entry.isFile()) continue
      const data = await fs.readFile(path.join(entry.parentPath, entry.name))
      bytes += data.length
      const normalized = data.toString('latin1').replaceAll(String.fromCharCode(92), '/')      expect(/[/](?:Users|Volumes|home)[/]/i.test(normalized), entry.name).toBe(false)
    }
    expect(bytes).toBeLessThan(maxBytes)
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
}
