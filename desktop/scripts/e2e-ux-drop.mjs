import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import path from 'node:path'
import { writeStereoToneWav } from './e2e-cdp-utils.mjs'
import { waitFor } from './e2e-smoke.mjs'

export async function run({ cdp, root, workspaceDir, fixture, shot }) {
  const project = () => cdp.evalValue('window.editorHost.session.projectJson().then(JSON.parse)')
  const until = (label, expr) => waitFor(label, () => cdp.evalValue(expr))

  async function click(selector, text = '') {
    const { x, y } = await until(selector + ' ' + text, `(() => {
      const el = [...document.querySelectorAll(${JSON.stringify(selector)})].find(
        node => node.textContent.includes(${JSON.stringify(text)}) && node.getClientRects().length)
      if (!el || el.disabled) return null
      el.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
      const r = el.getBoundingClientRect()
      const x = r.left + r.width / 2, y = r.top + r.height / 2
      return el.contains(document.elementFromPoint(x, y)) && { x, y }
    })()`)
    await cdp.click(x, y)
  }

  async function create(name) {
    await click('button', 'Nuovo progetto')
    await click('#name')
    await cdp.send('Input.insertText', { text: name })
    await click('form button[aria-pressed]', 'YouTube 1080p')
    await click('#fps')
    await click('[role="option"]', '60 fps')
    await until('60 fps selected', `!document.querySelector('[role="listbox"]') &&
      document.querySelector('#fps')?.textContent.trim() === '60 fps'`)
    await click('form button[type="submit"]')
    await until('empty 60 fps editor', `document.querySelector('[data-testid="toolbar-project-specs"]')
      ?.dataset.tooltip.includes('1920x1080 | 60fps') && !!document.querySelector('[data-timeline-drop-target]')`)
    const doc = await waitFor(name + ' engine session', project)
    assert.equal(doc.metadata.fps, 60)
    assert.equal(doc.timeline.items.length, 0)
    return doc
  }

  async function drop(files, zone, atSecond = 1) {
    const target = '[data-timeline-drop-target]' + (zone ? ':not([data-track-id])' : '[data-track-id]')
    const { x, y, trackId } = await until('visible ' + target, `(() => {
      const el = document.querySelector('[data-track-section-scroll="video"] ${target}')
      if (!el) return null
      const section = el.closest('[data-track-section-scroll]')
      section.scrollTop += el.getBoundingClientRect().top - section.getBoundingClientRect().top
      const timeline = el.closest('.timeline-container')
      const layer = section.querySelector('[data-timeline-track-content-layer]')
      if (!layer) return null
      const fraction = parseFloat(getComputedStyle(layer).getPropertyValue('--timeline-percent-per-second')) / 100
      const second = layer.getBoundingClientRect().width * fraction
      const offset = second * ${atSecond}
      timeline.scrollLeft = Math.max(0, offset - timeline.clientWidth / 2)
      const x = timeline.getBoundingClientRect().left - timeline.scrollLeft + offset
      const r = el.getBoundingClientRect()
      const y = r.top + Math.min(r.height / 2, 20)
      return second > 0 && el.contains(document.elementFromPoint(x, y)) && { x, y, trackId: el.dataset.trackId }
    })()`)
    const data = { files, items: [], dragOperationsMask: 1 }
    for (const type of ['dragEnter', 'dragOver', 'drop']) {
      await cdp.send('Input.dispatchDragEvent', { type, x, y, data })
    }
    return trackId
  }

  for (const zone of [false, true]) {
    const name = zone ? 'New track' : 'Existing track'
    const before = await create(name)
    const source = path.join(root, name + '.mp4')
    await fs.copyFile(fixture, source)
    const targetId = await drop([source], zone)
    await click('[role="dialog"] button', 'Solo FPS')
    const doc = await waitFor(name + ' video', async () => {
      const current = await project()
      return current.timeline.items.length && current
    })
    assert.equal(doc.metadata.fps, 30)
    await until('toolbar uses the matched rate', `document.querySelector('[data-testid=toolbar-project-specs]')?.dataset.tooltip.includes('1920x1080 | 30fps | 3s')`)
    assert.equal(doc.metadata.width, 1920)
    assert.equal(doc.metadata.height, 1080)
    assert.equal(doc.timeline.items.length, 1)
    const [item] = doc.timeline.items
    assert.equal(item.type, 'video')
    assert.ok(Math.abs(item.from - 30) <= 1, name + ' dropped at frame ' + item.from)
    assert.equal(item.durationInFrames, 60)
    if (zone) assert.ok(!before.timeline.tracks.some(track => track.id === item.trackId))
    else assert.equal(item.trackId, targetId)
    await shot(zone ? 'drop-new-track' : 'drop-existing-track')

    if (!zone) {
      await click('[data-testid="toolbar-save-btn"]')
      const index = JSON.parse(await fs.readFile(path.join(workspaceDir, 'index.json'), 'utf8'))
      const id = index.projects.find(entry => entry.name === name).id
      await waitFor('saved 30 fps timing', async () => {
        const saved = JSON.parse(await fs.readFile(path.join(workspaceDir, 'projects', id, 'project.json'), 'utf8'))
        const clip = saved.timeline.items.find(clip => clip.id === item.id)
        return saved.metadata.fps === 30 && clip?.from === item.from && clip.durationInFrames === 60
      })
      await click('button[aria-label="Torna ai progetti"]')
    }
  }

  const video = path.resolve(import.meta.dirname, '../../docs/media/demo-highlight.mp4')
  const wav = path.join(root, 'extra.wav')
  writeStereoToneWav(wav, 2)
  await drop([video, wav], false, 4)
  await until('one of two files placed', `[...document.querySelectorAll('[data-sonner-toast]')].some(
    toast => toast.innerText.includes('file rilasciati · 1/2') && toast.innerText.includes('traccia compatibile'))`)
  const placed = await waitFor('linked video and sound', async () => {
    const { items } = (await project()).timeline
    return items.length >= 3 && items
  })
  assert.equal(placed.length, 3)
  const audio = placed.find(item => item.type === 'audio')
  assert.ok(audio && placed.some(item => item.type === 'video' && item.mediaId === audio.mediaId))
  await shot('drop-partial')
}
