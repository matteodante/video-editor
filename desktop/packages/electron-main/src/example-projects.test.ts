import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { installExampleProjects } from './example-projects'
import { resolveExamplesDir } from './workspace-startup'

describe('installExampleProjects', () => {
  let root: string
  const dir = (name: string) => path.join(root, name)
  const options = () => ({
    examplesDir: dir('shipped'),
    workspaceDir: dir('workspace'),
    userDataDir: dir('profile'),
    now: 1000,
  })
  const write = async (file: string, value: unknown) => {
    await fs.mkdir(path.dirname(dir(file)), { recursive: true })
    await fs.writeFile(dir(file), typeof value === 'string' ? value : JSON.stringify(value))
  }
  const read = async (file: string) => JSON.parse(await fs.readFile(dir(file), 'utf8'))

  beforeEach(async () => {
    root = await fs.mkdtemp(path.join(os.tmpdir(), 'examples-'))
    await write('shipped/projects/demo/project.json', { id: 'demo', name: 'Demo', updatedAt: 1, media: { lake: '../../media/lake/lake.mp4' } })
    await write('shipped/projects/demo/media-links.json', { version: '1.0', mediaIds: [{ id: 'lake', addedAt: 1 }] })
    await write('shipped/media/lake/metadata.json', { id: 'lake', storageType: 'workspace', fileName: 'lake.mp4' })
    await write('shipped/media/lake/lake.mp4', 'pictures')
    await fs.mkdir(dir('workspace'))
  })
  afterEach(() => fs.rm(root, { recursive: true, force: true }))

  it('copies the project with its media into a new library', async () => {
    expect(await installExampleProjects(options())).toEqual(['demo'])
    const project = await read('workspace/projects/demo/project.json')
    expect(project).toMatchObject({ name: 'Demo', createdAt: 1000, updatedAt: 1000 })
    expect(project).not.toHaveProperty('thumbnailId')
    expect(project.media).toEqual({ lake: path.join(dir('workspace'), 'media', 'lake', 'lake.mp4') })
    expect(await fs.readFile(project.media.lake, 'utf8')).toBe('pictures')
    expect((await read('workspace/projects/demo/media-links.json')).mediaIds).toHaveLength(1)
    // No index was there: the home page scans the folders of a library without one.
    await expect(fs.access(dir('workspace/index.json'))).rejects.toThrow()
  })

  it('links the bundled cover on first launch and leaves later edits alone', async () => {
    await write('shipped/projects/demo/thumbnail.jpg', 'cover')
    await installExampleProjects(options())
    const project = await read('workspace/projects/demo/project.json')
    expect(project.thumbnailId).toBe('project:demo:cover')
    const cover = 'workspace/projects/demo/thumbnail.jpg'
    expect(await fs.readFile(dir(cover), 'utf8')).toBe('cover')
    await write(cover, 'user edit')
    expect(await installExampleProjects(options())).toEqual([])
    expect(await fs.readFile(dir(cover), 'utf8')).toBe('user edit')
  })

  it('lists the example next to the projects of a library in use', async () => {
    const mine = { id: 'mine', name: 'Mine', updatedAt: 5 }
    await write('workspace/index.json', { version: '1.0', updatedAt: 5, projects: [mine] })
    await installExampleProjects(options())
    expect(await read('workspace/index.json')).toEqual({
      version: '1.0',
      updatedAt: 1000,
      projects: [{ id: 'demo', name: 'Demo', updatedAt: 1000 }, mine],
    })
  })

  it('does not bring back an example the user deleted', async () => {
    await installExampleProjects(options())
    await fs.rm(dir('workspace/projects/demo'), { recursive: true })
    expect(await installExampleProjects(options())).toEqual([])
    await expect(fs.access(dir('workspace/projects/demo'))).rejects.toThrow()
  })

  it('leaves a project of the same id as it is', async () => {
    await write('workspace/projects/demo/project.json', { id: 'demo', name: 'My version' })
    expect(await installExampleProjects(options())).toEqual([])
    expect(await read('workspace/projects/demo/project.json')).toEqual({ id: 'demo', name: 'My version' })
    await expect(fs.access(dir('workspace/media/lake'))).rejects.toThrow()
  })

  it('resumes after publishing media but before publishing the project', async () => {
    await fs.cp(dir('shipped/media'), dir('workspace/media'), { recursive: true })
    expect(await installExampleProjects(options())).toEqual(['demo'])
    const project = await read('workspace/projects/demo/project.json')
    expect(await fs.readFile(project.media.lake, 'utf8')).toBe('pictures')
  })

  it('repairs a nonempty index after interruption without replacing the project', async () => {
    const mine = { id: 'mine', name: 'Mine', updatedAt: 5 }
    const demo = { id: 'demo', name: 'Edited locally', updatedAt: 100 }
    await write('workspace/index.json', { version: '1.0', updatedAt: 5, projects: [mine] })
    await write('workspace/projects/demo/project.json', demo)
    expect(await installExampleProjects(options())).toEqual([])
    expect((await read('workspace/index.json')).projects).toEqual([demo, mine])
    expect(await read('workspace/projects/demo/project.json')).toEqual(demo)
    expect(await installExampleProjects(options())).toEqual([])
    expect((await read('workspace/index.json')).projects).toEqual([demo, mine])
  })

  it.each(['missing record', 'different record', 'different contents'])(
    'preserves existing media on collision (%s) and leaves the install retryable',
    async (collision) => {
      const file = 'workspace/media/lake/lake.mp4'
      await write(file, 'original')
      if (collision === 'different record') {
        await write('workspace/media/lake/metadata.json', { id: 'lake', fileName: 'mine.mp4' })
      } else if (collision === 'different contents') {
        await write('workspace/media/lake/metadata.json', await read('shipped/media/lake/metadata.json'))
      }
      await expect(installExampleProjects(options())).rejects.toThrow('already in use')
      expect(await fs.readFile(dir(file), 'utf8')).toBe('original')
      await expect(fs.access(dir('workspace/projects/demo'))).rejects.toThrow()
      await expect(fs.access(dir('profile/example-projects.json'))).rejects.toThrow()
      expect((await fs.readdir(dir('workspace'))).some((name) => name.startsWith('.install-example-'))).toBe(false)
    },
  )

  it('verifies all shipped media before exposing the first copy and retries after repair', async () => {
    const proj = await read('shipped/projects/demo/project.json')
    proj.media.second = 'second.mp4'
    await write('shipped/projects/demo/project.json', proj)
    await write('shipped/media/second/metadata.json', { id: 'second', storageType: 'workspace', fileName: 'second.mp4' })
    await expect(installExampleProjects(options())).rejects.toThrow()
    expect(await fs.readdir(dir('workspace/media'))).toEqual([])
    expect(await fs.readdir(dir('workspace/projects'))).toEqual([])
    await write('shipped/media/second/second.mp4', 'second')
    expect(await installExampleProjects(options())).toEqual(['demo'])
  })

  it('installs independent examples even when one has a collision', async () => {
    await write('workspace/media/lake/lake.mp4', 'original')
    await write('shipped/projects/other/project.json', { id: 'other', name: 'Other' })
    await expect(installExampleProjects(options())).rejects.toThrow('already in use')
    expect((await read('profile/example-projects.json')).installed).toEqual(['other'])
    expect((await read('workspace/projects/other/project.json')).name).toBe('Other')
    await expect(fs.access(dir('workspace/projects/demo'))).rejects.toThrow()
  })

  it('rejects invalid media ids without touching another library folder', async () => {
    const proj = await read('shipped/projects/demo/project.json')
    proj.media = { '../projects': 'clip.mp4' }
    await write('shipped/projects/demo/project.json', proj)
    await expect(installExampleProjects(options())).rejects.toThrow('Invalid example path')
  })

  it('keeps the library and tries again later when a file is broken', async () => {
    await write('workspace/index.json', '{')
    await expect(installExampleProjects(options())).rejects.toThrow()
    expect(await fs.readFile(dir('workspace/index.json'), 'utf8')).toBe('{')
    await expect(fs.access(dir('profile/example-projects.json'))).rejects.toThrow()
  })

  it('only seeds isolated workspaces on explicit opt-in', () => {
    const env = { EDITOR_WORKSPACE: dir('workspace') }
    expect(resolveExamplesDir(env, dir('library'))).toBeUndefined()
    expect(resolveExamplesDir({ ...env, EDITOR_EXAMPLES_DIR: dir('override') }, dir('library')))
      .toBe(dir('override'))
    expect(resolveExamplesDir({}, dir('library'))).toBe(dir('library'))
  })

  it('does nothing when the app ships no examples', async () => {
    expect(await installExampleProjects({ ...options(), examplesDir: dir('none') })).toEqual([])
  })
})
