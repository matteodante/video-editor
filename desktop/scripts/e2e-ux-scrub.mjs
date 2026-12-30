import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { sleep, waitFor } from './e2e-smoke.mjs'
import { clickTestId, clickTimelineItem, expandMotionLayer, getLiveSessionProject, sampleDirectPreview } from './e2e-parity-helpers.mjs'

const grid = Array.from({ length: 64 * 36 }, (_, i) =>
  [((i % 64) + 0.5) / 64, (Math.floor(i / 64) + 0.5) / 36])
const delta = (a, b) => a.reduce((sum, p, i) => sum + Math.abs(p[0] - b[i][0]), 0) / a.length
const test = (id) => `[data-testid="${id}"]`

export async function run({ cdp, open, size, shot, workspaceDir, projectId }) {
  const snapshot = () => getLiveSessionProject(cdp)
  const frame = () => sampleDirectPreview(cdp, grid)
  const press = (key, code) => cdp.key(key, key, code)
  const click = (id) => clickTestId(cdp, id)
  const point = (selector, label = '', fraction = 0.5) => waitFor('reachable ' + selector, () => cdp.evalValue(`(() => {
    const el = [...document.querySelectorAll('${selector}')].find(n => n.textContent.includes('${label}') && !n.disabled && n.offsetWidth)
    if (!el) return null
    el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' })
    const r = el.getBoundingClientRect()
    const x = Math.round(r.x + r.width * ${fraction}), y = Math.round(r.y + r.height / 2)
    if (!el.contains(document.elementFromPoint(x, y))) return null
    return { x, y, value: Number(el.value ?? el.getAttribute('aria-valuenow')), cursor: getComputedStyle(el).cursor }
  })()`), 6000)

  const x = test('layout-position-x')
  const file = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const project = JSON.parse(fs.readFileSync(file, 'utf8'))
  const source = project.timeline.items.find(item => item.id === 'film-19')
  source.transcriptCaptions = {
    type: 'transcript', mediaId: source.mediaId, enabled: true, updatedAt: 1,
    cues: [{ id: 'test', startSeconds: 0, endSeconds: 3, text: 'Caption preview' }],
    style: { fontSize: 64, color: '#ffffff', transform: { x: 0, y: 200, width: 1300, height: 240, opacity: 1, rotation: 0 } },
  }
  fs.writeFileSync(file, JSON.stringify(project))
  await size(1600, 960)
  await open()
  await clickTimelineItem(cdp, source.id)
  await click('clip-tab-content')
  const vertical = '[data-testid=properties-clip-panel-host] [role=slider][aria-valuemin="-540"]'
  await point(vertical)
  await sleep(350)
  await shot('caption-before')
  let subject = ({ doc }) => doc.timeline.items.find(item => item.id === source.id)
  await drag(vertical, -24, { pixels: true, cancel: true })
  await drag(vertical, -24, { pixels: true, read: item => item.transcriptCaptions.style.transform.y })
  const withCaption = await frame()
  await cdp.clickSelector('#virtual-transcript-captions-visible')
  await waitFor('hidden captions leave the preview', async () =>
    !subject(await snapshot()).transcriptCaptions.enabled && delta(await frame(), withCaption) > 0.001)
  await click('timeline-undo-btn')
  await waitFor('undo restores the visible caption', async () =>
    subject(await snapshot()).transcriptCaptions.enabled && delta(await frame(), withCaption) < 0.0001)
  assert.equal((await snapshot()).doc.timeline.items.some(item => item.id.startsWith('virtual-transcript-')), false)
  await cdp.evalValue('window.__m3Select([])')
  await click('sidebar-tab-text')
  const add = await point('button[draggable=true]', 'Aggiungi testo')
  await cdp.click(add.x, add.y)
  const id = await waitFor('new title selected', () => cdp.evalValue(
    "document.querySelector('[data-timeline-item][data-selected=true]')?.dataset.itemId"))
  subject = ({ doc }) => doc.timeline.items.find(item => item.id === id)
  await waitFor('title and inspector', async () => subject(await snapshot())?.type === 'text' &&
    cdp.evalValue('document.activeElement?.tagName === "TEXTAREA"'))
  await click('clip-tab-transform')
  const rotation = test('layout-rotation')
  await point(x)
  await sleep(250)

  async function drag(selector, dx, {
    modifiers = 0, cancel = false, pixels = false, fraction, expected, read, undo = true,
  } = {}) {
    const start = await point(selector, '', fraction)
    assert.equal(start.cursor, 'ew-resize', selector)
    const before = await snapshot()
    const initial = pixels ? await frame() : null
    const mouse = (type, offset) => cdp.send('Input.dispatchMouseEvent', {
      type, x: start.x + offset, y: start.y, modifiers, button: 'left',
      buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1,
    })
    await mouse('mousePressed', 0)
    for (let i = 1; i <= 5; i++) await mouse('mouseMoved', Math.round(dx * i / 5))
    const held = await waitFor('value follows drag ' + selector, async () => {
      const current = (await point(selector, '', fraction)).value
      return (expected != null ? current === expected : current !== start.value) ? { current } : null
    }, 3500)
    // Several earlier preview commands can still be in flight after the field has
    // displayed the final number. Compare the settled frame at the held pointer.
    let previous
    const live = pixels && await waitFor('stable preview while held ' + selector, async () => {
      const current = await frame()
      if (!current || delta(current, initial) < 0.001) return null
      const stable = previous && delta(current, previous) < 0.0001
      previous = current
      return stable ? current : null
    }, 5000)
    assert.equal((await snapshot()).revision, before.revision, 'history must wait until release')
    if (pixels) await shot((cancel ? 'cancel-' : 'drag-') + (selector === x ? 'position' : selector === vertical ? 'caption' : 'rotation'))
    if (cancel) await press('Escape', 27)
    await mouse('mouseReleased', dx)
    if (cancel) {
      await waitFor('restored value', async () => (await point(selector)).value === start.value)
      if (pixels) await waitFor('cancelled preview', async () => delta(await frame(), initial) < 0.0001)
      assert.equal((await snapshot()).revision, before.revision)
    } else {
      await waitFor('one stored edit ' + selector, async () => (await snapshot()).revision === before.revision + 1)
      await sleep(160)
      const after = await snapshot()
      if (read) assert.equal(read(subject(after)), held.current)
      if (pixels) await waitFor('release matches last preview ' + selector, async () => delta(await frame(), live) < 0.0001, 3000)
      if (undo) {
        await click('timeline-undo-btn')
        await waitFor('one undo restores item', async () => {
          const restored = await snapshot()
          return restored.revision === before.revision + 2 && JSON.stringify(subject(restored)) === JSON.stringify(subject(before))
        })
        if (pixels) await waitFor('undo restores preview', async () => delta(await frame(), initial) < 0.0001)
      }
    }
    console.log('scrub', selector, { start: start.value, held: held.current, cancel, modifiers })
  }

  const start = await point(x)
  await drag(x, 100, { cancel: true, pixels: true, expected: start.value + 100 })
  await drag(x, 20, { modifiers: 8, pixels: true, expected: start.value + 200, read: item => item.transform.x })
  await drag(x, 40, { modifiers: 1, expected: start.value + 4, cancel: true })
  const field = await point(x)
  await cdp.click(field.x, field.y)
  await waitFor('click selects digits', () => cdp.evalValue(`document.activeElement.matches('${x}') &&
    document.activeElement.selectionStart === 0 && document.activeElement.selectionEnd === document.activeElement.value.length`))
  await cdp.send('Input.insertText', { text: '12*3' })
  await press('Enter', 13)
  await waitFor('typed expression stored', async () => subject(await snapshot()).transform.x === 36)
  await click('timeline-undo-btn')
  await waitFor('typed undo', async () => (await point(x)).value === start.value)
  await drag(rotation, -30, { cancel: true, pixels: true, fraction: 0.92 })
  await drag(rotation, 24, { pixels: true, fraction: 0.2, read: item => item.transform.rotation })

  await click('workspace-tab-motion')
  const layer = 'cut-bottom-1'
  subject = ({ doc }) => doc.timeline.compositions.find(c => c.id === 'cut-bottom').items.find(i => i.id === layer)
  const timing = test('motion-timing-cell-' + layer) + ' label:last-child input'
  await point(timing)
  await drag(timing, -12, { cancel: true })
  await drag(timing, -12, { read: item => item.from + item.durationInFrames, undo: false })
  await expandMotionLayer(cdp, layer)
  const lane = test('motion-dopesheet-shell-' + layer) + ' input[data-dopesheet-property="opacity"]'
  const opacity = (await point(lane)).value
  await drag(lane, -5, { modifiers: 8, expected: 0.5, cancel: true })
  await drag(lane, -20, { modifiers: 1, expected: Number((opacity - 0.02).toFixed(3)), undo: false })
  await shot('motion-values')
}
