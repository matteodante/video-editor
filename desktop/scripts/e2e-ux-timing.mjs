import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { seedSimpleWorkspace, waitFor } from './e2e-cdp-utils.mjs'
import {
  clickButtonByText, clickTimelineItem, compareSampleGrids, dispatchOrThrow, findFfmpeg,
  getLiveSessionProject, sampleDirectPreview,
} from './e2e-parity-helpers.mjs'

function seed(workspaceDir, projectId, source) {
  const track = id => ({
    id, name: 'V1', kind: 'video', height: 60, locked: false, visible: true,
    muted: false, solo: false, order: 0, items: [],
  })
  const size = { width: 256, height: 144 }
  const now = Date.now()
  const doc = {
    schemaVersion: '2.1', id: projectId, name: 'Nested timing', createdAt: now, updatedAt: now,
    duration: 4, metadata: { ...size, fps: 30, backgroundColor: '#000000' },
    media: { 'timing-media': source },
    timeline: {
      tracks: [track('outer')], transitions: [], keyframes: [],
      items: [{
        id: 'instance', trackId: 'outer', label: 'Nested', type: 'composition', compositionId: 'nested',
        compositionWidth: size.width, compositionHeight: size.height, from: 10, durationInFrames: 50,
        sourceStart: 7, sourceFrameOffset: { num: 1, den: 2 }, sourceFps: 12, speed: 1.5,
      }, {
        id: 'sequence-use', trackId: 'outer', label: 'Cut', type: 'composition', compositionId: 'cut',
        compositionWidth: size.width, compositionHeight: size.height, from: 60, durationInFrames: 60,
      }],
      compositions: [{
        id: 'nested', name: 'Nested', editorKind: 'composite-2d', ...size, fps: 24, durationInFrames: 40,
        tracks: [track('inner')], transitions: [], keyframes: [],
        items: [{
          id: 'footage', type: 'video', label: 'Test footage', trackId: 'inner', mediaId: 'timing-media',
          from: 0, durationInFrames: 48, sourceStart: 0, sourceEnd: 60, sourceDuration: 60,
          sourceFps: 30, speed: 1, embeddedAudioMuted: true,
        }],
      }],
    },
  }
  const nested = doc.timeline.compositions[0]
  doc.timeline.compositions.push({
    ...nested, id: 'cut', name: 'Cut', editorKind: 'sequence', durationInFrames: 48, tracks: [track('cut-track')],
    items: [{ ...nested.items[0], id: 'cut-video', trackId: 'cut-track' }],
  })
  seedSimpleWorkspace(workspaceDir, doc, [{ id: 'timing-media', filePath: source, duration: 2 }], { writeIndex: false })
}

