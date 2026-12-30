import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { sleep, waitFor } from './e2e-smoke.mjs'

const submit = 'form button[type="submit"]'
const consent = 'form input[type="checkbox"]'
const specs = '[data-testid="toolbar-project-specs"]'
const settings = '[data-testid="export-settings-view"]'
const numbers = '[data-testid="export-preset-numbers"]'

function checkTiming(doc, fps, width, height) {
  assert.equal(doc.metadata.fps, fps)
  assert.equal(doc.metadata.width, width)
  assert.equal(doc.metadata.height, height)
  const frames = Math.max(...doc.timeline.items.map(item => item.from + item.durationInFrames))
  assert.equal(frames, 1560)
  assert.equal(frames / fps, fps === 60 ? 26 : 52)
}

export async function run({ cdp, workspaceDir, projectId, open, shot, savePath, out }) {
  const card = '[data-project-card][data-project-id="' + projectId + '"]'
  const read = id => JSON.parse(fs.readFileSync(path.join(workspaceDir, 'projects', id, 'project.json'), 'utf8'))
  const query = selector => 'document.querySelector(' + JSON.stringify(selector) + ')'
  const until = (label, expr) => waitFor(label, () => cdp.evalValue(expr))
  const value = (selector, property = 'textContent') => cdp.evalValue(query(selector) + '?.' + property)
  const enter = async () => {
    const key = { key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 }
    await cdp.send('Input.dispatchKeyEvent', { ...key, type: 'keyDown', text: '\r' })
    await cdp.send('Input.dispatchKeyEvent', { ...key, type: 'keyUp' })
  }
  const escape = () => cdp.key('Escape', 'Escape', 27)

  async function click(selector, text = '', scroll = true) {
    const point = await waitFor('clickable ' + selector + ' ' + text, () => cdp.evalValue(`(() => {
      const el = [...document.querySelectorAll(${JSON.stringify(selector)})].find(
        node => node.textContent.includes(${JSON.stringify(text)}) && node.getClientRects().length
      )
      if (!el || el.disabled) return null
      if (${scroll}) el.scrollIntoView({block: 'nearest', inline: 'nearest', behavior: 'instant'})
      const r = el.getBoundingClientRect()
      const x = r.left + r.width / 2, y = r.top + r.height / 2
      return el.contains(document.elementFromPoint(x, y)) ? {x, y} : null
    })()`))
    await cdp.click(point.x, point.y)
  }

  async function checkFooter() {
    await until('project form', '!!' + query(submit))
    const rect = await cdp.evalValue(`(() => {
      const r = ${query(submit)}.getBoundingClientRect()
      return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, height: r.height }
    })()`)
    assert.ok(rect.height > 0 && rect.top >= 0 && rect.bottom <= 720 && rect.left >= 0 && rect.right <= 1280,
      'Project actions require scrolling at 1280×720: ' + JSON.stringify(rect))
  }

  async function edit() {
    await click(card + ' button[aria-haspopup="menu"]')
    await click('[role="menuitem"]', 'Modifica impostazioni')
    await until('edit form focused with menu closed', `document.activeElement?.id === 'name' && !document.querySelector('[role="menu"]')`)
    await checkFooter()
  }

  async function setRate(fps) {
    await click('#fps')
    await click('[role="option"]', fps + ' fps')
    await until('selected ' + fps + ' fps', `!document.querySelector('[role="listbox"]') && ${query('#fps')}.textContent.trim() === '${fps} fps'`)
  }

  async function selectSize(label, fps) {
    await click('form button[aria-pressed]', label)
    await until(label + ' selected', `${query('form button[aria-pressed="true"]')}?.textContent.includes(${JSON.stringify(label)})`)
    assert.equal((await value('#fps')).trim(), fps + ' fps', label + ' changed the frame rate')
    await checkFooter()
  }

  async function saveEdit(keyboard = false) {
    if (keyboard) {
      await click('#name')
      await enter()
    } else {
      await click(submit, '', false)
    }
    await until('edit closed and focus restored to card',
      `document.activeElement === ${query(card)} && !document.querySelector('[role="dialog"], [role="menu"]')`)
  }

  async function back() {
    await click('button[aria-label="Torna ai progetti"]')
    await until('dashboard restored', '!!' + query(card))
  }

  async function session() {
    return cdp.evalValue('(async () => JSON.parse(await window.editorHost.session.projectJson()))()')
  }

  async function exportSettings(portrait) {
    const size = portrait ? '1080x1920' : '1920x1080'
    const orientation = portrait ? 'Verticale' : 'Orizzontale'
    await open()
    checkTiming(await session(), 60, portrait ? 1080 : 1920, portrait ? 1920 : 1080)
    await until('editor duration and preview final frame at 60 fps', `
      ${query(specs)}?.dataset.tooltip.includes('${size} | 60fps | 26s') &&
      ${query('[data-testid="program-time-total"]')}?.textContent.trim() === '00:25:59'`)
    await click('[data-testid="toolbar-export-menu"]')
    await click('[role="menuitem"]', 'Esporta video')
    await until('preflight reports 1560 frames in 26 seconds', `
      ${query(settings)}?.innerText.includes('00:26:00') &&
      /1[., ]?560 fotogrammi \\(26[.,]0 s\\)/.test(${query(settings)}.textContent) &&
      !!${query('[data-testid="export-start-button"]:enabled')}`)
    for (const preset of ['Instagram Reel', 'TikTok', 'YouTube Shorts']) {
      await click('[data-testid="export-preset-grid"] button', preset)
      await until(preset + ' active', `${query('[data-testid="export-preset-grid"] button[aria-pressed="true"]')}?.textContent.trim() === '${preset}'`)
      const summary = await value(numbers)
      assert.ok(summary.includes(orientation) && summary.includes(size) && summary.includes('60 fps'), summary)
      assert.ok((await value('#resolution')).replace('×', 'x').includes(size))
      const copy = await value(settings)
      assert.match(copy, /senza ritagliare/)
      assert.equal(copy.includes('Shorts / TikTok / Reels'), !portrait)
      if (!portrait) assert.match(copy, /9:16.*Modifica impostazioni/)
      if (preset === 'Instagram Reel') await shot(portrait ? 'reel-portrait' : 'reel-landscape')
    }
    checkTiming(await session(), 60, portrait ? 1080 : 1920, portrait ? 1920 : 1080)
    await escape()
    await until('export closed', '!' + query(settings))
  }

  const original = read(projectId)
  checkTiming(original, 60, 1920, 1080)
  await edit()
  await selectSize('YouTube 1080p', 60)
  await shot('same-resolution')
  await saveEdit()
  const saved = read(projectId)
  assert.notEqual(saved.updatedAt, original.updatedAt)
  checkTiming(saved, 60, 1920, 1080)
  assert.deepEqual(saved.timeline.items, original.timeline.items)

  await click('button', 'Nuovo progetto')
  await checkFooter()
  await click('#name')
  await cdp.send('Input.insertText', { text: '4K at 60 fps' })
  await setRate(60)
  await selectSize('Dimensione personalizzata', 60)
  await click('#height')
  await checkFooter()
  await selectSize('4K UHD', 60)
  assert.equal(await value(consent), undefined)
  await until('valid new project', '!' + query(submit) + '.disabled')
  await shot('create-4k')
  await click('#name')
  await enter()
  await until('new editor at 4K 60 fps', `${query(specs)}?.dataset.tooltip.includes('3840x2160 | 60fps')`)
  const created = await waitFor('new session', async () => {
    const doc = await session()
    return doc.metadata.width === 3840 && doc
  })
  assert.equal(created.metadata.fps, 60)
  const index = JSON.parse(fs.readFileSync(path.join(workspaceDir, 'index.json'), 'utf8'))
  const createdDoc = read(index.projects.find(project => project.name === '4K at 60 fps').id)
  assert.equal(createdDoc.metadata.width, 3840)
  assert.equal(createdDoc.metadata.height, 2160)
  assert.equal(createdDoc.metadata.fps, 60)
  await back()

  await exportSettings(false)
  await back()
  await edit()
  await setRate(30)
  await until('retime requires consent', `${query(submit)}.disabled && ${query(consent)}?.checked === false`)
  assert.match(await value('form'), /1560.*26 s.*52 s/)
  await shot('retime-warning')
  await click('#name')
  await enter()
  await sleep(250)
  assert.equal(await value(submit, 'disabled'), true)
  checkTiming(read(projectId), 60, 1920, 1080)
  await click(consent)
  await until('confirmed rate accepted', '!' + query(submit) + '.disabled')
  await setRate(24)
  assert.equal(await value(consent, 'checked'), false)
  assert.equal(await value(submit, 'disabled'), true)
  await setRate(30)
  await click(consent)
  await saveEdit(true)
  const changed = read(projectId)
  checkTiming(changed, 30, 1920, 1080)
  assert.equal(changed.duration, 52)

  await edit()
  await selectSize('Shorts / TikTok / Reels', 30)
  await setRate(60)
  assert.match(await value('form'), /1560.*52 s.*26 s/)
  await click(consent)
  await saveEdit()
  checkTiming(read(projectId), 60, 1080, 1920)
  await exportSettings(true)
  await until('editor interactive', "!document.querySelector('[role=dialog]') && getComputedStyle(document.body).pointerEvents !== 'none'")
  await cdp.key('i', 'KeyI', 73)
  await cdp.evalValue('window.__m3Seek(12)')
  await until('short export range', 'window.__m3Presented.n === 12')
  await cdp.key('o', 'KeyO', 79)
  await click('[data-testid="toolbar-export-menu"]')
  await click('[role="menuitem"]', 'Esporta video')
  await click('[data-testid="export-preset-grid"] button', 'Instagram Reel')
  await until('render only marked frames', `${query('#render-whole')}?.ariaChecked === 'false'`)
  await click('[data-testid="export-start-button"]')
  await until('Reel export complete', '!!document.querySelector("[data-testid=export-complete-banner]")')
  const probe = await cdp.evalValue(`window.editorHost.media.probe(${JSON.stringify(savePath)})`)
  assert.deepEqual([probe.width, probe.height, probe.fps], [1080, 1920, 60])
  assert(probe.duration > 0 && probe.duration < 1)
  fs.copyFileSync(savePath, path.join(out, 'reel.mp4'))
  await shot('reel-exported')
}
