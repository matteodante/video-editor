import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { waitFor } from './e2e-smoke.mjs'
import { getLiveSessionProject } from './e2e-parity-helpers.mjs'

// Two selected layers overlap. The rotated red bar is reflected about its
// off-center pivot and covers different pixels than its untransformed box.
function seed(workspaceDir, projectId) {
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'))
  const track = (id, order) => ({
    id, order, name: id, kind: 'video', height: 60, visible: true, locked: false, muted: false, solo: false,
  })
  const rect = (id, fillColor, transform) => ({
    id, label: id, trackId: id + '-track', type: 'shape', shapeType: 'rectangle',
    fillColor, from: 0, durationInFrames: 120, transform: { opacity: 1, ...transform },
  })
  doc.timeline = {
    tracks: [track('bar-track', 0), track('base-track', 1)],
    items: [
      rect('bar', '#ff0000', {
        x: 150, y: 80, width: 600, height: 160, rotation: 90, anchorX: 150, anchorY: 80,
        flipHorizontal: true,
      }),
      rect('base', '#0000ff', { x: 0, y: 0, width: 1600, height: 940, rotation: 0 }),
    ],
    transitions: [], keyframes: [], compositions: [],
  }
  doc.duration = 120 / doc.metadata.fps
  assert.deepEqual([doc.metadata.width, doc.metadata.height], [1920, 1080])
  fs.writeFileSync(file, JSON.stringify(doc))
}

export async function run({ cdp, workspaceDir, projectId, open, shot }) {
  seed(workspaceDir, projectId)
  await open()
  const before = await getLiveSessionProject(cdp)
  const selection = () => cdp.evalValue(`[...document.querySelectorAll('[data-timeline-item][data-selected=true]')].map(e => e.dataset.itemId).sort()`)
  for (const [px, py, expected] of [[960, 310, 'bar'], [1290, 620, 'base'], [960, 620, 'bar']]) {
    const u = px / 1920, v = py / 1080
    await cdp.evalValue("window.__m3Select(['bar', 'base'])")
    await waitFor('group selection', async () => (await selection()).join(',') === 'bar,base')
    const point = await waitFor('group gizmo', () => cdp.evalValue(`(async () => {
      const area = document.querySelector('[data-engine-preview] canvas')?.getBoundingClientRect()
      if (!area) return null
      const x = area.x + area.width * ${u}, y = area.y + area.height * ${v}
      if (document.elementFromPoint(x, y)?.dataset.gizmo !== 'border') return null
      const rgb = (await window.__m3Sample([[${u}, ${v}]]))?.values[0]
      return rgb && {x, y, rgb}
    })()`))
    const [r, , b] = point.rgb
    assert(expected === 'bar' ? r > .9 && b < .1 : r < .1 && b > .9, JSON.stringify(point))
    await cdp.click(point.x, point.y)
    await waitFor('picked ' + expected + ' at ' + [px, py], async () => (await selection()).join(',') === expected, 3000)
    await shot('picked-' + px + '-' + py)
    console.log('group click', { px, py, expected, rgb: point.rgb })
  }
  assert.equal((await getLiveSessionProject(cdp)).revision, before.revision, 'Picking a layer must not store a transform')
}
