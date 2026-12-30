import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { sleep, waitFor } from './e2e-smoke.mjs'
import {
  clickButtonByText, clickTestId, clickTimelineItem, compareSampleGrids,
  getLiveSessionProject, sampleDirectPreview,
} from './e2e-parity-helpers.mjs'

// Keep one visible video from the runner's disposable example, with no inherited effects.
function seed(workspaceDir, projectId) {
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'))
  const cut = doc.timeline.compositions.find(c => c.id === 'cut')
  const video = cut.items.find(item => item.id === 'cut-v0')
  const track = cut.tracks.find(track => track.id === video.trackId)
  delete video.stabilization
  video.effects = []
  video.fit = 'stretch'
  video.transform = { x: 0, y: 0, width: doc.metadata.width, height: doc.metadata.height, rotation: 0, opacity: 1 }
  doc.timeline = {
    tracks: [{ ...track, order: 0 }], items: [video], compositions: [], transitions: [], keyframes: [],
  }
  doc.duration = video.durationInFrames / doc.metadata.fps
  fs.writeFileSync(file, JSON.stringify(doc))
}

const grid = Array.from({ length: 48 * 27 }, (_, i) => [(i % 48 + .5) / 48, (Math.floor(i / 48) + .5) / 27])
const diff = (a, b) => compareSampleGrids(a, b).meanAbsDiff
const params = (doc, kind) => doc.timeline.items[0].effects?.find(e => e.effect.gpuEffectType === kind)?.effect.params
const pins = doc => JSON.parse(params(doc, 'gpu-puppet')?.pins ?? '[]')
const bezier = doc => JSON.parse(params(doc, 'gpu-bezier-warp')?.spec ?? '{}')

