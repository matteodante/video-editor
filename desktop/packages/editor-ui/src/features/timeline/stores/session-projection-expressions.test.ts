import { beforeEach, describe, expect, it } from 'vitest'
import type { Project } from '@/types/project'
import type { ExpressionControl } from '@/types/keyframe'
import { useProjectStore } from '@/features/timeline/deps/projects'
import { makeTimelineTrack, makeTimelineVideoItem } from '../test-helpers'
import { setPropertyExpression } from './actions/keyframe-actions'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useCompositionsStore } from './compositions-store'
import { useItemsStore } from './items-store'
import { useKeyframesStore } from './keyframes-store'
import {
  buildCanonicalProjectSnapshot,
  buildMinimalSessionPatch,
  projectSessionJsonToStores,
  type CanonicalProjectDoc,
  type UiDisplayMeta,
} from './session-projection'
import { useSessionStore } from './session-store'
import { buildTimelineFromStores, hydrateTimelineStoresFromProject } from './timeline-persistence'

const ITEM_ID = 'video-1'

const CONTROLS: ExpressionControl[] = [
  { id: 'fade', name: 'Fade', kind: 'slider', value: 50 },
  { id: 'accent', name: 'Accent', kind: 'color', value: [1, 0.5, 0, 1] },
  { id: 'target', name: 'Target', kind: 'point', value: [10, 20] },
]

const AE_EXPRESSION = {
  type: 'expression',
  targetProperty: 'opacity',
  source: 'effect("Fade")("Slider")',
  enabled: true,
  language: 'ae',
} as const

/** An expression an older project wrote: no `language` key, so the session reads the old dialect. */
const LEGACY_EXPRESSION = {
  type: 'expression',
  targetProperty: 'rotation',
  source: 'value + frame',
  enabled: true,
} as const

const POINT_LANE = {
  property: 'control:point:target',
  keyframes: [
    { id: 'p0', frame: 0, value: [10, 20], easing: 'linear' },
    { id: 'p1', frame: 30, value: [40, 50], easing: 'linear' },
  ],
}

/** The keyframes entry as the Rust session writes it (`lanes`/`links`/`expressions`/`controls`). */
const SESSION_ENTRY = {
  itemId: ITEM_ID,
  lanes: [POINT_LANE],
  links: [],
  expressions: [AE_EXPRESSION, LEGACY_EXPRESSION],
  controls: CONTROLS,
}

type Entry = Record<string, unknown> & { itemId?: string }

const COMP_ID = 'comp-title'
const COMP_ITEM_ID = 'title-layer'

/** What the session writes after the first "Add control" on a layer with no animation. */
const CONTROLS_ONLY_ENTRY = {
  itemId: ITEM_ID,
  lanes: [],
  links: [],
  expressions: [],
  controls: [CONTROLS[0]],
}

/** Display metadata with a separated vector property recorded, so projection merges it in. */
const DISPLAY_META = {
  projectId: 'proj-expressions',
  projectName: 'Expressions',
  projectMetadata: null,
  tracksById: {},
  itemsById: {},
  compositionsById: {},
  separatedVectorPropertiesByItemId: { [ITEM_ID]: ['position'] },
  markers: [],
  inPoint: null,
  outPoint: null,
} satisfies UiDisplayMeta

/** A template-like composition whose layer carries an AE expression and two controls. */
function compositionDoc(): CanonicalProjectDoc {
  const bare = buildCanonicalProjectSnapshot()
  if (!bare) throw new Error('no snapshot')
  const composition = {
    id: COMP_ID,
    name: 'Title',
    editorKind: 'composite-2d',
    fps: 30,
    width: 1920,
    height: 1080,
    durationInFrames: 90,
    tracks: [makeTimelineTrack({ id: 'ct1', name: 'T1', kind: 'video', order: 0 })],
    items: [makeTimelineVideoItem({ id: COMP_ITEM_ID, trackId: 'ct1' })],
    transitions: [],
    keyframes: [
      {
        itemId: COMP_ITEM_ID,
        lanes: [],
        links: [],
        expressions: [AE_EXPRESSION],
        controls: CONTROLS.slice(0, 2),
      },
    ],
  }
  return {
    ...bare,
    timeline: {
      ...bare.timeline,
      compositions: [composition],
    } as unknown as CanonicalProjectDoc['timeline'],
  }
}

