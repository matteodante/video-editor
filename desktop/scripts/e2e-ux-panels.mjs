import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { waitFor } from './e2e-smoke.mjs'
import { clickButtonByText, clickTestId, clickTimelineItem, getLiveSessionProject, sampleDirectPreview } from './e2e-parity-helpers.mjs'

// The runner provides a disposable copy of the bundled project for each suite.
function seed(workspaceDir, projectId) {
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'))
  const cut = doc.timeline.compositions.find(c => c.id === 'cut')
  const video = cut.items.find(item => item.id === 'cut-v0')
  const track = cut.tracks.find(track => track.id === video.trackId)
  delete video.stabilization
  video.effects = [{
    id: 'key', enabled: true,
    effect: { type: 'gpu-effect', gpuEffectType: 'gpu-chroma-key', params: {
      edgeChoke: 0, clipBlack: .49, clipWhite: .50, tolerance: 0, screenSoftness: 1, viewMode: 'screenMatte',
    } },
  }]
  const shape = {
    id: 'box', type: 'shape', shapeType: 'rectangle', fillColor: '#ffffff', label: 'Box',
    trackId: video.trackId, from: video.durationInFrames, durationInFrames: 60,
  }
  doc.timeline = {
    tracks: [{ ...track, order: 0 }], items: [video, shape], compositions: [], transitions: [], keyframes: [],
  }
  doc.duration = (shape.from + shape.durationInFrames) / doc.metadata.fps
  fs.writeFileSync(file, JSON.stringify(doc))
}

const test = id => `[data-testid="${id}"]`
const near = (a, b) => Number.isFinite(a) && Math.abs(a - b) < 1e-6
const video = items => items.find(item => item.id === 'cut-v0')
const shape = items => items.find(item => item.id === 'box')

