// @editor/ui's `patchOf` and `DocumentSync` (packages/editor-ui/src/document-patch.ts): `node --test test/*.test.ts` from
// v2/video-editor/desktop (Node's type stripping).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { DocumentSync, patchOf, type ProjectFile } from '../packages/editor-ui/src/document-patch.ts'

const item = (id: string, x = 0) => ({ id, trackId: 't', from: 0, durationInFrames: 30, type: 'video', transform: { x } })
const file = (items: ReturnType<typeof item>[], extra: Record<string, unknown> = {}): ProjectFile => ({
  schemaVersion: 15,
  metadata: { width: 320, height: 180, fps: 30 },
  timeline: { tracks: [{ id: 't' }], items, transitions: [], keyframes: [], compositions: [] },
  ...extra,
})

test('a moved item is one upsert, a new one an upsert, a gone one a removal', () => {
  const a = item('a')
  const before = file([a, item('b')])
  // `a` unchanged keeps its object, as the stores keep it
  const after = file([a, item('b', 5), item('c')])
  assert.deepEqual(patchOf(before, after), {
    ops: [
      { op: 'upsert', in: 'items', value: item('b', 5) },
      { op: 'upsert', in: 'items', value: item('c') },
    ],
  })
  assert.deepEqual(patchOf(after, file([a])), {
    ops: [
      { op: 'remove', in: 'items', id: 'b' },
      { op: 'remove', in: 'items', id: 'c' },
    ],
  })
})

test('metadata and tracks are set whole; a change elsewhere asks for a snapshot', () => {
  const before = file([item('a')])
  const after = { ...before, metadata: { width: 320, height: 180, fps: 60 } }
  assert.deepEqual(patchOf(before, after)?.ops, [{ op: 'set', key: 'metadata', value: { width: 320, height: 180, fps: 60 } }])
  assert.equal(patchOf(before, file([item('a')], { name: 'renamed' })), null)
})

test('a composition child is patched inside its composition', () => {
  const comp = (items: ReturnType<typeof item>[]) => ({ id: 'S', width: 100, height: 100, items, keyframes: [], transitions: [] })
  const before: ProjectFile = { ...file([]), timeline: { ...file([]).timeline, compositions: [comp([item('k')])] } }
  const after: ProjectFile = { ...file([]), timeline: { ...file([]).timeline, compositions: [comp([item('k', 3)])] } }
  assert.deepEqual(patchOf(before, after)?.ops, [{ op: 'upsert', in: 'items', value: item('k', 3), composition: 'S' }])
})

test('the first push is a snapshot, then patches with the next revision, nothing for no change', () => {
  const sent: string[] = []
  const sync = new DocumentSync({
    snapshot: (_text, revision) => sent.push(`snapshot ${revision}`),
    patch: (text, revision) => sent.push(`patch ${revision} ${JSON.parse(text).ops.length}`),
  })
  const a = item('a')
  assert.equal(sync.update(file([a])), 1)
  assert.equal(sync.update(file([a])), 1, 'nothing changed')
  assert.equal(sync.update(file([item('a', 1)])), 2)
  assert.equal(sync.update(file([item('a', 1)], { name: 'renamed' })), 3)
  assert.deepEqual(sent, ['snapshot 1', 'patch 2 1', 'snapshot 3'])
})

test('after resync the next push is a snapshot at the next revision (the engine opened again)', () => {
  const sent: string[] = []
  const sync = new DocumentSync({
    snapshot: (_text, revision) => sent.push(`snapshot ${revision}`),
    patch: (_text, revision) => sent.push(`patch ${revision}`),
  })
  const a = item('a')
  sync.update(file([a]))
  sync.update(file([item('a', 1)]))
  sync.resync()
  // the same document again: the engine holds nothing, so it goes whole, with a new revision
  assert.equal(sync.update(file([item('a', 1)])), 3)
  assert.equal(sync.update(file([item('a', 2)])), 4)
  assert.deepEqual(sent, ['snapshot 1', 'patch 2', 'snapshot 3', 'patch 4'])
})
