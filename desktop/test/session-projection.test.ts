import assert from 'node:assert/strict'
import { test } from 'node:test'
import {
  buildTypedCommandFromDiff,
  canonical21ToUiKeyframes,
  computeMinimalSessionPatch,
  uiKeyframesToCanonical21,
  type SessionPatchDocLike,
} from '../packages/editor-ui/src/features/timeline/stores/session-patch.ts'

const doc = (
  items: SessionPatchDocLike['timeline']['items'] = [],
  extras: Partial<SessionPatchDocLike['timeline']> = {},
): SessionPatchDocLike => ({
  schemaVersion: '2.1',
  metadata: { width: 1920, height: 1080, fps: 30 },
  timeline: { tracks: [{ id: 't1' }], items, ...extras },
})

test('computeMinimalSessionPatch emits empty ops when unchanged', () => {
  const a = doc([{ id: 'i1', from: 0 }])
  const patch = computeMinimalSessionPatch(a, doc([{ id: 'i1', from: 0 }]))
  assert.deepEqual(patch, { ops: [] })
})

test('computeMinimalSessionPatch emits upsert and remove ops for items and compositions', () => {
  const before = doc([{ id: 'i1', x: 1 }, { id: 'i2', x: 2 }], {
    compositions: [{ id: 'c1', items: [{ id: 'ci1', v: 1 }] }],
  })
  const after = doc([{ id: 'i2', x: 9 }], {
    compositions: [{ id: 'c1', items: [{ id: 'ci1', v: 2 }, { id: 'ci2', v: 3 }] }],
  })
  const patch = computeMinimalSessionPatch(before, after)
  assert.ok(patch)
  assert.equal(patch.ops.length, 4)
  assert.deepEqual(
    patch.ops.map((o) => (o.op === 'set' ? o.key : `${o.op}:${o.in}:${o.composition ?? ''}`)),
    ['upsert:items:', 'remove:items:', 'upsert:items:c1', 'upsert:items:c1'],
  )
})

test('buildTypedCommandFromDiff emits native setTransform and setProjectMetadata', () => {
  const before = doc([{ id: 'v0', transform: { x: 0, y: 0, width: 100, height: 100 } }])
  const afterMoved = doc([{ id: 'v0', transform: { x: 42, y: 0, width: 100, height: 100 } }])
  const cmd = buildTypedCommandFromDiff('UPDATE_TRANSFORM', before, afterMoved, null)
  assert.deepEqual(cmd, {
    op: 'setTransform',
    composition_id: null,
    item_id: 'v0',
    transform: { x: 42 },
  })

  const resized: SessionPatchDocLike = { ...before, metadata: { width: 1280, height: 720, fps: 60 } }
  assert.deepEqual(buildTypedCommandFromDiff('UPDATE_PROJECT_METADATA', before, resized), {
    op: 'setProjectMetadata',
    width: 1280,
    height: 720,
    fps: 60,
  })
})

test('buildTypedCommandFromDiff falls back to applyJsonPatch for compound timeline ops', () => {
  const before = doc([{ id: 'v1', from: 0, durationInFrames: 60 }])
  const after = doc([
    { id: 'v1', from: 0, durationInFrames: 30 },
    { id: 'v2', from: 30, durationInFrames: 30 },
  ])
  const cmd = buildTypedCommandFromDiff('SPLIT_ITEM', before, after)
  assert.equal(cmd?.op, 'applyJsonPatch')
})

