import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { sleep, waitFor } from './e2e-smoke.mjs'
import { clickTestId, dispatchOrThrow, getLiveSessionProject, sampleDirectPreview } from './e2e-parity-helpers.mjs'

const grid = Array.from({ length: 32 * 18 }, (_, i) => [(i % 32 + .5) / 32, (Math.floor(i / 32) + .5) / 18])
const delta = (a, b) => a.reduce((sum, p, i) =>
  sum + Math.abs(p[0] - b[i][0]) + Math.abs(p[1] - b[i][1]) + Math.abs(p[2] - b[i][2]), 0) / (3 * a.length)

export async function run({ cdp, workspaceDir, projectId, open, size, shot }) {
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const project = JSON.parse(fs.readFileSync(file, 'utf8'))
  const cut = project.timeline.compositions.find(c => c.id === 'cut')
  const clip = cut.items.find(item => item.id === 'cut-v0')
  const track = cut.tracks.find(track => track.id === clip.trackId)
  delete clip.stabilization
  clip.effects = []
  project.timeline = { tracks: [{ ...track, order: 0 }], items: [clip], compositions: [], transitions: [], keyframes: [] }
  project.duration = clip.durationInFrames / project.metadata.fps
  fs.writeFileSync(file, JSON.stringify(project))
  await size(1600, 1050)
  await open()
  await cdp.evalValue("window.__m3Seek(0); window.__m3Select(['cut-v0'])")
  await clickTestId(cdp, 'workspace-tab-color')
  const read = () => getLiveSessionProject(cdp)
  const frame = () => sampleDirectPreview(cdp, grid)
  const value = () => cdp.evalValue('Number(document.querySelector("input[name=dock-lift]")?.value)')
  const at = name => waitFor('accessible ' + name, () => cdp.evalValue(`(() => {
    let n = document.querySelector('input[name=${name === 'disc' ? 'dock-lift' : name}]')
    if ('${name}' === 'disc') {
      while (n && !n.querySelector('button.cursor-crosshair')) n = n.parentElement
      n = n?.querySelector('button.cursor-crosshair')
    }
    if (!n || n.disabled) return null
    n.scrollIntoView({block:'nearest',behavior:'instant'})
    const r = n.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2
    return n.contains(document.elementFromPoint(x,y)) ? { x, y } : null
  })()`), 4500)
  await at('dock-lift')
  await sleep(900)
  // The Color workspace reopens the monitor at a different resolution.
  const original = await waitFor('first color frame', async () => {
    const sample = await frame()
    return sample?.length === grid.length && sample.some(p => p[0] > .2) && sample
  }, 8000)
  const before = await read()
  for (const [name, dx, modifiers, mode, expected] of [
    ['dock-lift', 8, 8, 'escape', .8],
    ['dock-lift', 30, 1, 'escape', .03],
    ['disc', 26, 0, 'escape'],
    ['dock-lift-thumb', 18, 0, 'cancel'],
    ['dock-lift-thumb', 22, 0, 'escape'],
    ['dock-lift', 25, 0, 'commit', .25],
  ]) {
    const { x, y } = await at(name)
    const send = (type, move) => cdp.send('Input.dispatchMouseEvent', {
      type, x: x + move, y, modifiers, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
    })
    await cdp.evalValue("window.addEventListener('pointerdown', e => { window.__wheelPointer = e.pointerId }, {capture:true,once:true})")
    await send('mousePressed', 0)
    await send('mouseMoved', dx)
    if (name !== 'disc') await waitFor('lift changes while held ' + name, async () =>
      expected == null ? await value() > 0 : await value() === expected, 4000)
    let change = 0
    await waitFor('live grade ' + name, async () => {
      const sample = await frame()
      if (!sample) return false
      change = delta(sample, original)
      return change > .001
    }, 4000).finally(() => console.log('grade', name, mode, change))
    assert.equal((await read()).revision, before.revision)
    if (mode === 'cancel') await cdp.evalValue(`document.querySelector('input[name=${name}]').dispatchEvent(
      new PointerEvent('pointercancel', {pointerId: window.__wheelPointer, bubbles:true}))`)
    if (mode === 'escape') await cdp.key('Escape', 'Escape', 27)
    await send('mouseReleased', dx)
    if (mode === 'commit') {
      await waitFor('one stored grade', async () => (await read()).revision === before.revision + 1)
      const grade = (await read()).doc.timeline.items.find(item => item.id === clip.id).effects
        .find(e => e.effect.gpuEffectType === 'gpu-color-wheels')
      assert.equal(grade.effect.params.lift, expected)
      await shot('lift')
      assert.equal(grade.effect.params.shadowsAmount ?? 0, 0, 'cancelled wheel leaked into a later edit')
      await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: process.platform === 'darwin' ? 4 : 2 })
    } else assert.equal((await read()).revision, before.revision)
    await waitFor('original grade', async () => {
      const current = await frame()
      return current && await value() === 0 && delta(current, original) < .0001
    }, 5000)
  }

  // The sidebar and the color dock share the same live overlay. Cancelling there
  // must not mask another keyframe when the playhead moves.
  await clickTestId(cdp, 'workspace-tab-edit')
  await cdp.evalValue("window.__m3Select(['cut-v0'])")
  const wheel = {id:'wheels',enabled:true,effect:{type:'gpu-effect',gpuEffectType:'gpu-color-wheels',params:{lift:0}}}
  await dispatchOrThrow(cdp, {op:'patchItems', patches_json:JSON.stringify([{id:clip.id,effects:[wheel]}])})
  for (const [frame, value] of [[0,0],[12,.25]]) {
    await dispatchOrThrow(cdp, {op:'setKeyframe', item_id:clip.id, property:'effect:gpu-color-wheels:wheels:lift', frame, value, easing:'linear'})
  }
  await clickTestId(cdp, 'clip-tab-effects')
  const expand = '[data-testid=wheels-sidebar] button[aria-expanded=false]'
  await waitFor('sidebar wheels', () => cdp.evalValue(`!!document.querySelector('${expand}')`))
  await cdp.clickSelector(expand)
  const field = '[data-testid=wheels-param-lift]'
  const shown = () => cdp.evalValue(`Number(document.querySelector('${field}')?.getAttribute('aria-valuenow'))`)
  const {x,y} = await waitFor('sidebar lift', () => cdp.evalValue(`(() => {
    const n = document.querySelector('${field}')
    if (!n) return null
    n.scrollIntoView({block:'center',behavior:'instant'})
    const r = n.getBoundingClientRect()
    return { x:r.x + r.width / 2, y:r.y + r.height / 2 }
  })()`), 4500)
  const revision = (await read()).revision
  const mouse = (type, dx) => cdp.send('Input.dispatchMouseEvent', {
    type,x:x+dx,y,button:'left',buttons:type === 'mouseReleased' ? 0 : 1,clickCount:1,
  })
  await mouse('mousePressed',0)
  await mouse('mouseMoved',18)
  await waitFor('sidebar lift preview',async () => await shown() > 0,3500)
  await cdp.key('Escape','Escape',27)
  await mouse('mouseReleased',18)
  await waitFor('sidebar lift restored',async () => await shown() === 0,3500)
  await cdp.evalValue('window.__m3Seek(12)')
  await waitFor('sidebar shows next key after cancellation',async () => Math.abs(await shown() - .25) < .001,3500)
  assert.equal((await read()).revision,revision)
}
