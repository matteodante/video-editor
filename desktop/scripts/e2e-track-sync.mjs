// Mouse-driven track and scrub regression. Read the native session independently
// from the timeline DOM. Never seek the player to "help" it after a mouse release.
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {
  assertBuiltArtifacts, findEditorCli, openProjectFromDashboard, sleep,
  waitFor, waitForEditorReady, withElectronSession,
} from './e2e-smoke.mjs'
import {
  assertFullFrameParity, captureDirectPreviewPng, cleanupScratchDir, comparePngFullFrame,
  getLiveSessionProject, renderOfflineFrame, saveAndWaitRevision, seedSimpleWorkspace,
  verifyProjectCoherence,
} from './e2e-parity-helpers.mjs'

const cmd = process.platform === 'darwin' ? 4 : 2
const id = 'track-sync'
const args = process.argv.slice(2)
const outDir = path.resolve(args.includes('--out-dir') ? args[args.indexOf('--out-dir') + 1]
  : path.join(os.tmpdir(), `track-sync-results-${Date.now()}`))
const fixture = path.resolve(import.meta.dirname, '../../crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'track-sync-'))
const workspaceDir = path.join(scratch, 'workspace')
const projectPath = path.join(workspaceDir, 'projects', id, 'project.json')

function seed() {
  const tracks = ['video', 'audio'].map((kind, order) => ({
    id: kind, kind, name: kind === 'video' ? 'V1' : 'A1', height: 56, order,
    locked: false, visible: true, muted: false, solo: false, items: [],
  }))
  const items = [0, 1, 2, 3].map(i => ({
    id: `clip-${i}`, type: 'video', trackId: 'video', mediaId: 'media', label: `Shot ${i + 1}`,
    from: i * 75, durationInFrames: 75, sourceStart: i * 4, sourceEnd: i * 4 + 75,
    sourceFps: 30, sourceDuration: 90, embeddedAudioMuted: true,
  }))
  seedSimpleWorkspace(workspaceDir, {
    schemaVersion: '2.1', id, name: 'Track sync', createdAt: Date.now(), updatedAt: Date.now(),
    metadata: { width: 1280, height: 720, fps: 30, backgroundColor: '#000000' },
    timeline: { tracks, items, transitions: [], keyframes: [] },
  }, [{ id: 'media', fileName: 'fixture.mp4', filePath: fixture }])
}

async function click(cdp, selector, text = '') {
  const point = await waitFor(selector + text, () => cdp.evalValue(`(() => {
    const el = Array.from(document.querySelectorAll(${JSON.stringify(selector)}))
      .find(el => !el.disabled && el.offsetWidth && el.textContent.includes(${JSON.stringify(text)}))
    if (!el) return null
    const r = el.getBoundingClientRect()
    const x = r.x + r.width / 2, y = r.y + r.height / 2
    return el.contains(document.elementFromPoint(x, y)) ? {x, y} : null
  })()`), 5000)
  await cdp.click(point.x, point.y)
}

async function tracksAt(cdp, count) {
  return waitFor(`${count} tracks in UI and session`, async () => {
    const { doc } = await getLiveSessionProject(cdp)
    const tracks = doc.timeline.tracks
    const shown = await cdp.evalValue(`[...new Set([...document.querySelectorAll('[data-track-id]')]
      .map(e => e.dataset.trackId))].sort()`)
    if (count !== tracks.length || count !== shown.length || doc.timeline.items.length !== 4) return null
    assert.deepEqual(shown, tracks.map(t => t.id).sort())
    return tracks
  }, 8000)
}

async function checkVideoEdges(cdp, clipId) {
  const readClip = async () => {
    const { doc } = await getLiveSessionProject(cdp)
    return doc.timeline.items.find(item => item.id === clipId)
  }
  const original = await readClip()
  for (const [index, property] of ['fadeIn', 'fadeOut'].entries()) {
    const grip = await cdp.evalValue(`(() => {
      const clip = document.querySelector('[data-timeline-item][data-item-id="${clipId}"]')
      const rect = clip.getBoundingClientRect()
      const button = clip.querySelectorAll('[data-clip-fade-controls="video"] button')[${index}]
      const r = button.getBoundingClientRect()
      const x = r.x + r.width / 2, y = r.y + r.height / 2
      const blocked = [3, 6, 11].some(inset => {
        const edge = ${index} === 0 ? rect.left + inset : rect.right - inset
        return document.elementFromPoint(edge, rect.y + rect.height / 2)?.closest('[data-clip-fade-controls]')
      })
      return { x, y, width: rect.width, blocked, accessible: button.contains(document.elementFromPoint(x, y)) }
    })()`)
    assert.equal(grip.blocked, false, property + ' intercepts the trim strip')
    assert.equal(grip.accessible, true, property + ' is unreachable')
    const { revision } = await getLiveSessionProject(cdp)
    await cdp.click(grip.x, grip.y)
    await sleep(120)
    assert.equal((await getLiveSessionProject(cdp)).revision, revision, 'click changed the fade')
    const dx = (index === 0 ? 1 : -1) * Math.round(grip.width * 8 / original.durationInFrames)
    await cdp.drag(grip.x, grip.y, grip.x + dx, grip.y)
    await waitFor(property + ' tracks the drag delta', async () => {
      const edited = await readClip()
      return edited.durationInFrames === original.durationInFrames && Math.round(edited[property] * 30) === 8
    }, 5000)
    await cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: cmd })
    await waitFor('undo ' + property, async () => !(await readClip())[property], 5000)
  }
}

