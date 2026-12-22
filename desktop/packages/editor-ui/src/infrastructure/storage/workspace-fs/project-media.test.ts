import { beforeEach, describe, expect, it, vi } from 'vitest'

const { files, project } = vi.hoisted(() => ({
  files: new Map<string, unknown>(),
  project: { current: null as unknown },
}))

vi.mock('./root', () => ({ requireWorkspaceRoot: () => '/workspace' }))
vi.mock('./fs-primitives', () => ({
  readJson: async (_root: string, path: string[]) => files.get(path.join('/')) ?? null,
  writeJsonAtomic: async (_root: string, path: string[], value: unknown) => {
    files.set(path.join('/'), value)
  },
  listDirectory: async () => [],
}))
vi.mock('./projects', () => ({ getProject: async () => project.current }))
vi.mock('./media', () => ({ getMedia: async (id: string) => ({ id }) }))

import { getMediaForProject } from './project-media'

describe('getMediaForProject', () => {
  beforeEach(() => files.clear())

  it('restores the link of sky panoramas and models that only the 3D scene uses', async () => {
    project.current = {
      timeline: {
        items: [
          { type: 'image', mediaId: 'still' },
          { type: 'gltf', mediaId: 'model' },
        ],
        scene3d: { sky: { kind: 'image', mediaId: 'root-sky' } },
        compositions: [
          { items: [], scene3d: { sky: { kind: 'image', mediaId: 'nested-sky' } } },
          { items: [], scene3d: { sky: { kind: 'solid' } } },
        ],
      },
    }

    const media = await getMediaForProject('p1')

    expect(media.map((m) => m.id).sort()).toEqual(['model', 'nested-sky', 'root-sky', 'still'])
  })
})