export async function run({ cdp, workspaceDir, projectId, open, shot, size }) {
  seed(workspaceDir, projectId)
  await size(1440, 900)
  await open()
  const click = id => clickTestId(cdp, id)
  const read = () => getLiveSessionProject(cdp)
  const shown = selector => cdp.evalValue(`(() => {
    const field = document.querySelector('${selector}')
    if (!field) return null
    return Number(field.value ?? field.getAttribute('aria-valuenow'))
  })()`)

  // Hit the first digit of a NumberInput or the value span of a SliderInput.
  async function drag(selector, dx, checkHeld) {
    const start = await waitFor('digits ' + selector, () => cdp.evalValue(`(() => {
      const field = document.querySelector('${selector}')
      if (!field || field.disabled) return null
      const input = field instanceof HTMLInputElement
      const target = input ? field : field.querySelector('span')
      if (!target) return null
      target.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' })
      const r = target.getBoundingClientRect()
      const x = Math.round(r.left + (input ? 8 : 4)), y = Math.round(r.top + r.height / 2)
      return target.contains(document.elementFromPoint(x, y)) ? { x, y } : null
    })()`))
    const mouse = (type, delta) => cdp.send('Input.dispatchMouseEvent', {
      type, x: start.x + delta, y: start.y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
    })
    const before = await shown(selector)
    await mouse('mousePressed', 0)
    try {
      await mouse('mouseMoved', dx / 2)
      await mouse('mouseMoved', dx)
      await cdp.evalValue('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))')
      const held = await waitFor('draft ' + selector, async () => {
        const value = await shown(selector)
        return Number.isFinite(value) && (value - before) * dx > 0 && { value }
      })
      await checkHeld?.(held.value, async delta => {
        dx = delta
        await mouse('mouseMoved', dx)
      })
      return held.value
    } finally {
      await mouse('mouseReleased', dx)
    }
  }

  async function edit(selector, dx, stored, scale = 1) {
    const before = await read()
    const original = stored(before.doc.timeline.items)
    await waitFor('stored digits ' + selector, async () => {
      const value = await shown(selector)
      return value !== null && near(value, original * scale)
    })
    const next = await drag(selector, dx, async () => {
      assert.equal((await read()).revision, before.revision, 'No history entries during a drag')
    })
    await waitFor('one committed edit ' + selector, async () => {
      const { revision, doc } = await read()
      return revision === before.revision + 1 && near(stored(doc.timeline.items), next / scale)
    })
    await click('timeline-undo-btn')
    await waitFor('undo ' + selector, async () => {
      const { doc } = await read()
      return near(stored(doc.timeline.items), original) && near(await shown(selector), original * scale)
    })
  }

  await clickTimelineItem(cdp, 'cut-v0')
  await click('clip-tab-effects')
  // Drag White away from Black and then below it in one gesture. The matte
  // should return to its original pixels without storing a redundant edit.
  const white = test('chroma-clip-white-value')
  await waitFor('original white threshold', async () => await shown(white) === 50)
  const initialRevision = (await read()).revision
  const grid = Array.from({ length: 32 * 18 }, (_, i) => [(i % 32 + .5) / 32, (Math.floor(i / 32) + .5) / 18])
  const matte = () => sampleDirectPreview(cdp, grid)
  const initial = await waitFor('screen matte', async () => {
    const frame = await matte()
    return frame?.some(p => p[0] > .8) && frame
  })
  const matteDelta = async () => {
    const frame = await matte()
    return frame?.reduce((sum, p, i) => sum + Math.abs(p[0] - initial[i][0]), 0) / grid.length
  }
  await drag(white, 30, async (value, move) => {
    assert.equal(value, 80)
    await waitFor('white changes the live matte', async () => await matteDelta() > .005, 5000)
    await move(-10)
    await waitFor('clamped drag restores the matte', async () => await matteDelta() < .0001, 5000)
  })
  await waitFor('white returns to the coupled limit', async () => await shown(white) === 50)
  assert.equal((await read()).revision, initialRevision)
  assert(await matteDelta() < .0001)
  await edit(test('chroma-edge-choke-value'), -16, items => video(items).effects[0].effect.params.edgeChoke, 100)
  await click('clip-tab-vfx3d')
  await clickButtonByText(cdp, '^Tracker$', 'Tracking and warp')
  await click('vfx-toggle-camera-tracker-btn')
  const camera = test('camera-tracker-point-size')
  const revision = (await read()).revision
  const pointSize = await drag(test('camera-tracker-point-size-value'), 6, async value => {
    await waitFor('live camera points', async () => await shown(camera) === value)
  })
  assert.equal(await shown(camera), pointSize)
  await click('camera-tracker-close-btn')
  await click('vfx-toggle-warp-btn')
  await click('warp-tab-liquify')
  const brush = {}
  for (const field of ['radius', 'pressure', 'feather']) {
    brush[field] = await drag(test('liquify-' + field), -18)
  }
  await shot('brush')
  await click('warp-tab-puppet')
  await click('warp-tab-liquify')
  for (const [field, value] of Object.entries(brush)) {
    await waitFor('restored brush ' + field, async () => near(await shown(test('liquify-' + field)), value))
  }
  assert.equal((await read()).revision, revision, 'Brush and point display settings are local')
  await click('warp-inspector-close')
  await clickButtonByText(cdp, '^Particelle GPU 3D$', 'Particles')
  await click('particles-enable-switch')
  const particles = items => video(items).metadata?.particleSystem
  await waitFor('enabled particles', async () => particles((await read()).doc.timeline.items))
  await edit(test('particle-birth-rate-value'), -8, items => particles(items).birthRate)
  await edit(test('particle-turbulence-scale-value'), 7, items => particles(items).physics.turbulenceScale)
  await shot('particles')

  await clickTimelineItem(cdp, 'box')
  await click('clip-tab-content')
  await click('add-shape-modifier-trigger')
  await click('add-modifier-repeater')
  const repeater = await waitFor('new repeater', async () => shape((await read()).doc.timeline.items).metadata?.shapeModifiers?.[0])
  await edit(test('repeater-offset-' + repeater.id + '-value'), -8, items => shape(items).metadata.shapeModifiers[0].offset)
  // Start a drag while another field still has a typed draft. The second edit
  // must be based on the new count, including when both fields share a record.
  const copies = test('repeater-copies-' + repeater.id + '-value')
  const offset = test('repeater-offset-' + repeater.id + '-value')
  const entry = async () => shape((await read()).doc.timeline.items).metadata.shapeModifiers[0]
  await cdp.evalValue(`document.querySelector('${copies}').scrollIntoView({block:'center',behavior:'instant'})`)
  await cdp.clickSelector(copies)
  const count = repeater.copies === 9 ? 8 : 9
  await cdp.send('Input.insertText', {text: String(count)})
  const value = await drag(offset, 10)
  await waitFor('typed count survives drag', async () => {
    const current = await entry()
    return current.copies === count && near(current.offset, value)
  }, 4000)
  const rail = test('repeater-offset-' + repeater.id)
  const point = await cdp.evalValue(`(() => {
    const node = document.querySelector('${rail} [role=slider]')
    node.scrollIntoView({block:'center',behavior:'instant'})
    const r = node.getBoundingClientRect()
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
  })()`)
  const pointer = (type, dx) => cdp.send('Input.dispatchMouseEvent', {
    type, x: point.x + dx, y: point.y,
    button:'left', buttons:type === 'mouseReleased' ? 0 : 1, clickCount:1,
  })
  const before = await read()
  for (const cancel of [true, false]) {
    await pointer('mousePressed', 0)
    for (const dx of [6, 12, 19, 26]) await pointer('mouseMoved', dx)
    await waitFor('rail moves digits', async () => await shown(offset) > value, 4000)
    assert.equal((await read()).revision, before.revision)
    if (cancel) {
      await cdp.key('End','End',35)
      assert.equal((await read()).revision, before.revision, 'End cannot commit a second edit during a drag')
      await cdp.key('Escape','Escape',27)
    }
    await pointer('mouseReleased', 26)
    if (cancel) {
      await waitFor('rail cancel resets digits', async () => near(await shown(offset),value), 4000)
      assert.equal((await read()).revision, before.revision)
    }
  }
  await waitFor('rail stored once', async () => (await read()).revision === before.revision + 1, 4000)
  assert((await entry()).offset > value)
  await click('timeline-undo-btn')
  await waitFor('rail undo restores offset', async () => near((await entry()).offset,value), 4000)
  assert.equal((await entry()).copies, count)
  // A press on the track, unlike a thumb drag, emits its first preview on pointerdown.
  await cdp.clickSelector(copies)
  const updated = count + 1
  await cdp.send('Input.insertText', {text: String(updated)})
  const trackPoint = await cdp.evalValue(`(() => {
    const r = document.querySelector('${rail}').getBoundingClientRect()
    return [r.left + r.width * .75, r.top + r.height / 2]
  })()`)
  await cdp.click(...trackPoint)
  await waitFor('track press preserves typed count', async () => {
    const current = await entry()
    return current.copies === updated && current.offset > value
  }, 4000)
  await click('timeline-undo-btn')
  await waitFor('track undo leaves typed count', async () => {
    const current = await entry()
    return current.copies === updated && near(current.offset, value)
  }, 4000)
  // Type into the field, then drag its own track *back* to the value before typing.
  // The freshly typed number is the start of this gesture and must survive Undo.
  const copiesTrack = test('repeater-copies-' + repeater.id)
  await cdp.clickSelector(copies)
  await cdp.send('Input.insertText', {text: '22'})
  const coords = await cdp.evalValue(`(() => {
    const r = document.querySelector('${copiesTrack}').getBoundingClientRect()
    return {start:r.left + r.width / 2, end:r.left + r.width * (${updated} - 1) / 63, y:r.top + r.height / 2}
  })()`)
  const prior = (await read()).revision
  for (const type of ['mousePressed','mouseMoved','mouseReleased']) {
    await cdp.send('Input.dispatchMouseEvent', {
      type, x:type === 'mousePressed' ? coords.start : coords.end, y:coords.y,
      button:'left', buttons:type === 'mouseReleased' ? 0 : 1, clickCount:1,
    })
  }
  await waitFor('track compares with the freshly typed value', async () =>
    (await read()).revision === prior + 2 && (await entry()).copies === updated, 4000)
  await click('timeline-undo-btn')
  await waitFor('undo returns to typed value', async () => (await entry()).copies === 22, 4000)
  await shot('repeater')
}
