import { describe, expect, it } from 'vitest'
import type { Project, ProjectTimeline } from '@/types/project'
import { migrateProject } from './index'

type Item = ProjectTimeline['items'][number]

const track = {
  id: 't1',
  name: 'V1',
  kind: 'video' as const,
  height: 72,
  locked: false,
  visible: true,
  muted: false,
  solo: false,
  order: 0,
}

function shape(id: string, from: number, overrides: Partial<Item> = {}): Item {
  return {
    id,
    trackId: 't1',
    from,
    durationInFrames: 60,
    label: id,
    type: 'shape',
    shapeType: 'rectangle',
    ...overrides,
  }
}

function project(schemaVersion: Project['schemaVersion']): Project {
  return {
    id: 'masks',
    name: 'Masks',
    description: '',
    createdAt: 0,
    updatedAt: 0,
    duration: 8,
    schemaVersion,
    revision: 1,
    metadata: { width: 1280, height: 720, fps: 30 },
    timeline: {
      tracks: [track],
      items: [
        shape('mask', 0, { isMask: true }),
        shape('subtract-mask', 60, { isMask: true, maskMode: 'subtract' }),
        shape('plain-shape', 120),
        shape('not-a-mask', 180, { isMask: false }),
      ],
      compositions: [
        {
          id: 'comp-1',
          name: 'Comp',
          items: [
            shape('comp-mask', 0, { isMask: true }),
            shape('comp-difference', 60, { isMask: true, maskMode: 'difference' }),
          ],
          tracks: [track],
          fps: 30,
          width: 1280,
          height: 720,
          durationInFrames: 120,
        },
      ],
    },
  }
}

function modes(items: readonly Item[] | undefined) {
  return Object.fromEntries((items ?? []).map((item) => [item.id, item.maskMode]))
}

describe('legacy mask mode upgrade', () => {
  it('gives masks without a mode intersect when a numeric-version project upgrades to 2.1', () => {
    const result = migrateProject(project(15))

    expect(result.migrated).toBe(true)
    expect(modes(result.project.timeline?.items)).toEqual({
      mask: 'intersect',
      'subtract-mask': 'subtract',
      'plain-shape': undefined,
      'not-a-mask': undefined,
    })
    expect(modes(result.project.timeline?.compositions?.[0]?.items)).toEqual({
      'comp-mask': 'intersect',
      'comp-difference': 'difference',
    })
  })

  it('leaves masks without a mode alone in a 2.1 project, and a second pass changes nothing', () => {
    // A hand-written 2.1 fixture still takes normalization defaults (track heights and the like)
    // on its first pass, so the "nothing changed" check runs on the normalized result.
    const canonical = migrateProject(project('2.1'))
    expect(migrateProject(canonical.project).migrated).toBe(false)
    expect(modes(canonical.project.timeline?.items).mask).toBeUndefined()
    expect(modes(canonical.project.timeline?.compositions?.[0]?.items)['comp-mask']).toBeUndefined()

    const upgraded = migrateProject(project(15)).project
    const secondPass = migrateProject(upgraded)
    expect(secondPass.migrated).toBe(false)
    expect(secondPass.project.timeline).toEqual(upgraded.timeline)
  })
})
