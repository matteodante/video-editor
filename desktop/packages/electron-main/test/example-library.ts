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
export async function expectShippedLibrary(examplesDir: string, projectIds: string[], maxBytes: number): Promise<void> {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'shipped-examples-'))
  try {
    const workspaceDir = path.join(root, 'workspace')
    const userDataDir = path.join(root, 'profile')
    await fs.mkdir(workspaceDir)
    await fs.mkdir(userDataDir)
    const installed = await installExampleProjects({ examplesDir, workspaceDir, userDataDir })
    expect(installed.sort()).toEqual([...projectIds].sort())
    expect(await installExampleProjects({ examplesDir, workspaceDir, userDataDir })).toEqual([])

    for (const projectId of projectIds) {
      const folder = path.join(workspaceDir, 'projects', projectId)
      const project = JSON.parse(await fs.readFile(path.join(folder, 'project.json'), 'utf8'))
      expect((await fs.stat(path.join(folder, 'thumbnail.jpg'))).size).toBeGreaterThan(1000)

      expect(project.thumbnailId).toBe(`project:${projectId}:cover`)
      for (const file of Object.values(project.media) as string[]) {
        expect((await fs.stat(file)).size).toBeGreaterThan(0)
      }
      const { timeline } = project
      const compositions = new Set(timeline.compositions.map((c: { id: string }) => c.id))
      const items: Item[] = [timeline, ...timeline.compositions].flatMap((t: { items: Item[] }) => t.items)
      const used = new Set(items.flatMap((i) => (i.mediaId ? [i.mediaId] : [])))
      expect([...used].sort()).toEqual(Object.keys(project.media).sort())
      for (const item of items) if (item.compositionId) expect(compositions).toContain(item.compositionId)
    }

    let bytes = 0
    for (const entry of await fs.readdir(examplesDir, { recursive: true, withFileTypes: true })) {
      if (!entry.isFile()) continue
      const data = await fs.readFile(path.join(entry.parentPath, entry.name))
      bytes += data.length
      expect(/[\\/](?:Users|Volumes|home)[\\/]/i.test(data.toString('latin1')), entry.name).toBe(false)
    }
    expect(bytes).toBeLessThan(maxBytes)
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
}