async function scrub(cdp, editor, handle, ratio) {
  const geometry = await cdp.evalValue(`(() => {
    const clip = document.querySelector('[data-item-id="clip-0"]').getBoundingClientRect()
    const ruler = document.querySelector('[data-main-timeline-ruler-canvas]').getBoundingClientRect()
    const flag = document.querySelector('[data-playhead-handle]').getBoundingClientRect()
    return { start: clip.x, span: clip.width * 4, y: ruler.y + ruler.height * 0.75,
      flagX: flag.x + flag.width / 2, flagY: flag.y + flag.height / 2 }
  })()`)
  const { start, span, y, flagX, flagY } = geometry
  const to = Math.round(start + ratio * span)
  const target = Math.round((to - start) * 300 / span)
  const mouse = (type, x) => cdp.send('Input.dispatchMouseEvent', {
    type, x, y: handle ? flagY : y, buttons: type === 'mouseReleased' ? 0 : 1,
    button: 'left', clickCount: 1,
  })
  await mouse('mousePressed', handle ? flagX : start + 0.2 * span)
  await sleep(60)
  // Hold the pointer over the ruler before release. A hover handler that
  // consumes playhead drags can update only the picture and leave the UI behind.
  await mouse('mouseMoved', start + 0.29 * span)
  await waitFor('held drag updates both playhead and preview', () => cdp.evalValue(`(() => {
    const n = window.__m3Playhead()
    return Math.abs(n - 87) <= 1 && window.__m3Presented?.n === n
  })()`), 5000)
  // Sample from mouseup in the renderer to catch transient stale frames
  // between CDP polls while the test process renders the offline reference.
  await cdp.evalValue(`window.addEventListener('mouseup', () => {
    const start = performance.now()
    const samples = window.__trackSyncSamples = []
    const sample = () => {
      if (window.__trackSyncSamples !== samples) return
      const ui = window.__m3Playhead(), shown = window.__m3Presented?.n
      const last = samples.at(-1)
      if (!last || ui !== last.ui || shown !== last.shown) {
        samples.push({ ui, shown, ms: Math.round(performance.now() - start) })
      }
      requestAnimationFrame(sample)
    }
    requestAnimationFrame(sample)
  }, { capture: true, once: true })`)
  for (const f of [0.43, 0.15, 0.52]) await mouse('mouseMoved', start + f * span)
  // OS input can coalesce the last move into mouseup.
  await mouse('mouseReleased', to)
  const frame = await cdp.evalValue('window.__m3Playhead()')
  assert.ok(Math.abs(frame - target) <= 1, `${handle ? 'flag' : 'ruler'} released at ${target}, UI stopped at ${frame}`)
  await waitFor(`presented frame and visible playhead at ${frame}`, () => cdp.evalValue(`(() => {
    const r = document.querySelector('[data-playhead-handle]').getBoundingClientRect()
    return window.__m3Presented?.n === ${frame} && window.__m3Playhead() === ${frame} &&
      Math.abs(r.x + r.width / 2 - ${to}) <= ${1 + span / 300}
  })()`), 5000)
  const ref = path.join(outDir, `ref-${frame}.png`)
  renderOfflineFrame(editor, projectPath, frame, ref, [`media=${fixture}`])
  const pixels = await captureDirectPreviewPng(cdp, path.join(outDir, `preview-${frame}.png`))
  const diff = await comparePngFullFrame(cdp, pixels, ref)
  assertFullFrameParity(diff, `release ${frame}`)
  const samples = await cdp.evalValue(`(() => {
    const captured = window.__trackSyncSamples
    delete window.__trackSyncSamples
    return captured
  })()`)
  assert.ok(samples?.length, `no display samples after releasing at frame ${frame}`)
  const aligned = s => s.ui === frame && s.shown === frame
  const first = samples.findIndex(aligned)
  assert.ok(first >= 0 && samples.slice(first).every(aligned),
    `release ${frame} did not stay aligned: ${JSON.stringify(samples)}`)
  return { target, frame, latencyMs: samples[first].ms, meanAbsDiff: diff.meanAbsDiff }
}

