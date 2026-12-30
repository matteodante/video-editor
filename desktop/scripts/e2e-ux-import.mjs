import { execFileSync } from 'node:child_process'
import { person } from './e2e-person.mjs'
import { clickButtonByText, findFfmpeg } from './e2e-parity-helpers.mjs'
import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import path from 'node:path'
import { waitFor } from './e2e-smoke.mjs'

function testTone() {
  const hz = 48000
  const samples = hz * 2
  const wave = Buffer.alloc(44 + samples * 2)
  wave.write('RIFF')
  wave.writeUInt32LE(wave.length - 8, 4)
  wave.write('WAVEfmt ', 8)
  wave.writeUInt32LE(16, 16)
  wave.writeUInt16LE(1, 20)
  wave.writeUInt16LE(1, 22)
  wave.writeUInt32LE(hz, 24)
  wave.writeUInt32LE(hz * 2, 28)
  wave.writeUInt16LE(2, 32)
  wave.writeUInt16LE(16, 34)
  wave.write('data', 36)
  wave.writeUInt32LE(samples * 2, 40)
  for (let i = 0; i < samples; i++) {
    wave.writeInt16LE(Math.round(6000 * Math.sin(2 * Math.PI * 440 * i / hz)), 44 + i * 2)
  }
  return wave
}