function snapshotCompositionEntry(): Entry | undefined {
  const compositions = (buildCanonicalProjectSnapshot()?.timeline.compositions ?? []) as unknown as {
    id: string
    keyframes?: Entry[]
  }[]
  return compositions.find((c) => c.id === COMP_ID)?.keyframes?.find((e) => e.itemId === COMP_ITEM_ID)
}

function sessionDoc(): CanonicalProjectDoc {
  const bare = buildCanonicalProjectSnapshot()
  if (!bare) throw new Error('no snapshot')
  return {
    ...bare,
    timeline: {
      ...bare.timeline,
      items: [makeTimelineVideoItem({ id: ITEM_ID, trackId: 'v1' })],
      keyframes: [structuredClone(SESSION_ENTRY)] as unknown as CanonicalProjectDoc['timeline']['keyframes'],
    },
  }
}

function keyframeOps(before: CanonicalProjectDoc, after: CanonicalProjectDoc) {
  return (buildMinimalSessionPatch(before, after)?.ops ?? []).filter(
    (op) => op.op !== 'set' && op.in === 'keyframes',
  )
}

function upsertedEntry(before: CanonicalProjectDoc, after: CanonicalProjectDoc): Entry {
  const op = keyframeOps(before, after).find((candidate) => candidate.op === 'upsert')
  if (!op || op.op !== 'upsert') throw new Error('the edit sent no keyframes upsert')
  return op.value as Entry
}

