import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { waitFor } from './e2e-smoke.mjs'
import { clickTestId, getLiveSessionProject, saveAndWaitRevision } from './e2e-parity-helpers.mjs'

// Use one real clip from the isolated example, with both a spatial curve and a scalar lane.
function seed(file) {
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'))
  const cut = doc.timeline.compositions.find(c => c.id === 'cut')
  const clip = cut.items.find(item => item.id === 'cut-v0')
  const track = cut.tracks.find(track => track.id === clip.trackId)
  delete clip.stabilization
  clip.effects = []
  // Keep the other path point and its tangent outside the clip's move surface.
  clip.transform.width = 280
  clip.transform.height = 160
  const lanes = [
    {property: 'opacity', keyframes: [
      {id: 'fade', frame: 15, value: .65, easing: 'linear'},
      {id: 'end', frame: 55, value: 1, easing: 'linear'},
    ]},
    {property: 'position', keyframes: [
      {id: 'start', frame: 0, value: [-380, 100], easing: 'linear'},
      {id: 'bend', frame: 42, value: [300, -100], easing: 'linear',
        spatial: {inTangent: [-320, -210], outTangent: [320, 210], continuous: true}},
    ]},
  ]
  doc.timeline = {
    tracks: [{...track, order: 0}], items: [clip], compositions: [], transitions: [],
    keyframes: [{itemId: clip.id, lanes, links: [], expressions: []}],
  }
  doc.duration = clip.durationInFrames / doc.metadata.fps
  fs.writeFileSync(file, JSON.stringify(doc))
}

export async function run({ cdp, workspaceDir, projectId, open, size, shot }) {
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  seed(file)
  await size(1600, 1050)
  await open()
  await cdp.evalValue("window.__m3Snap(false); window.__m3Seek(0); window.__m3Select(['cut-v0'])")

  const read = () => getLiveSessionProject(cdp)
  const initial = await read()
  const at = (selector, hit = false) => cdp.evalValue(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)})
    if (!el) return null
    if (${hit}) el.scrollIntoView({block:'nearest', inline:'nearest', behavior:'instant'})
    const r = el.getBoundingClientRect()
    const x = r.x + r.width / 2, y = r.y + r.height / 2
    if (!r.width || (${hit} && !el.contains(document.elementFromPoint(x,y)))) return null
    return {x,y}
  })()`)
  const point = selector => waitFor('reachable ' + selector, () => at(selector, true), 6000)
  const click = async selector => {
    const {x,y} = await point(selector)
    await cdp.click(x,y)
  }
  const mouse = (type, x, y) => cdp.send('Input.dispatchMouseEvent', {
    type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
  })
  async function drag(selector, mode, distance, preview = selector) {
    const before = await read()
    const {x,y} = await point(selector)
    await cdp.evalValue(`window.addEventListener('pointerdown', e => {
      window.__curvePointer = e.pointerId
    }, {once:true, capture:true})`)
    console.log('drag', mode, selector, {x,y})
    await mouse('mousePressed', x, y)
    if (preview !== selector) {
      // Pressing a path point first seeks to its frame. Observe the actual
      // transform on the canvas, independently of the sampled SVG path.
      await waitFor('clip at the chosen keyframe', async () => {
        const center = await at(preview)
        return center && Math.abs(center.x - x) < 1
      }, 5000)
    }
    await mouse('mouseMoved', x + distance, y)
    await waitFor('live preview ' + selector, async () => {
      const current = await at(preview)
      return current && current.x > x + 3
    }, 5000)
    if (mode === 'commit') {
      await mouse('mouseReleased', x + distance, y)
      return
    }
    if (mode === 'escape') {
      await cdp.key('Escape', 'Escape', 27)
    } else {
      assert(await cdp.evalValue(`(() => {
        const node = document.querySelector(${JSON.stringify(selector)})
        const id = window.__curvePointer
        if (!node?.hasPointerCapture(id)) return false
        if (${JSON.stringify(mode)} === 'lost') node.releasePointerCapture(id)
        else node.dispatchEvent(new PointerEvent('pointercancel', {bubbles:true, pointerId:id}))
        return true
      })()`), 'Missing capture on ' + selector)
    }
    // Chromium delivers lostpointercapture before the next pointer event.
    await mouse('mouseMoved', x + distance + 8, y)
    await waitFor(mode + ' restores ' + selector, async () => {
      const current = await at(preview)
      return current && Math.abs(current.x - x) < 1
    }, 5000)
    await mouse('mouseReleased', x + distance + 8, y)
    const after = await read()
    assert.equal(after.revision, before.revision, mode + ' must not commit ' + selector)
    assert.deepEqual(after.doc.timeline.keyframes, before.doc.timeline.keyframes)
  }

  await drag('[data-motion-path-keyframe-id="bend"]', 'escape', 34, '[data-testid=anchor-point-handle]')
  await drag('[data-motion-path-handle="in"]', 'lost', 32)
  await shot('path-restored')

  await click('button[aria-pressed=false][aria-label="Mostra il pannello dei fotogrammi chiave"]')
  await click('[data-testid=dopesheet-fit-btn]')
  const row = '[data-testid=row-keyframe-opacity-fade]'
  await waitFor('fitted timeline and key at frame 15', () => cdp.evalValue(`(() => {
    const clip = document.querySelector('[data-timeline-item][data-item-id="cut-v0"]')?.getBoundingClientRect()
    const key = document.querySelector('${row}')?.getBoundingClientRect()
    return clip?.width > 400 && key && Math.abs(key.x + key.width / 2 - clip.x - clip.width / 4) < 3
  })()`))
  await drag(row, 'escape', 64)
  await drag(row, 'lost', 64)
  await click('button[role=tab][aria-label^="Grafico —"]')
  const marker = '[data-testid=keyframe-timing-strip-marker-fade]'
  for (const mode of ['cancel', 'escape', 'lost']) await drag(marker, mode, 120)
  await shot('timing-restored')

  await drag(marker, 'commit', 120)
  const frame = doc => doc.timeline.keyframes[0].lanes.find(l => l.property === 'opacity').keyframes[0].frame
  const moved = await waitFor('one committed move', async () => {
    const state = await read()
    return state.revision === initial.revision + 1 && frame(state.doc) > 15 && state
  })
  // Save immediately after cancelling a slide. A subsequent committed drag
  // could otherwise close the leaked transaction and hide the regression.
  await drag(marker, 'cancel', 90)
  await saveAndWaitRevision(cdp, file, moved.revision, process.platform === 'darwin' ? 4 : 2)
  assert.equal(frame(JSON.parse(fs.readFileSync(file, 'utf8'))), frame(moved.doc))
  await clickTestId(cdp, 'timeline-undo-btn')
  await waitFor('one undo restores the original keys', async () => frame((await read()).doc) === 15)
  assert.deepEqual((await read()).doc.timeline.keyframes, initial.doc.timeline.keyframes)
}
