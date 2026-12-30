import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { waitFor } from './e2e-smoke.mjs'
import { getLiveSessionProject } from './e2e-parity-helpers.mjs'

// In the isolated example workspace, show the clip at half size over a red background.
// This distinguishes a live edit of the nested clip from accidentally showing its local view.
function seed(workspaceDir, projectId) {
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const doc = JSON.parse(fs.readFileSync(file, 'utf8'))
  const cut = doc.timeline.compositions.find(c => c.id === 'cut')
  const video = cut.items.find(item => item.id === 'cut-v0')
  const { width, height, fps } = doc.metadata
  const { durationInFrames } = video
  const track = cut.tracks.find(track => track.id === video.trackId)
  delete video.stabilization
  video.effects = [{
    id: 'light', enabled: true,
    effect: { type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: 0 } },
  }]
  doc.metadata.backgroundColor = '#db1724'
  doc.timeline = {
    tracks: [{ ...track, id: 'main', order: 0 }],
    items: [{
      id: 'instance', type: 'composition', compositionId: 'cut', trackId: 'main',
      label: 'Nested clip', from: 0, durationInFrames, compositionWidth: width, compositionHeight: height,
      transform: { x: 0, y: 0, width: width / 2, height: height / 2, rotation: 0, opacity: 1 },
    }],
    compositions: [{
      id: 'cut', name: 'Cut', editorKind: 'sequence', fps, width, height, durationInFrames,
      tracks: [{ ...track, order: 0 }], items: [video], transitions: [], keyframes: [],
    }],
    transitions: [], keyframes: [],
  }
  doc.duration = durationInFrames / fps
  fs.writeFileSync(file, JSON.stringify(doc))
}

const sample = cdp => cdp.evalValue(`(async () => {
  const points = Array.from({ length: 48 }, (_, i) => [.3 + (i % 8) * .055, .3 + Math.floor(i / 8) * .08])
  const pixels = await window.__m3Sample?.([[.1, .1], ...points])
  return pixels?.values
})()`)
const inMain = frame => frame && frame[0][0] > .7 && frame[0][1] < .25 && frame[0][2] < .25
const diff = (a, b) => a.slice(1).flat().reduce((s, v, i) =>
  s + Math.abs(v - b[Math.floor(i / 3) + 1][i % 3]), 0) / ((a.length - 1) * 3)

async function slider(cdp, effect) {
  const tab = effect ? 'effects' : 'transform'
  await cdp.clickSelector('[data-testid=clip-tab-' + tab + ']')
  return waitFor('editable ' + tab + ' value', () => cdp.evalValue(`(() => {
    const panel = document.querySelector('[data-testid=properties-clip-panel-host] [role=tabpanel][data-state=active]')
    const control = ${effect ? `panel?.querySelector('[role=slider][aria-valuemin="-1"][aria-valuemax="1"]')`
      : `[...(panel?.querySelectorAll('span') ?? [])].find(s => s.textContent === 'Opacità')?.parentElement.querySelector('[role=slider]')`}
    if (!control) return null
    control.scrollIntoView({ block: 'center', behavior: 'instant' })
    const rect = control.getBoundingClientRect()
    const x = rect.right - 12, y = rect.top + rect.height / 2
    return control.contains(document.elementFromPoint(x, y)) ? { x, y, width: rect.width } : null
  })()`))
}

export async function run({ cdp, workspaceDir, projectId, open, shot }) {
  seed(workspaceDir, projectId)
  await open()
  const main = await waitFor('main clip', async () => {
    const f = await sample(cdp)
    return inMain(f) && f
  })
  await cdp.evalValue("window.__m3EnterComposition('cut', 'Cut')")
  await waitFor('local view', async () => {
    const f = await sample(cdp)
    return f && !inMain(f)
  })
  await cdp.evalValue("window.__m3Select(['cut-v0'])")
  await cdp.clickSelector('[data-testid=pin-main-preview]')
  const matching = (name, ref) => waitFor(name, async () => {
    const f = await sample(cdp)
    return inMain(f) && diff(f, ref) < .02
  })
  await matching('pinned root frame', main)
  for (const effect of [true, false]) {
    const name = effect ? 'brightness' : 'opacity'
    const { x, y, width } = await slider(cdp, effect)
    const value = async () => {
      const { doc } = await getLiveSessionProject(cdp)
      const clip = doc.timeline.compositions.find(c => c.id === 'cut').items[0]
      return effect ? clip.effects[0].effect.params.amount : clip.transform.opacity
    }
    const before = await value()
    const mouse = (type, x) => cdp.send('Input.dispatchMouseEvent', {
      type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
    })
    await mouse('mousePressed', x)
    const target = x - width * .45
    let held
    try {
      await mouse('mouseMoved', target)
      held = await waitFor('pinned ' + name + ' changes before release', async () => {
        const f = await sample(cdp)
        return inMain(f) && diff(f, main) > .05 && f
      }, 5000)
      assert.equal(await value(), before, 'a drag must leave the committed clip unchanged')
      await shot('held-' + name)
    } finally {
      await mouse('mouseReleased', target)
    }
    await waitFor('committed ' + name, async () => await value() < before)
    await matching('committed frame matches held ' + name, held)
    await cdp.clickSelector('[data-testid=timeline-undo-btn]')
    await waitFor('restored ' + name, async () => await value() === before)
    await matching('undo restores the pinned frame', main)
    console.log('pinned', name, { heldDifference: diff(held, main) })
  }
  await cdp.clickSelector('[data-testid=final-preview-indicator]')
  await waitFor('back to local view', async () => {
    const f = await sample(cdp)
    return f && !inMain(f)
  })
}
