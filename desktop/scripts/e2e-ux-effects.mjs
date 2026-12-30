import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { waitFor } from './e2e-smoke.mjs'
import { getLiveSessionProject, sampleDirectPreview } from './e2e-parity-helpers.mjs'

const searchField = '[data-testid=effects-search-input]'
const locales = [
  ['en', 'English', 'Gaussian Blur'],
  ['es', 'Español', 'Desenfoque gaussiano'],
  ['fr', 'Français', 'Flou gaussien'],
  ['de', 'Deutsch', 'Gaußscher Weichzeichner'],
  ['pt-BR', 'Português', 'Desfoque gaussiano'],
  ['tr', 'Türkçe', 'Gauss bulanıklığı'],
  ['ja', '日本語', 'ガウスブラー'],
  ['ko', '한국어', '가우시안 흐림'],
  ['zh-Hans', '简体中文', '高斯模糊'],
  ['it', 'Italiano', 'Sfocatura gaussiana'],
]

async function click(cdp, selector, label = '') {
  const point = await waitFor('clickable ' + selector + ' ' + label, () => cdp.evalValue(`(() => {
    const element = [...document.querySelectorAll(${JSON.stringify(selector)})].find(node =>
      !node.disabled && node.textContent.trim().includes(${JSON.stringify(label)}) && node.getClientRects().length)
    if (!element) return null
    element.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
    const r = element.getBoundingClientRect()
    const x = r.left + r.width / 2, y = r.top + r.height / 2
    return element.contains(document.elementFromPoint(x, y)) ? { x, y } : null
  })()`))
  await cdp.click(point.x, point.y)
}

async function search(cdp, text, expected, field = searchField) {
  await click(cdp, field)
  if (await cdp.evalValue('!!document.activeElement.value')) {
    await click(cdp, '[data-testid=effects-search-clear]')
  }
  await cdp.send('Input.insertText', { text })
  await waitFor(text + ' → ' + expected, () => cdp.evalValue(`(() => {
    const input = document.querySelector(${JSON.stringify(field)})
    if (input?.value !== ${JSON.stringify(text)}) return false
    const list = input.closest('[role=dialog]') ?? input.parentElement.parentElement
    const labels = [...list.querySelectorAll('button')].filter(node => node.getClientRects().length)
      .map(node => node.textContent.trim())
    const unwanted = ${JSON.stringify(expected === 'Twixtor' ? 'RSMB' : 'Twixtor')}
    return labels.some(label => label.includes(${JSON.stringify(expected)})) &&
      !labels.some(label => label.includes(unwanted))
  })()`))
}

async function checkLanguages(cdp) {
  let previous = 'IT'
  for (const [lang, name, gaussian] of locales) {
    await click(cdp, 'button[aria-haspopup=menu]', previous)
    await click(cdp, '[role=menuitem]', name)
    await waitFor(name, () => cdp.evalValue(`
      document.documentElement.lang === '${lang}' && !document.querySelector('[role=menu]')`))
    previous = lang.slice(0, 2).toUpperCase()
    const hint = await cdp.evalValue(`document.querySelector('${searchField}').placeholder`)
    const hints = hint.split('(')[1].split('...')[0].split(', ')
    assert.equal(hints.length, 3, hint)
    await search(cdp, hints[0], 'Twixtor')
    await search(cdp, hints[1], 'RSMB')
    await search(cdp, hints[2], gaussian)
  }
  for (const [text, label] of [
    ['flusso ottico', 'Twixtor'], ['rallentatore', 'Twixtor'], ['motion blur', 'RSMB'],
    ['luminosità', 'Luminosità'], ['luminosita', 'Luminosità'], ['brightness', 'Luminosità'],
    ['blur', 'Sfocatura gaussiana'], ['cold', 'Freddo'], ['warm', 'Caldo'],
    ['bilanciamento del bianco', 'Temperatura'],
  ]) await search(cdp, text, label)
  await click(cdp, '[data-testid=effects-search-clear]')
}

async function posters(cdp) {
  const sample = readFileSync(new URL(
    '../packages/editor-ui/src/features/effects/components/effect-thumbnail/sample.svg', import.meta.url,
  )).toString('base64')
  return waitFor('cold and warm posters', () => cdp.evalValue(`(async () => {
    const image = new Image()
    image.src = 'data:image/svg+xml;base64,${sample}'
    await image.decode()
    const result = {}
    for (const label of ['Freddo', 'Caldo']) {
      const canvas = [...document.querySelectorAll('button[draggable=true]')]
        .find(node => node.textContent.trim() === label)?.querySelector('canvas')
      if (!canvas) return null
      const { width, height } = canvas
      const base = new OffscreenCanvas(width, height).getContext('2d')
      base.drawImage(image, 0, 0, width, height)
      const ref = base.getImageData(0, 0, width, height).data
      const rendered = canvas.getContext('2d').getImageData(0, 0, width, height).data
      const delta = [0, 0, 0]
      for (let i = 0; i < ref.length; i += 4) {
        for (let c = 0; c < 3; c++) delta[c] += rendered[i+c] - ref[i+c]
      }
      result[label] = delta.map(v => v / (width * height * 255))
      if (Math.abs(result[label][2]) < 0.02) return null
    }
    return result
  })()`))
}

function meanDelta(before, after) {
  return [0, 1, 2].map(c =>
    after.reduce((sum, pixel, i) => sum + pixel[c] - before[i][c], 0) / before.length)
}

function checkTemperature(label, [r, g, b], sign) {
  assert.ok(r * sign > 0.02 && b * sign < -0.02 && Math.abs(g) < 0.01,
    label + ' RGB delta ' + JSON.stringify([r, g, b]))
}