export async function run({ cdp, workspaceDir, projectId, open, shot, size }) {
  seed(workspaceDir, projectId)
  await size(1440, 900)
  await open()
  const click = id => clickTestId(cdp, id)
  const read = () => getLiveSessionProject(cdp)
  const pixels = () => sampleDirectPreview(cdp, grid)
  const mouse = (type, x, y) => cdp.send('Input.dispatchMouseEvent', {
    type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
  })
  const frames = () => cdp.evalValue('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))')
  const slider = id => cdp.evalValue(`Number(document.querySelector('[data-testid="${id}"]')?.getAttribute('aria-valuenow'))`)
  async function drag({ x, y }, dx, dy, held, cancel = false) {
    const before = await read()
    if (cancel === 'lostcapture') {
      await cdp.evalValue(`document.querySelector('[data-testid=puppet-warp-overlay]').addEventListener(
        'gotpointercapture', e => e.target.dataset.pointer = e.pointerId, { once: true })`)
    }
    await mouse('mousePressed', x, y)
    try {
      for (const t of [.3, .65, 1]) await mouse('mouseMoved', x + dx * t, y + dy * t)
      await frames()
      await held?.()
      assert.equal((await read()).revision, before.revision, 'Warp edited the session while held')
      if (cancel === 'lostcapture') {
        await cdp.evalValue(`(() => {
          const el = document.querySelector('[data-testid=puppet-warp-overlay]')
          const id = Number(el.dataset.pointer)
          if (!el.hasPointerCapture(id)) throw Error('Missing warp capture')
          el.releasePointerCapture(id)
        })()`)
        await mouse('mouseMoved', x + dx + 1, y + dy)
      } else if (cancel) await cdp.key('Escape', 'Escape', 27)
    } finally {
      await mouse('mouseReleased', x + dx, y + dy)
    }
    await frames()
    if (cancel) {
      assert.equal((await read()).revision, before.revision, 'Cancelled warp entered history')
      return
    }
    const after = await waitFor('warp release', async () => {
      const current = await read()
      return current.revision > before.revision && current
    })
    assert.equal(after.revision, before.revision + 1, 'Expected one command on release')
    await frames()
    return after.doc
  }
  async function undo(check) {
    await click('timeline-undo-btn')
    await waitFor('one undo restores the entire edit', async () => check((await read()).doc))
    await frames()
  }
  async function scrub(id, kind, key) {
    const point = await waitFor(id, () => cdp.evalValue(`(() => {
      const el = document.querySelector('[data-testid="${id}"]')
      if (!el) return null
      el.scrollIntoView({ block: 'center', behavior: 'instant' })
      const r = el.getBoundingClientRect(), x = r.x + 8, y = r.y + r.height / 2
      return el.contains(document.elementFromPoint(x, y)) && { x, y }
    })()`))
    const initial = await slider(id)
    const previous = params((await read()).doc, kind)
    let held
    const check = async () => {
      held = await slider(id)
      assert(held > initial)
    }
    await drag(point, 19, 0, check, true)
    await waitFor('cancel slider ' + id, async () => await slider(id) === initial)
    const doc = await drag(point, 19, 0, check)
    const stored = params(doc, kind)
    assert.equal(stored[key], held)
    if (stored.grid) assert.equal(JSON.parse(stored.grid)[key], held)
    if (previous) {
      await undo(doc => params(doc, kind)?.[key] === initial)
      assert.deepEqual(params((await read()).doc, kind), previous)
      await waitFor('undo slider ' + id, async () => await slider(id) === initial)
    }
  }

  await clickTimelineItem(cdp, 'cut-v0')
  await click('clip-tab-vfx3d')
  await clickButtonByText(cdp, '^Tracker$', 'Tracking and warp')
  await click('vfx-toggle-warp-btn')
  const canvas = (u, v) => waitFor('warp canvas hit target', () => cdp.evalValue(`(() => {
    const el = document.querySelector('[data-testid="puppet-warp-overlay"]')
    if (!el) return null
    const r = document.querySelector('[data-player-container]').getBoundingClientRect()
    const x = Math.round(r.left + r.width * ${u}), y = Math.round(r.top + r.height * ${v})
    return document.elementFromPoint(x, y) === el && { x, y }
  })()`))
  const center = await canvas(.45, .45)
  const initial = await waitFor('initial frame', pixels)
  const restored = async () => {
    const sample = await pixels()
    return sample && diff(sample, initial) < .001
  }
  const pinVisible = () => cdp.evalValue("!!document.querySelector('[data-testid^=puppet-delete-]')")
  await drag(center, 35, 18, () => waitFor('temporary pin', pinVisible), true)
  await waitFor('discard temporary pin', async () => !await pinVisible())
  const created = await drag(center, 35, 18)
  const [pin] = pins(created)
  assert.equal(pins(created).length, 1)
  assert(pin.targetPos[0] > pin.restPos[0])
  const placed = { x: center.x + 35, y: center.y + 18 }
  const placedRevision = (await read()).revision
  await cdp.click(placed.x + 3, placed.y + 2)
  await frames()
  assert.equal((await read()).revision, placedRevision, 'Selecting an existing pin should not move it')
  await drag(placed, -46, 22, null, 'lostcapture')
  const moved = await drag(placed, -46, 22)
  assert.equal(pins(moved).length, 1)
  assert(pins(moved)[0].targetPos[0] < pin.targetPos[0])
  await undo(doc => pins(doc)[0]?.targetPos[0] === pin.targetPos[0])
  await scrub('puppet-mesh-density', 'gpu-puppet', 'density')
  await shot('puppet')
  await undo(doc => !params(doc, 'gpu-puppet'))

  await click('warp-tab-bezier-warp')
  const corner = await canvas(.005, .01)
  await waitFor('undo puppet preview', restored)
  let held
  const checkPreview = async () => {
    held = await waitFor('deformed image while held', async () => {
      const sample = await pixels()
      if (!sample || diff(sample, initial) <= .003) return null
      await sleep(120)
      const latest = await pixels()
      return latest && diff(sample, latest) < .001 && latest
    })
  }
  await drag(corner, 84, 55, checkPreview, true)
  await waitFor('cancelled preview', restored)
  const warped = await drag(corner, 84, 55, checkPreview)
  assert(bezier(warped).topLeft[0] > 0)
  await shot('bezier')
  await waitFor('released image matches held preview', async () => {
    const sample = await pixels()
    return sample && diff(held, sample) < .001
  })
  await undo(doc => !params(doc, 'gpu-bezier-warp'))
  await waitFor('undo Bézier preview', restored)

  for (const [axis, index] of [['X', 0], ['Y', 1]]) {
    const field = `input[aria-label="topLeft ${axis}"]`
    const point = await waitFor('Bézier coordinate ' + axis, () => cdp.evalValue(`(() => {
      const el = document.querySelector('${field}')
      if (!el) return null
      el.scrollIntoView({ block: 'center', behavior: 'instant' })
      const r = el.getBoundingClientRect(), x = Math.round(r.x + 8), y = Math.round(r.y + r.height / 2)
      return document.elementFromPoint(x, y) === el && { x, y }
    })()`))
    const coordinate = () => cdp.evalValue(`document.querySelector('${field}')?.valueAsNumber`)
    const check = async () => {
      await checkPreview()
      assert.equal(await coordinate(), .18)
    }
    await drag(point, 36, 0, check, true)
    await waitFor('cancel Bézier coordinate ' + axis, async () => await coordinate() === 0 && await restored())
    const edited = await drag(point, 36, 0, check)
    assert.equal(bezier(edited).topLeft[index], .18)
    assert.equal(bezier(edited).topLeft[1 - index], 0)
    await waitFor('released Bézier ' + axis + ' matches preview', async () => {
      const sample = await pixels()
      return sample && diff(held, sample) < .001
    })
    await undo(doc => !params(doc, 'gpu-bezier-warp'))
    await waitFor('undo Bézier coordinate ' + axis, async () => await coordinate() === 0 && await restored())
  }

  await click('warp-tab-mesh-warp')
  await scrub('mesh-warp-rows', 'gpu-mesh-warp', 'rows')
  await scrub('mesh-warp-cols', 'gpu-mesh-warp', 'cols')
  await shot('mesh')

  await click('warp-tab-puppet')
  const [first] = pins(await drag(await canvas(.3, .3), 10, 4))
  const [, second] = pins(await drag(await canvas(.6, .6), 8, 8))
  await click('puppet-delete-' + first.id)
  await waitFor('first pin removed', async () => pins((await read()).doc).length === 1)
  await click('vfx-toggle-warp-btn')
  await waitFor('warp closed', async () => !await pinVisible())
  await click('vfx-toggle-warp-btn')
  await waitFor('remaining pin restored', pinVisible)
  const reopened = pins(await drag(await canvas(.7, .3), 12, 8))
  assert.equal(reopened.length, 2)
  assert.deepEqual(reopened[0], second)
  assert.notEqual(reopened[1].id, second.id, 'Reopening duplicated a surviving pin id')
  await click('puppet-delete-' + reopened[1].id)
  await waitFor('only the added pin removed', async () => pins((await read()).doc).length === 1)
  assert.deepEqual(pins((await read()).doc), [second])
}