export async function run({ cdp, root, workspaceDir, projectId, fixture, open, shot, savePath, out }) {
  const source = path.join(root, 'timing.mp4')
  fs.copyFileSync(fixture, source)
  seed(workspaceDir, projectId, source)
  await open()

  const frame = () => cdp.evalValue('window.__m3Playhead()')
  const picture = async (workspace, expected) => {
    await waitFor(workspace + ' workspace', () => cdp.evalValue(
      `document.querySelector('[data-testid=workspace-tab-${workspace}]')?.ariaSelected === 'true'`,
    ))
    await waitFor(workspace + ' presentation', () => cdp.evalValue(
      `window.__m3Presented?.n === window.__m3Playhead?.() && !document.querySelector('[data-preview-pending]')`,
    ))
    assert.equal(await frame(), expected, workspace + ' playhead')
    return waitFor('decoded footage', async () => {
      const pixels = await sampleDirectPreview(cdp)
      return pixels && pixels.some(rgb => Math.max(...rgb) > .3) && pixels
    })
  }
  // A marker requires a full session projection, unlike a transform-only item patch.
  const edit = async (compositionId, expected) => {
    const id = 'mark-' + (compositionId ?? 'root')
    await dispatchOrThrow(cdp, {
      op: 'setMarkers', composition_id: compositionId,
      markers: [{ id, frame: expected, label: 'Timing check', color: '#00ff88' }],
    })
    const { doc: { timeline } } = await getLiveSessionProject(cdp)
    const scope = compositionId ? timeline.compositions.find(c => c.id === compositionId) : timeline
    assert.equal(scope.markers.find(m => m.id === id)?.frame, expected)
    assert.equal(await frame(), expected, 'First command in ' + id + ' must preserve the frame')
  }

  await cdp.evalValue('window.__m3Seek(13)')
  const rootPixels = await picture('edit', 13)
  await clickTimelineItem(cdp, 'instance', true)
  // floor(7 + 1/2 + (13 - 10) * 1.5 * 12/30) = 9
  const localPixels = await picture('motion', 9)
  assert(compareSampleGrids(rootPixels, localPixels).meanAbsDiff < .025, 'Opening changed the picture')
  await edit('nested', 9)
  await shot('nested-after-edit')

  await cdp.evalValue('window.__m3Seek(12)')
  const moved = await picture('motion', 12)
  await cdp.clickSelector('[data-testid=workspace-tab-edit]')
  // Both 18 and 19 show local frame 12. Return to the first one.
  const back = await picture('edit', 18)
  assert(compareSampleGrids(moved, back).meanAbsDiff < .025, 'Returning changed the picture')
  await edit(null, 18)
  await shot('returned-after-edit')

  await cdp.evalValue('window.__m3Seek(70)')
  await picture('edit', 70)
  await clickTimelineItem(cdp, 'sequence-use', true)
  await waitFor('editing the nested sequence', () => cdp.evalValue(
    "!!document.querySelector('[data-timeline-item][data-item-id=cut-video]')",
  ))
  await picture('edit', 8)
  await cdp.evalValue('window.__m3Seek(17)')
  await picture('edit', 17)
  if (!await cdp.evalValue("!!document.querySelector('[data-composition-id=cut]')")) {
    await cdp.clickSelector('[data-testid=sidebar-tab-media]')
  }
  const point = (selector, label) => waitFor(label || selector, () => cdp.evalValue(`(() => {
    const node = [...document.querySelectorAll('${selector}')].find(el =>
      el.offsetWidth && (!'${label}' || el.textContent.trim() === '${label}'))
    if (!node) return null
    node.scrollIntoView({ block: 'center', behavior: 'instant' })
    const r = node.getBoundingClientRect()
    const x = r.x + r.width / 2, y = r.y + r.height / 2
    return node.contains(document.elementFromPoint(x, y)) ? { x, y } : null
  })()`))
  const card = await point('[data-composition-id=cut]', '')
  for (const [type, buttons] of [['mousePressed', 2], ['mouseReleased', 0]]) {
    await cdp.send('Input.dispatchMouseEvent', { type, ...card, button: 'right', buttons, clickCount: 1 })
  }
  const action = await point('[role=menuitem]', 'Apri come scheda')
  await cdp.click(action.x, action.y)
  await point('button[title=Cut]', 'Cut')
  await picture('edit', 17)
  await shot('promoted-sequence')
  const main = await point('button', 'Principale')
  await cdp.click(main.x, main.y)
  await picture('edit', 82)

  // The composition ends at 40 frames, eight frames before its only clip.
  const choose = async (selector, label = '') => {
    const { x, y } = await waitFor(label || selector, () => cdp.evalValue(`(() => {
      const row = [...document.querySelectorAll('${selector}')].find(el =>
        el.offsetWidth && !el.disabled && el.textContent.includes('${label}'))
      if (!row) return null
      row.scrollIntoView({ block: 'center', behavior: 'instant' })
      const r = row.getBoundingClientRect()
      const x = r.x + r.width / 2, y = r.y + r.height / 2
      return row.contains(document.elementFromPoint(x, y)) ? { x, y } : null
    })()`))
    await cdp.click(x, y)
  }
  async function selectNested() {
    await choose('[data-testid=toolbar-export-menu]')
    await choose('[role=menuitem]', 'Esporta video')
    await choose('#sequence')
    await choose('[role=option]', 'Nested')
    await waitFor('preflight uses exactly 40 frames', () => cdp.evalValue(`
      document.querySelector('#sequence')?.textContent.includes('Nested') &&
      document.querySelector('[data-testid=export-settings-view]')?.textContent.includes('40 fotogrammi') &&
      !!document.querySelector('[data-testid=export-start-button]:enabled')`))
  }
  const checkFile = (file, label) => {
    const movie = path.join(out, label + '.mp4')
    fs.copyFileSync(file, movie)
    const decoded = execFileSync(findFfmpeg(), [
      '-v', 'error', '-i', movie, '-vf', 'scale=16:9', '-fps_mode', 'passthrough',
      '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-',
    ])
    assert.equal(decoded.length / (16 * 9 * 3), 40, label + ' ignored the fixed composition length')
  }
  await selectNested()
  await shot('fixed-duration')
  await choose('[data-testid=export-start-button]')
  await waitFor('direct export', () => cdp.evalValue('!!document.querySelector("[data-testid=export-complete-banner]")'), 60000)
  checkFile(savePath, 'fixed-direct')
  await clickButtonByText(cdp, '^Chiudi$', 'Close export')
  await selectNested()
  await clickButtonByText(cdp, '^Aggiungi alla coda$', 'Add to queue')
  await choose('[role=menuitem]', 'Intervallo corrente')
  await waitFor('queued export', () => cdp.evalValue('!!document.querySelector("[data-testid=render-queue-show-in-folder]")'), 60000)
  const exportsDir = path.join(workspaceDir, 'exports')
  const files = fs.readdirSync(exportsDir).filter(file => file.endsWith('.mp4'))
  assert.equal(files.length, 1)
  checkFile(path.join(exportsDir, files[0]), 'fixed-queued')
  await shot('fixed-queued')
}