async function checkClip(cdp, type, frame, previousId) {
  const id = await waitFor(type + ' visible at both trim edges', () => cdp.evalValue(`(() => {
    const clip = document.querySelector('[data-timeline-item][data-selected=true]')
    if (!clip || clip.dataset.itemId === ${JSON.stringify(previousId ?? '')}) return null
    const r = clip.getBoundingClientRect()
    const pane = clip.closest('[data-track-section-scroll=video]')?.getBoundingClientRect()
    if (!pane || r.width < 14 || r.height < 6) return null
    const height = Math.min(pane.bottom, r.bottom) - Math.max(pane.top, r.top)
    if (height < Math.min(r.height, pane.height) - 1) return null
    const y = Math.max(pane.top, r.top) + height / 2
    if (![r.left + 5, r.right - 5].every(x => clip.contains(document.elementFromPoint(x, y)))) return null
    return clip.dataset.itemId
  })()`))
  const item = await waitFor('stored ' + type, async () =>
    (await getLiveSessionProject(cdp)).doc.timeline.items.find(item => item.id === id))
  assert.equal(item.type, type)
  assert.equal(item.from, frame)
  assert.equal(await cdp.evalValue('window.__m3Presented.n'), frame)
  return id
}

export async function run({ cdp, open, shot }) {
  await open()
  await click(cdp, '[data-testid=sidebar-tab-effects]')
  await checkLanguages(cdp)
  const thumbnails = await posters(cdp)
  await shot('effects-catalogue')
  const frame = await cdp.evalValue('window.__m3Presented.n')
  const original = await waitFor('ungraded frame', () => sampleDirectPreview(cdp))
  for (const [label, sign] of [['Freddo', -1], ['Caldo', 1]]) {
    checkTemperature(label + ' poster', thumbnails[label], sign)
    await click(cdp, 'button[draggable=true]', label)
    const id = await checkClip(cdp, 'adjustment', frame)
    const delta = await waitFor(label + ' visible on the same frame', async () => {
      const current = await sampleDirectPreview(cdp)
      if (!current) return null
      const change = meanDelta(original, current)
      return Math.abs(change[2]) > 0.02 ? change : null
    })
    checkTemperature(label + ' result', delta, sign)
    console.log(label, { thumbnail: thumbnails[label], result: delta })
    await shot('effects-' + label)
    if (sign < 0) {
      await click(cdp, 'button', 'Aggiungi effetto')
      await search(cdp, 'brightness', 'Luminosità', 'input[placeholder="Cerca effetti"]')
      await cdp.key('Escape', 'Escape', 27)
    }
    await click(cdp, '[data-testid=timeline-undo-btn]')
    await waitFor('undo ' + label, async () => {
      if ((await getLiveSessionProject(cdp)).doc.timeline.items.some(item => item.id === id)) return false
      const current = await sampleDirectPreview(cdp)
      return current && meanDelta(original, current).every(value => Math.abs(value) < 0.01)
    })
  }
  await click(cdp, '[data-testid=sidebar-tab-text]')
  await click(cdp, 'button[draggable=true]', 'Aggiungi testo')
  const title = await checkClip(cdp, 'text', frame)
  await waitFor('new title ready for typing', async () => {
    const field = await cdp.evalValue(`(() => {
      const input = document.querySelector('[data-testid=properties-clip-panel-host] textarea')
      const r = input?.getBoundingClientRect()
      return {
        tab: document.querySelector('[data-testid=clip-tab-content]')?.dataset.state,
        focused: !!input && input === document.activeElement,
        visible: !!r && document.elementFromPoint(r.x + 8, r.y + 8) === input,
        value: input?.value, start: input?.selectionStart, end: input?.selectionEnd,
      }
    })()`)
    assert.deepEqual(field, {
      tab: 'active', focused: true, visible: true, value: 'Il tuo testo qui',
      start: 0, end: 'Il tuo testo qui'.length,
    })
    return true
  }, 8000)
  await shot('effects-title-selection')
  const text = 'Una nuova scena'
  await cdp.send('Input.insertText', { text })
  await waitFor('typed title replaces the default in the session', async () =>
    (await getLiveSessionProject(cdp)).doc.timeline.items.find(item => item.id === title)?.text === text)
  await shot('effects-title-edited')
  await click(cdp, '[data-testid=clip-tab-transform]')
  const inspector = '.panel-bg:has([data-testid=properties-clip-panel-host])'
  await click(cdp, inspector + ' button[aria-label="Espandi a tutta colonna"]')
  await waitFor('expanded inspector retains the chosen tab', () => cdp.evalValue(`(
    !!document.querySelector('${inspector} button[aria-label^="Aggancia all"]') &&
    !!document.querySelector('[data-testid=clip-tab-transform][data-state=active]') &&
    !document.activeElement.matches('textarea')
  )`))
  await click(cdp, inspector + ' button[aria-label="Comprimi il pannello"]')
  await waitFor('inspector collapsed', () => cdp.evalValue(`!document.querySelector('[data-testid=clip-tab-transform]')?.getClientRects().length`))
  await click(cdp, 'button[draggable=true]', 'Aggiungi testo')
  await waitFor('full column reopened for new title', () => cdp.evalValue(`(() => {
    const field = document.activeElement
    return field.matches('textarea') && field.getBoundingClientRect().right <= innerWidth
  })()`))
  const second = await checkClip(cdp, 'text', frame, title)
  await shot('title-auto-open')
  await click(cdp, '[data-testid=sidebar-tab-effects]')
  await click(cdp, 'button[draggable=true]', 'Livello di regolazione vuoto')
  await checkClip(cdp, 'adjustment', frame, second)
  await shot('effects-blank-layer')
}