async function run(cdp, liveLogPath) {
  await openProjectFromDashboard(cdp, id)
  await waitForEditorReady(cdp, liveLogPath)
  const editor = findEditorCli()
  assert.ok(editor)
  const add = async kind => {
    await click(cdp, 'button[title="Add track"]')
    await click(cdp, '[role="menuitem"]', `Add ${kind} track`)
    await waitFor('track menu closed', () => cdp.evalValue(`!document.querySelector('[role="menu"]')`))
  }
  const history = redo => cdp.keyChord({ key: 'z', code: 'KeyZ', keyCode: 90, modifiers: cmd | (redo ? 8 : 0) })
  await tracksAt(cdp, 2)
  await checkVideoEdges(cdp, 'clip-0')
  await add('video')
  const three = await tracksAt(cdp, 3)
  await add('audio')
  const four = await tracksAt(cdp, 4)
  assert.equal(four.filter(t => t.kind === 'audio').length, 2)
  await history(false)
  assert.deepEqual(await tracksAt(cdp, 3), three)
  await history(true)
  assert.deepEqual(await tracksAt(cdp, 4), four)
  const added = four.find(t => !three.some(old => old.id === t.id))
  await click(cdp, `[data-track-id="${added.id}"] > div.cursor-grab`)
  for (const locked of [true, false]) {
    await click(cdp, `[data-track-id="${added.id}"] button[aria-label="${locked ? 'Lock' : 'Unlock'} Track"]`)
    await waitFor('lock state in UI and session', async () => {
      const { doc } = await getLiveSessionProject(cdp)
      const disabled = await cdp.evalValue(`document.querySelector('button[title="Remove Selected Tracks"]')?.disabled`)
      const current = doc.timeline.tracks.find(t => t.id === added.id)
      return current && (current.locked ?? false) === locked && disabled === locked
    }, 5000)
  }
  await click(cdp, 'button[title="Remove Selected Tracks"]')
  assert.deepEqual(await tracksAt(cdp, 3), three)
  await history(false)
  assert.deepEqual(await tracksAt(cdp, 4), four)
  await history(true)
  assert.deepEqual(await tracksAt(cdp, 3), three)
  const { revision } = await getLiveSessionProject(cdp)
  await saveAndWaitRevision(cdp, projectPath, revision, cmd)
  await verifyProjectCoherence(cdp, projectPath)
  await cdp.capturePng('tracks.png')
  const releases = [await scrub(cdp, editor, false, 0.37), await scrub(cdp, editor, true, 0.19)]
  return { revision, releases }
}

try {
  assertBuiltArtifacts()
  fs.mkdirSync(outDir, { recursive: true })
  seed()
  const session = await withElectronSession({
    userDataDir: path.join(scratch, 'user'), workspaceDir, cacheDir: path.join(scratch, 'cache'), outDir,
    run: async (cdp, log) => {
      try { return await run(cdp, log) }
      catch (err) { await cdp.capturePng('failure.png').catch(() => {}); throw err }
    },
  })
  assert.equal(session.windowErrorsCount, 0)
  assert.equal(session.leaked, false)
  assert.ok(session.closedReports.length && session.closedReports.every(r =>
    !r.failure && !r.held && !r.gpuErrors && !r.releaseErrors), JSON.stringify(session.closedReports))
  fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(session.result, null, 2))
  console.log(session.result)
} finally {
  cleanupScratchDir(scratch)
}