export async function run({ cdp, workspaceDir, out, projectId, open, shot, fixture, pick, savePath }) {
  const dir = await fs.mkdtemp(path.join(out, 'import-'))
  const video = path.join(dir, 'drop.mp4')
  const audio = path.join(dir, 'tone.wav')
  const timelineVideo = path.join(dir, 'timeline.mp4')
  const timelineAudio = path.join(dir, 'timeline.wav')
  const original = path.join(dir, 'independent.mp4')
  const broken = path.join(dir, 'broken.mp4')
  const invalid = path.join(dir, 'unsupported.xyz')
  for (const file of [original, video, timelineVideo]) await fs.copyFile(fixture, file)
  for (const file of [audio, timelineAudio]) await fs.writeFile(file, testTone())
  await fs.writeFile(broken, 'not a video')
  await fs.writeFile(invalid, 'unknown format')

  const test = (id) => `[data-testid="${id}"]`
  const card = (id) => `[data-media-id="${id}"] ${test('media-card')}`
  const value = (expression) => cdp.evalValue(expression)
  const project = () => value('window.editorHost.session.projectJson().then(JSON.parse)')
  const point = (selector) => waitFor(selector, () => value(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)})
    if (!el || el.disabled) return null
    el.scrollIntoView({block:'center', inline:'nearest', behavior:'instant'})
    const r = el.getBoundingClientRect()
    const x = r.left + r.width / 2, y = r.top + r.height / 2
    return r.width && r.height && el.contains(document.elementFromPoint(x,y)) ? {x,y} : null
  })()`))
  async function click(selector, twice = false) {
    const { x, y } = await point(selector)
    await cdp.click(x, y)
    if (twice) await cdp.click(x, y, 2)
  }
  async function openMedia() {
    await open(projectId)
    if (!await value(`!!document.querySelector('${test('media-library-drop')}')`)) {
      await click(test('sidebar-tab-media'))
    }
    await point(test('media-library-drop'))
  }
  async function drop(files, section) {
    const position = section ? await waitFor(`${section} drop target`, () => value(`(() => {
      const area = document.querySelector('[data-track-section-scroll="${section}"] [data-timeline-drop-target]')?.closest('[data-track-section-scroll]')
      if (!area) return null
      area.scrollTop = '${section}' === 'video' ? 0 : area.scrollHeight
      const targets = [...area.querySelectorAll('[data-timeline-drop-target]')]
      targets.sort((a,b) => Number(a.hasAttribute('data-track-id')) - Number(b.hasAttribute('data-track-id')))
      for (const target of targets) {
        const r = target.getBoundingClientRect()
        const x = Math.min(innerWidth * .6, r.left + 90), y = r.top + r.height / 2
        if (r.height > 4 && target.contains(document.elementFromPoint(x, y))) return {x, y}
      }
      return null
    })()`)) : await point(test('media-library-drop'))
    const data = { items: [], files, dragOperationsMask: 1 }
    for (const type of ['dragEnter', 'dragOver', 'drop']) {
      await cdp.send('Input.dispatchDragEvent', { type, ...position, data })
    }
  }
  const notice = () => value(`document.querySelector('${test('media-import-notice')}')?.textContent ?? ''`)
  async function verifyCard(file, copied = false) {
    const name = path.basename(file)
    const result = await waitFor(`ready ${name} card`, () => value(`(() => {
      const card = [...document.querySelectorAll('${test('media-card')}')].find((item) =>
        item.querySelector('h3')?.textContent === ${JSON.stringify(name)} &&
        item.querySelector('${test('media-card-location')}')?.textContent.startsWith('${copied ? 'Copiato' : 'Collegato'}'))
      if (!card || !card.draggable) return null
      card.scrollIntoView({block:'center', behavior:'instant'})
      if (${name.endsWith('.mp4')} && !card.querySelector('img')?.naturalWidth) return null
      return { id: card.closest('[data-media-id]').dataset.mediaId,
        path: card.querySelector('${test('media-card-location')}').title }
    })()`))
    const folder = path.join(workspaceDir, 'media', result.id)
    const metadata = JSON.parse(await fs.readFile(path.join(folder, 'metadata.json'), 'utf8'))
    assert.equal(metadata.storageType, copied ? 'workspace' : 'path')
    assert.ok(metadata.duration > 0)
    assert.equal(path.normalize(result.path), copied ? path.join(folder, name) : file)
    if (copied) {
      assert.equal(metadata.filePath, undefined)
      assert.ok(!(await fs.readdir(folder)).includes('source.link.json'))
      assert.deepEqual(await fs.readFile(result.path), await fs.readFile(fixture))
    } else {
      assert.equal(metadata.filePath, file)
    }
    return result
  }
  async function play(id) {
    await click(card(id), true)
    await waitFor('native source viewer', () => value(`window.editorHost.viewers.info('source').then(v => v?.mediaId === '${id}')`))
    const time = () => value(`document.querySelector('${test('source-monitor-time')} span')?.textContent`)
    const before = await time()
    const controls = 'div:has(> div > [data-testid="source-monitor-time"])'
    await click(`${controls} button[aria-label="Riproduci (Spazio)"]`)
    await waitFor('advancing source time', async () => {
      const now = await time()
      return now && now !== before
    }, 5000, 40)
    await click(`${controls} button[aria-label="Pausa (Spazio)"]`)
  }
  const onTimeline = (id, type) => waitFor(`${type} placement`, async () =>
    (await project()).timeline.items.find((item) => item.mediaId === id && item.type === type))

  await openMedia()
  await drop([invalid, video, broken])
  const mixed = await waitFor('localized mixed import', async () => {
    const text = await notice()
    return text.includes('broken.mp4') && text.includes('unsupported.xyz') && text
  })
  assert.match(mixed, /File importati · 1/)
  assert.match(mixed, /Formato non supportato/)
  assert.match(mixed, /File illeggibile.*Controlla/)
  await shot('import-mixed')
  const linked = await verifyCard(video)
  await drop([audio])
  const tone = await verifyCard(audio)
  assert.equal(await notice(), '')
  await shot('import-recovered')
  await play(tone.id)
  await click('button[aria-label="Chiudi monitor sorgente"]')

  await drop([timelineVideo, invalid], 'video')
  const placedVideo = await verifyCard(timelineVideo)
  await onTimeline(placedVideo.id, 'video')
  await drop([timelineAudio], 'audio')
  const placedAudio = await verifyCard(timelineAudio)
  await onTimeline(placedAudio.id, 'audio')
  await shot('import-timeline')

  await pick([video, original, broken])
  await click(test('media-import-more'))
  await click(test('media-import-copy'))
  await waitFor('copy mixed result', async () => (await notice()).includes('broken.mp4'))
  const duplicate = await verifyCard(video, true)
  assert.notEqual(duplicate.id, linked.id)
  const copy = await verifyCard(original, true)
  await shot('import-copied')
  await pick([video])
  await click(test('media-import-link'))
  await waitFor('same original stays linked', async () => (await notice()).includes('Già in libreria'))
  assert.equal((await verifyCard(video)).id, linked.id)
  await play(copy.id)
  await click('button[aria-label="Inserisci (,)"]')
  await onTimeline(copy.id, 'video')
  await click(test('toolbar-save-btn'))
  const projectPath = path.join(workspaceDir, 'projects', projectId, 'project.json')
  const saved = await waitFor('saved imported media', async () => {
    const doc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
    return [copy, placedAudio, placedVideo].every(({ id }) =>
      doc.timeline.items.some((item) => item.mediaId === id)) && doc
  })
  assert.equal(path.resolve(path.dirname(projectPath), saved.media[copy.id]), path.normalize(copy.path))
  await click('[role="toolbar"]:has([data-testid="toolbar-save-btn"]) button')
  await waitFor('dashboard', () => value(`!!document.querySelector('[data-project-card][data-project-id="${projectId}"]')`))
  await fs.rename(original, original + '.moved')
  await openMedia()
  assert.equal((await verifyCard(original, true)).id, copy.id)
  for (const [media, type] of [[placedAudio, 'audio'], [placedVideo, 'video'], [copy, 'video']]) {
    await onTimeline(media.id, type)
  }
  await play(copy.id)
  await shot('import-offline-playback')

  await click('button[aria-label="Chiudi monitor sorgente"]')
  const item = await onTimeline(copy.id, 'video')
  const me = person(cdp, out)
  await me.seek(item.from)
  const reference = await me.picture('after-move-preview')
  await cdp.key('i', 'KeyI', 73)
  await me.seek(item.from + 12)
  await cdp.key('o', 'KeyO', 79)
  async function choose(label) {
    const { x, y } = await waitFor(label, () => value(`(() => {
      const row = [...document.querySelectorAll('[role=menuitem]')].find(el => el.textContent.includes(${JSON.stringify(label)}))
      const r = row?.getBoundingClientRect()
      if (!r?.width) return null
      const x = r.x + r.width / 2, y = r.y + r.height / 2
      return row.contains(document.elementFromPoint(x,y)) ? {x,y} : null
    })()`))
    await cdp.click(x, y)
  }
  async function openExport() {
    await click(test('toolbar-export-menu'))
    await choose('Esporta video')
    await waitFor('preflight accepts offline copy and 12 marked frames', () => value(`
      document.querySelector('#render-whole')?.ariaChecked === 'false' &&
      document.querySelector('[data-testid=export-settings-view]')?.textContent.includes('12 fotogrammi') &&
      !!document.querySelector('[data-testid=export-start-button]:enabled')`))
  }
  const pixels = (file) => execFileSync(findFfmpeg(), [
    '-v', 'error', '-i', file, '-vf', 'scale=64:36', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-',
  ])
  const expected = pixels(reference)
  function checkFrames(file) {
    const actual = pixels(file)
    assert.equal(actual.length, expected.length * 12)
    const error = expected.reduce((sum, channel, i) => sum + Math.abs(channel - actual[i]), 0) / expected.length
    assert.ok(error < 15, 'Export diverged from offline preview by ' + error)
    for (let frame = 0; frame < 12; frame++) {
      const values = actual.subarray(frame * expected.length, (frame + 1) * expected.length)
      assert.ok(Math.max(...values) - Math.min(...values) > 80, 'Blank export frame ' + frame)
    }
    console.log('Offline copy export', path.basename(file), '12 frames, first frame MAE', error)
  }
  await openExport()
  await click(test('export-start-button'))
  await waitFor('offline export complete', () => value('!!document.querySelector("[data-testid=export-complete-banner]")'), 60000)
  const direct = path.join(out, 'after-move.mp4')
  await fs.copyFile(savePath, direct)
  checkFrames(direct)
  await clickButtonByText(cdp, '^Chiudi$', 'Close export')
  await openExport()
  await clickButtonByText(cdp, '^Aggiungi alla coda$', 'Add to queue')
  await choose('Intervallo corrente')
  await waitFor('offline queue complete', () => value('!!document.querySelector("[data-testid=render-queue-show-in-folder]")'), 60000)
  const exportsDir = path.join(workspaceDir, 'exports')
  const files = (await fs.readdir(exportsDir)).filter(file => file.endsWith('.mp4'))
  assert.equal(files.length, 1)
  const queued = path.join(out, 'after-move-queued.mp4')
  await fs.copyFile(path.join(exportsDir, files[0]), queued)
  checkFrames(queued)
  await shot('import-offline-queue')
}
