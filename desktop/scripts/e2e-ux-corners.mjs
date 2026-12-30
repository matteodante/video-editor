import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { sleep, waitFor } from './e2e-smoke.mjs'
import { clickButtonByText, getLiveSessionProject, sampleDirectPreview } from './e2e-parity-helpers.mjs'

// The runner supplies a disposable example. Stretch keeps the same target on
// both bundled videos, despite their different source aspect ratios.
function seed(workspaceDir, projectId) {
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'))
  assert.deepEqual([doc.metadata.width, doc.metadata.height], [1920, 1080])
  const cut = doc.timeline.compositions.find(c => c.id === 'cut')
  const video = cut.items.find(item => item.id === 'cut-v0')
  const track = cut.tracks.find(track => track.id === video.trackId)
  delete video.stabilization
  delete video.effects
  video.fit = 'stretch'
  video.transform = {
    x: 0, y: 0, width: 960, height: 540, rotation: 0, opacity: 1, flipHorizontal: true,
  }
  video.cornerPin = {
    topLeft: [30, 15], topRight: [0, 0], bottomRight: [-30, -15], bottomLeft: [0, 0],
    referenceWidth: 600, referenceHeight: 300,
  }
  const lanes = Object.entries({ x: 120, width: 1200, height: 600 }).map(([property, value]) => ({
    property, keyframes: [{ id: 'key-' + property, frame: 0, value, easing: 'linear' }],
  }))
  doc.timeline = {
    tracks: [{ ...track, order: 0 }], items: [video], compositions: [], transitions: [],
    keyframes: [{ itemId: video.id, lanes }],
  }
  doc.duration = video.durationInFrames / doc.metadata.fps
  fs.writeFileSync(file, JSON.stringify(doc))
}

const grid = Array.from({ length: 64 * 36 }, (_, i) => [(i % 64 + .5) / 64, (Math.floor(i / 64) + .5) / 36])
const delta = (a, b) => a.reduce((sum, p, i) => sum + Math.abs(p[0] - b[i][0]), 0) / a.length

export async function run({ cdp, workspaceDir, projectId, open, shot, size }) {
  seed(workspaceDir, projectId)
  await size(1440, 900)
  await open()
  await cdp.evalValue("window.__m3Select(['cut-v0'])")
  await cdp.clickSelector('[data-testid=clip-tab-transform]')
  await clickButtonByText(cdp, '^Corner pin$', 'corner pin')
  const read = () => getLiveSessionProject(cdp)
  const pixels = () => sampleDirectPreview(cdp, grid)
  const overlay = () => cdp.evalValue("!!document.querySelector('[data-testid=corner-pin-overlay]')")
  const field = () => cdp.evalValue(`(() => {
    const input = document.querySelector('input[aria-label="TL X"]')
    if (!input || input.value !== '60') return null
    input.scrollIntoView({block:'center', behavior:'instant'})
    const r = input.getBoundingClientRect()
    const x = Math.round(r.x + 8), y = Math.round(r.y + r.height / 2)
    return document.elementFromPoint(x,y) === input && {x,y}
  })()`)
  await waitFor('evaluated TL X', field)
  const initial = await pixels()
  const matching = (label, ref) => waitFor(label, async () => {
    const current = await pixels()
    return current && delta(current, ref) < .001
  })
  const mouse = (type, x, y) => cdp.send('Input.dispatchMouseEvent', {
    type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
  })

  async function check(mode, interrupt) {
    const before = await read()
    const start = mode === 'field' ? await waitFor('field ready', field)
      : await waitFor('reflected TL handle', () => cdp.evalValue(`(() => {
          const canvas = document.querySelector('[data-testid=corner-pin-overlay]')
          if (!canvas) return null
          const r = document.querySelector('[data-engine-preview] canvas').getBoundingClientRect()
          // World center (1080,540), half size (600,300), reflected offset (-60,+30).
          const x = r.x + r.width * 1620 / 1920 + 4, y = r.y + r.height * 270 / 1080
          if (document.elementFromPoint(x,y) !== canvas) return null
          canvas.addEventListener('gotpointercapture', e => canvas.dataset.pointer = e.pointerId, {once:true})
          return {x,y,scale:r.width / 1920}
        })()`))
    const { x, y } = start
    const end = mode === 'field' ? x + 96 : x - start.scale * 180
    await mouse('mousePressed', x, y)
    let held
    try {
      await mouse('mouseMoved', end, y)
      held = await waitFor(mode + ' pixels before release', async () => {
        const sample = await pixels()
        return sample && delta(sample, initial) > .002 && sample
      }, 5000)
      assert.equal((await read()).revision, before.revision)
      if (!interrupt) await shot(mode + '-held')
      if (interrupt === 'escape') await cdp.key('Escape', 'Escape', 27)
      if (interrupt === 'pointercancel' || interrupt === 'lostcapture') {
        await cdp.evalValue(`(() => {
          const canvas = document.querySelector('[data-testid=corner-pin-overlay]')
          const pointerId = Number(canvas.dataset.pointer)
          if (!canvas.hasPointerCapture(pointerId)) throw Error('missing capture')
          if ('${interrupt}' === 'pointercancel') {
            canvas.dispatchEvent(new PointerEvent('pointercancel', {pointerId, bubbles:true}))
          } else canvas.releasePointerCapture(pointerId)
        })()`)
        await mouse('mouseMoved', end + 1, y)
      }
    } finally {
      await mouse('mouseReleased', end, y)
    }
    if (interrupt) {
      await matching(interrupt + ' restores frame', initial)
      assert.equal((await read()).revision, before.revision)
      assert.equal(await overlay(), mode === 'canvas' && interrupt !== 'escape')
      return
    }

    const pin = await waitFor('one stored edit', async () => {
      const current = await read()
      return current.revision === before.revision + 1 && current.doc.timeline.items[0].cornerPin
    })
    assert.deepEqual([pin.referenceWidth, pin.referenceHeight], [1200, 600])
    assert.deepEqual(pin.bottomRight, [-60, -30])
    assert.equal(pin.topLeft[1], 30)
    assert(Math.abs(pin.topLeft[0] - (mode === 'field' ? 156 : 240)) < 2, JSON.stringify(pin))
    await sleep(200)
    await matching('stored pin matches held frame', held)
    await cdp.clickSelector('[data-testid=timeline-undo-btn]')
    await matching('undo restores the original frame', initial)
    await waitFor('undo restores scaled offsets', field)
  }

  await check('field', 'escape')
  await check('field')
  await cdp.clickSelector('[data-testid=corner-pin-edit]')
  for (const reason of ['pointercancel', 'lostcapture', 'escape']) await check('canvas', reason)
  await cdp.clickSelector('[data-testid=corner-pin-edit]')
  await check('canvas')
}