describe('expression language and Expression Controls across projection and patches', () => {
  beforeEach(() => {
    useSessionStore.getState().resetSession()
    useCompositionNavigationStore.getState().resetToRoot()
    useItemsStore.getState().setTracks([makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })])
    useItemsStore.getState().setItems([])
    useKeyframesStore.getState().setKeyframes([])
    useProjectStore.getState().setCurrentProject({
      id: 'proj-expressions',
      name: 'Expressions',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
    })
  })

  it('keeps an AE expression, a legacy expression, the controls and a keyframed point control through a store edit', () => {
    const before = sessionDoc()
    projectSessionJsonToStores(JSON.stringify(before))

    useKeyframesStore.getState()._addKeyframe(ITEM_ID, 'x', 12, 300)
    const entry = upsertedEntry(before, buildCanonicalProjectSnapshot()!)

    expect(entry.expressions).toEqual([AE_EXPRESSION, LEGACY_EXPRESSION])
    expect((entry.expressions as Entry[])[1]).not.toHaveProperty('language')
    expect(entry.controls).toEqual(CONTROLS)
    expect(entry.lanes).toContainEqual(POINT_LANE)
  })

  it('keeps a controls-only entry when its last expression is removed', () => {
    const before = sessionDoc()
    projectSessionJsonToStores(JSON.stringify(before))

    useKeyframesStore.getState()._removePropertyExpression(ITEM_ID, 'opacity')
    useKeyframesStore.getState()._removePropertyExpression(ITEM_ID, 'rotation')
    useKeyframesStore.getState()._removeKeyframesForProperty(ITEM_ID, 'control:point:target' as never)
    const after = buildCanonicalProjectSnapshot()!

    expect(keyframeOps(before, after).some((op) => op.op === 'remove')).toBe(false)
    const entry = upsertedEntry(before, after)
    expect(entry.controls).toEqual(CONTROLS)
    expect(entry.expressions).toBeUndefined()
  })

  it('stores an applied expression as After Effects syntax', () => {
    const before = sessionDoc()
    projectSessionJsonToStores(JSON.stringify(before))

    setPropertyExpression(ITEM_ID, 'rotation', 'value + time * 90', true)
    const entry = upsertedEntry(before, buildCanonicalProjectSnapshot()!)

    expect(entry.expressions).toEqual([
      AE_EXPRESSION,
      { type: 'expression', targetProperty: 'rotation', source: 'value + time * 90', enabled: true, language: 'ae' },
    ])
    expect(entry.controls).toEqual(CONTROLS)
  })

  it('projects a controls-only entry into the stores and back, the same on every round trip', () => {
    const doc = sessionDoc()
    doc.timeline.keyframes = [structuredClone(CONTROLS_ONLY_ENTRY)] as unknown as CanonicalProjectDoc['timeline']['keyframes']
    const projected = projectSessionJsonToStores(JSON.stringify(doc), DISPLAY_META)

    expect(useKeyframesStore.getState().keyframesByItemId[ITEM_ID]?.controls).toEqual([CONTROLS[0]])
    const entry = buildCanonicalProjectSnapshot()?.timeline.keyframes?.find(
      (candidate) => candidate.itemId === ITEM_ID,
    ) as unknown as Entry | undefined
    expect(entry?.controls).toEqual([CONTROLS[0]])
    // The session store keeps the projection as the committed document, so the next diff starts there.
    const reprojected = projectSessionJsonToStores(JSON.stringify(projected), DISPLAY_META)
    expect(keyframeOps(projected, reprojected)).toEqual([])
    expect(useKeyframesStore.getState().keyframesByItemId[ITEM_ID]?.controls).toEqual([CONTROLS[0]])
  })

  it('keeps the controls and the language of a layer inside a composition, entered or not', () => {
    projectSessionJsonToStores(JSON.stringify(compositionDoc()))
    const stored = useCompositionsStore
      .getState()
      .getComposition(COMP_ID)
      ?.keyframes.find((entry) => entry.itemId === COMP_ITEM_ID)
    expect(stored?.controls).toEqual(CONTROLS.slice(0, 2))
    expect(snapshotCompositionEntry()?.controls).toEqual(CONTROLS.slice(0, 2))
    expect(snapshotCompositionEntry()?.expressions).toEqual([AE_EXPRESSION])

    useCompositionNavigationStore.getState().enterComposition(COMP_ID, 'Title')
    expect(useKeyframesStore.getState().keyframesByItemId[COMP_ITEM_ID]?.controls).toEqual(CONTROLS.slice(0, 2))

    useCompositionNavigationStore.getState().resetToRoot()
    expect(snapshotCompositionEntry()?.controls).toEqual(CONTROLS.slice(0, 2))
    const saved = buildTimelineFromStores()
      .compositions?.find((c) => c.id === COMP_ID)
      ?.keyframes?.find((entry) => entry.itemId === COMP_ITEM_ID)
    expect(saved?.controls).toEqual(CONTROLS.slice(0, 2))
    expect(saved?.expressions).toEqual([AE_EXPRESSION])
  })

  it('saves and opens the language and the controls with the project', async () => {
    const project = {
      id: 'proj-saved',
      name: 'Saved',
      description: '',
      createdAt: 0,
      updatedAt: 0,
      duration: 0,
      metadata: { width: 1920, height: 1080, fps: 30, backgroundColor: '#101010' },
      timeline: {
        tracks: [makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 })],
        items: [makeTimelineVideoItem({ id: ITEM_ID, trackId: 'v1' })],
        keyframes: [structuredClone(SESSION_ENTRY)],
      },
    } as unknown as Project

    await hydrateTimelineStoresFromProject(project)
    const stored = useKeyframesStore.getState().keyframesByItemId[ITEM_ID]
    expect(stored?.controls).toEqual(CONTROLS)
    expect(stored?.expressions).toEqual([AE_EXPRESSION, LEGACY_EXPRESSION])

    const saved = buildTimelineFromStores().keyframes?.find((entry) => entry.itemId === ITEM_ID)
    expect(saved?.controls).toEqual(CONTROLS)
    expect(saved?.expressions).toEqual([AE_EXPRESSION, LEGACY_EXPRESSION])
  })
})