test('uiKeyframesToCanonical21 and canonical21ToUiKeyframes round-trip scalar and vector lanes', () => {
  const ui = [
    {
      itemId: 'v0',
      animationVersion: 2,
      properties: [
        {
          property: 'opacity',
          keyframes: [
            {
              id: 'kf1',
              frame: 5,
              value: 0.75,
              easing: 'cubic-bezier',
              easingConfig: { type: 'cubic-bezier', bezier: { x1: 0.42, y1: 0, x2: 0.58, y2: 1 } },
            },
          ],
        },
      ],
      vectorProperties: [
        {
          property: 'position',
          keyframes: [{ id: 'vk1', frame: 10, value: { x: 100, y: 200 }, easing: 'linear' }],
        },
      ],
      propertyLinks: [
        {
          id: 'l1',
          targetProperty: 'x',
          sourceItemId: 'v1',
          sourceProperty: 'x',
          enabled: true,
          timeOffsetFrames: 2,
        },
      ],
    },
  ]

  const canonical = uiKeyframesToCanonical21(ui)
  assert.equal(canonical.length, 1)
  assert.equal('properties' in canonical[0], false)
  assert.equal('vectorProperties' in canonical[0], false)
  assert.equal('propertyLinks' in canonical[0], false)
  assert.deepEqual(canonical[0].lanes, [
    {
      property: 'opacity',
      keyframes: [
        {
          id: 'kf1',
          frame: 5,
          value: 0.75,
          easing: 'cubic-bezier',
          easingConfig: { type: 'cubic-bezier', bezier: { x1: 0.42, y1: 0, x2: 0.58, y2: 1 } },
        },
      ],
    },
    {
      property: 'position',
      keyframes: [{ id: 'vk1', frame: 10, value: [100, 200], easing: 'linear' }],
    },
  ])
  assert.deepEqual(canonical[0].links, [
    {
      type: 'link',
      targetProperty: 'x',
      sourceItemId: 'v1',
      sourceProperty: 'x',
      enabled: true,
      timeOffsetFrames: 2,
    },
  ])

  const back = canonical21ToUiKeyframes(canonical)
  assert.equal(back.length, 1)
  assert.deepEqual((back[0].properties as unknown[])[0], {
    property: 'opacity',
    keyframes: [
      {
        id: 'kf1',
        frame: 5,
        value: 0.75,
        easing: 'cubic-bezier',
        easingConfig: { type: 'cubic-bezier', bezier: { x1: 0.42, y1: 0, x2: 0.58, y2: 1 } },
      },
    ],
  })
  assert.deepEqual((back[0].vectorProperties as unknown[])[0], {
    property: 'position',
    keyframes: [{ id: 'vk1', frame: 10, value: { x: 100, y: 200 }, easing: 'linear' }],
  })
})

test('computeMinimalSessionPatch ignores non-engine project/timeline UI metadata', () => {
  const beforeWithUiExtras: SessionPatchDocLike = {
    schemaVersion: '2.1',
    id: 'p1',
    name: 'Proj',
    createdAt: 1000,
    updatedAt: 2000,
    duration: 5,
    metadata: { width: 1920, height: 1080, fps: 30 },
    timeline: {
      tracks: [{ id: 't1', items: [] }],
      items: [{ id: 'v0', from: 0, durationInFrames: 60 }],
      markers: [{ id: 'm1', frame: 10 }],
    },
  }
  const afterCanonical: SessionPatchDocLike = {
    schemaVersion: '2.1',
    metadata: { width: 1920, height: 1080, fps: 30 },
    timeline: {
      tracks: [{ id: 't1' }],
      items: [{ id: 'v0', from: 0, durationInFrames: 30 }],
    },
  }
  const patch = computeMinimalSessionPatch(beforeWithUiExtras, afterCanonical)
  assert.ok(patch)
  assert.equal(patch.ops.length, 1)
  assert.equal(patch.ops[0]?.op, 'upsert')
  assert.equal(patch.ops[0]?.op === 'upsert' ? patch.ops[0].in : '', 'items')
})

test('uiKeyframesToCanonical21 strips separatedVectorProperties and preserves expression type', () => {
  const ui = [
    {
      itemId: 'v0',
      animationVersion: 2,
      separatedVectorProperties: ['position'],
      properties: [
        { property: 'x', keyframes: [{ id: 'x1', frame: 0, value: 12, easing: 'linear' }] },
        { property: 'y', keyframes: [{ id: 'y1', frame: 0, value: 34, easing: 'linear' }] },
      ],
      expressions: [
        { type: 'expression', targetProperty: 'opacity', source: 'value * 0.5', enabled: true },
      ],
    },
  ]
  const canonical = uiKeyframesToCanonical21(ui)
  assert.equal('separatedVectorProperties' in canonical[0]!, false)
  assert.deepEqual(canonical[0]?.expressions, [
    { type: 'expression', targetProperty: 'opacity', source: 'value * 0.5', enabled: true },
  ])

  const back = canonical21ToUiKeyframes(canonical)
  assert.deepEqual(back[0]?.separatedVectorProperties, ['position'])
  assert.deepEqual(back[0]?.expressions, [
    { type: 'expression', targetProperty: 'opacity', source: 'value * 0.5', enabled: true },
  ])
})

test('buildTypedCommandFromDiff maps masterBusDb change to setProjectMetadata', () => {
  const before = doc([])
  const after = doc([], { masterBusDb: -6 })
  assert.deepEqual(buildTypedCommandFromDiff('SET_MASTER_BUS_DB', before, after), {
    op: 'setProjectMetadata',
    master_bus_db: -6,
  })
})
