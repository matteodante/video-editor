import { beforeEach, describe, expect, it } from 'vitest'
import type { AudioBus } from '@/types/audio'
import type { Project } from '@/types/project'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { useSelectionStore } from '@/shared/state/selection'
import { createSelectionApi } from '@/studio/sdk/namespaces/selection'
import { useMixerStore } from '@/features/timeline/deps/audio-mixer-store'
import { makeTimelineTrack } from '../test-helpers'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useItemsStore } from './items-store'
import { buildCanonicalProjectSnapshot, projectSessionJsonToStores } from './session-projection'
import { useSessionStore } from './session-store'
import { buildTimelineFromStores, hydrateTimelineStoresFromProject } from './timeline-persistence'

const BUSES: AudioBus[] = [
  { id: 'bus-1', name: 'Dialogue', volume: -3 },
  { id: 'bus-2', name: 'Music', outputBusId: 'bus-1', sends: [{ busId: 'bus-1', levelDb: -6 }] },
]

describe('project settings across session projection, snapshots, save and load', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useCompositionNavigationStore.getState().resetToRoot()
    useMixerStore.getState().setBuses([])
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 0 })])
    useItemsStore.getState().setItems([])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-buses',
      name: 'Buses',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
    })
  })

  it('clears the previous scene when opening a project without tracks', async () => {
    const project = useProjectStore.getState().currentProject!
    const scene3d = { sky: { kind: 'image', mediaId: 'previous-sky' } }
    const timeline = { tracks: useItemsStore.getState().tracks, items: [], scene3d }
    await hydrateTimelineStoresFromProject({ ...project, timeline })
    expect(buildTimelineFromStores()).toMatchObject({ scene3d })
    expect(buildCanonicalProjectSnapshot()?.timeline).toMatchObject({ scene3d })

    await hydrateTimelineStoresFromProject({ ...project, timeline: { tracks: [], items: [] } })
    expect(buildTimelineFromStores()).not.toHaveProperty('scene3d')
    expect(buildCanonicalProjectSnapshot()?.timeline).not.toHaveProperty('scene3d')
  })

  it('selects a camera or a light only while the scene has it', () => {
    const bare = buildCanonicalProjectSnapshot()
    if (!bare) throw new Error('no snapshot')
    const project = (cameras: object[], lights: object[]) =>
      projectSessionJsonToStores(JSON.stringify({ ...bare, timeline: { ...bare.timeline, cameras, lights } }))
    const selected = () => useSelectionStore.getState().selectedSceneObject
    const eye = { kind: 'camera', id: 'eye' } as const
    const sun = { kind: 'light', id: 'sun' } as const

    project([{ id: 'eye' }], [{ id: 'sun' }])
    useSelectionStore.getState().selectSceneObject(eye)
    project([{ id: 'eye' }], [])
    expect(selected()).toEqual(eye)
    project([], [{ id: 'sun' }])
    expect(selected()).toBeNull()
    useSelectionStore.getState().selectSceneObject(sun)
    project([], [{ id: 'sun' }])
    expect(selected()).toEqual(sun)
    // An extension that selects something else takes the light's place.
    createSelectionApi().set({ tracks: ['a1'] })
    expect(selected()).toBeNull()
    useSelectionStore.getState().selectSceneObject(sun)
    project([], [])
    expect(selected()).toBeNull()
  })

  it('hydrates buses from the session, carries them in the snapshot, and gets them back on rollback', () => {
    const bare = buildCanonicalProjectSnapshot()
    if (!bare) throw new Error('no snapshot')
    expect(bare.timeline.audioBuses).toBeUndefined()

    projectSessionJsonToStores(JSON.stringify({ ...bare, timeline: { ...bare.timeline, audioBuses: BUSES } }))
    expect(useMixerStore.getState().buses).toEqual(BUSES)
    const withBuses = buildCanonicalProjectSnapshot()
    expect(withBuses?.timeline.audioBuses).toEqual(BUSES)

    // The engine leaves `audioBuses` out once the last bus is gone.
    projectSessionJsonToStores(JSON.stringify(bare))
    expect(useMixerStore.getState().buses).toEqual([])
    expect(buildCanonicalProjectSnapshot()?.timeline.audioBuses).toBeUndefined()

    // A rollback re-projects an earlier UI snapshot: the buses it held come back.
    projectSessionJsonToStores(JSON.stringify(withBuses))
    expect(useMixerStore.getState().buses).toEqual(BUSES)
  })

  it('saves buses with the project and opens them without the previous project view state', async () => {
    useMixerStore.getState().setAutomationMode('bus-1', 'touch')
    useMixerStore.getState().toggleLane('a1')
    const project = (audioBuses?: AudioBus[]) =>
      ({
        id: 'proj-two',
        name: 'Two',
        description: '',
        createdAt: 0,
        updatedAt: 0,
        duration: 0,
        metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
        timeline: {
          tracks: [
            {
              id: 'a1',
              name: 'A1',
              kind: 'audio',
              height: 72,
              locked: false,
              visible: true,
              muted: false,
              solo: false,
              order: 0,
              outputBusId: 'bus-2',
            },
          ],
          items: [],
          ...(audioBuses ? { audioBuses } : {}),
        },
      }) as Project

    await hydrateTimelineStoresFromProject(project(BUSES))
    expect(useMixerStore.getState()).toMatchObject({ buses: BUSES, automationModes: {}, visibleLanes: {} })
    const saved = buildTimelineFromStores()
    expect(saved.audioBuses).toEqual(BUSES)
    expect(saved.tracks[0]?.outputBusId).toBe('bus-2')

    await hydrateTimelineStoresFromProject(project())
    expect(useMixerStore.getState().buses).toEqual([])
    expect(buildTimelineFromStores().audioBuses).toBeUndefined()
  })
})
