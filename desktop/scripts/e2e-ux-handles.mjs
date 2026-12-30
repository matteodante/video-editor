import assert from 'node:assert/strict'
import { waitFor, sleep } from './e2e-smoke.mjs'
import { dispatchOrThrow, getLiveSessionProject, sampleDirectPreview } from './e2e-parity-helpers.mjs'

const grid = Array.from({ length: 64 * 36 }, (_, i) => [(i % 64 + .5) / 64, (Math.floor(i / 64) + .5) / 36])
const delta = (a, b) => a.reduce((sum, p, i) => sum + Math.abs(p[0] - b[i][0]), 0) / a.length

export async function run({ cdp, open, shot, size }) {
  await size(1440, 900)
  await open()
  async function click(selector, label = '') {
    const point = await waitFor(selector + ' ' + label, () => cdp.evalValue(`(() => {
      const node = [...document.querySelectorAll('${selector}')].find(n => n.textContent.includes('${label}') && n.offsetWidth)
      if (!node) return null
      node.scrollIntoView({block:'nearest',behavior:'instant'})
      const r = node.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2
      return node.contains(document.elementFromPoint(x,y)) ? [x,y] : null
    })()`), 4500)
    await cdp.click(...point)
  }
  await click('[data-testid=sidebar-tab-effects]')
  await click('button[draggable=true]', 'Livello di regolazione vuoto')
  const id = await waitFor('selected adjustment', () => cdp.evalValue(
    "document.querySelector('[data-timeline-item][data-selected=true]')?.dataset.itemId"))
  const read = () => getLiveSessionProject(cdp)
  const pixels = () => sampleDirectPreview(cdp, grid)
  const mouse = (type, x, y) => cdp.send('Input.dispatchMouseEvent', {
    type, x, y, button:'left', buttons:type === 'mouseReleased' ? 0 : 1, clickCount:1,
  })
  for (const [type, testId, params] of [
    ['gpu-twirl', 'spatial-effect-point-overlay', { amount: 3, radius: .55 }],
    ['gpu-power-window', 'power-window-overlay', { shape: 'ellipse', sizeX: .36, sizeY: .45, rotation: -180, exposure: 2, feather: .1 }],
  ]) {
    const effect = {id: type, enabled:true, effect:{type:'gpu-effect',gpuEffectType:type,params:{...params, centerX:.5, centerY:.5}}}
    const brightness = { id: 'light', enabled: true, effect: {
      type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: 0 },
    } }
    await dispatchOrThrow(cdp, {op:'patchItems', patches_json:JSON.stringify([{id,effects:[effect, brightness]}])})
    await dispatchOrThrow(cdp, {op:'setKeyframe',item_id:id,property:'effect:gpu-brightness:light:amount',frame:0,value:.16,easing:'linear'})
    await dispatchOrThrow(cdp, {op:'setKeyframe',item_id:id,property:'effect:' + type + ':' + type + ':centerY',frame:0,value:.42,easing:'linear'})
    await dispatchOrThrow(cdp, {op:'setKeyframe',item_id:id,property:'effect:' + type + ':' + type + ':centerX',frame:0,value:.35,easing:'linear'})
    await click('button[aria-pressed=false]', 'Modifica in anteprima')
    const pos = () => cdp.evalValue(`(() => {
      const el = document.querySelector('[data-testid=${testId}]')
      if (!el) return null
      const r = el.getBoundingClientRect(), b = el.querySelector('button').getBoundingClientRect()
      const x = b.left + b.width/2, y = b.top + b.height/2
      return {x,y,u:(x-r.left)/r.width,v:(y-r.top)/r.height,width:r.width}
    })()`)
    const start = await waitFor('effect center', pos)
    await shot(type + '-start')
    console.log(type, start)
    assert(Math.abs(start.u - .35) < .008, 'Handle must follow the animated center, not the stored default')
    const before = await read()
    await cdp.click(start.x + 5,start.y + 2)
    if (type === 'gpu-power-window') await click('[data-testid=power-window-overlay] button:last-child')
    await sleep(180)
    assert.equal((await read()).revision, before.revision, 'Clicking off-center must not move the handle')
    const initial = await pixels()
    const {x,y,width} = start
    const drag = async () => {
      await mouse('mousePressed',x+4,y)
      await mouse('mouseMoved',x+4+width*.2,y)
      return waitFor('changed pixels while held', async () => {
        const sample = await pixels()
        return sample && delta(sample, initial) > .003 ? sample : null
      })
    }
    await drag()
    await cdp.key('Escape','Escape',27)
    await mouse('mouseReleased',x+4+width*.2,y)
    await waitFor('cancelled preview', async () => !(await pos()) && delta(await pixels(),initial)<.001)
    assert.equal((await read()).revision, before.revision)
    await click('button[aria-pressed=false]', 'Modifica in anteprima')
    await waitFor('reopen handles', pos)
    const held = await drag()
    await shot(type + '-held')
    await mouse('mouseReleased',x+4+width*.2,y)
    await waitFor('one undo step',async () => (await read()).revision === before.revision + 1)
    await sleep(220)
    const after = await pos()
    assert(Math.abs(after.u - .55) < .007, JSON.stringify(after))
    assert(Math.abs(after.v - .42) < .007, 'Horizontal drag changed the animated Y position')
    assert(delta(held,await pixels()) < .001, 'Image jumped on release')
    await click('[data-testid=timeline-undo-btn]')
    await waitFor('undo image',async () => delta(await pixels(),initial)<.001)
    if (type === 'gpu-power-window') {
      await cdp.evalValue('window.__m3Select([])')
      await waitFor('deselection clears handles', async () => !(await pos()))
    } else if (await pos()) await cdp.key('Escape','Escape',27)
  }
}
