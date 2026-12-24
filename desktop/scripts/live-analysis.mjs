#!/usr/bin/env node
// Live check, in the standalone app over CDP, of what the engine hears and sees in a file, as the app uses it:
//   1. Mark Beats, from the context menu of a trimmed song, marks the frames the `beats` tool finds for the same clip,
//      with the bars in their own colour;
//   2. Detect Scenes & Split cuts a clip at double speed on the frame its picture changes at;
//   3. the smooth edit cuts the video clips on the bars.
// Each is one undo step.
// Needs `npm --prefix desktop/apps/standalone run build`, an `editor` CLI build, `scripts/fetch-beat-model.sh` and
// `scripts/fetch-onnxruntime.sh`.
// Usage: node desktop/scripts/live-analysis.mjs [--out-dir <dir>]
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { parseArgs } from 'node:util'
import { handleToolCall } from '../packages/mcp-server/src/tools.mjs'
import { getLiveSessionProject, seedSimpleWorkspace } from './e2e-parity-helpers.mjs'
import {
  assertBuiltArtifacts,
  findEditorCli,
  openProjectFromDashboard,
  sleep,
  waitFor,
  waitForEditorReady,
  withElectronSession,
} from './e2e-smoke.mjs'

const FPS = 30
const SONG_SECONDS = 24
const BEAT_SECONDS = 0.4
const FIXTURES = path.resolve(import.meta.dirname, '../../crates/editor-engine/tests/fixtures')
const CLIP = path.join(FIXTURES, 'testsrc2-256x144-30fps.mp4')
/** Six seconds with one hard cut, at frame 90. */
const TAKE = path.join(FIXTURES, 'scenes-320x180-30fps.mp4')
const LOCALES = path.resolve(import.meta.dirname, '../packages/editor-ui/src/i18n/locales/partials')
const VIDEO_IDS = ['take', 'v1', 'v2']

/** Kick on every beat, snare on every other one and a chord change on each bar of four, 16-bit mono. */
function songWav() {
  const rate = 22050
  const data = Buffer.alloc(SONG_SECONDS * rate * 2)
  for (let i = 0; i < data.length / 2; i += 1) {
    const t = i / rate - 0.31
    if (t < 0) continue
    const tone = (hz) => Math.sin(2 * Math.PI * hz * t)
    const beat = Math.floor(t / BEAT_SECONDS)
    const since = t - beat * BEAT_SECONDS
    const root = [110, 146.8, 98, 130.8][Math.floor(beat / 4) % 4]
    const kick = 0.5 * Math.exp(-since / 0.05) * tone(60)
    const snare = beat % 2 ? 0.3 * Math.exp(-since / 0.04) * tone(1730) * tone(2911) : 0
    const chord = 0.1 * Math.exp(-(t % (4 * BEAT_SECONDS)) / 0.8) * (tone(root) + tone(root * 1.25) + tone(root * 1.5))
    data.writeInt16LE(Math.trunc((kick + snare + chord) * 32000), i * 2)
  }
  const head = Buffer.alloc(44)
  head.write('RIFF', 0)
  head.writeUInt32LE(36 + data.length, 4)
  head.write('WAVEfmt ', 8)
  head.writeUInt32LE(16, 16)
  head.writeUInt16LE(1, 20)
  head.writeUInt16LE(1, 22)
  head.writeUInt32LE(rate, 24)
  head.writeUInt32LE(rate * 2, 28)
  head.writeUInt16LE(2, 32)
  head.writeUInt16LE(16, 34)
  head.write('data', 36)
  head.writeUInt32LE(data.length, 40)
  return Buffer.concat([head, data])
}

function project(song) {
  const track = (id, kind, order) => ({
    id, name: id, kind, height: 60, locked: false, visible: true, muted: false, solo: false, order,
  })
  const video = (id, index) => ({
    id, type: 'video', trackId: 't-v', from: index * 90, durationInFrames: 90, label: id, mediaId: 'clip0',
    sourceWidth: 256, sourceHeight: 144, sourceFps: FPS, sourceStart: 0, sourceEnd: 90, sourceDuration: 90,
    transform: { x: 0, y: 0, width: 1280, height: 720, rotation: 0, opacity: 1, aspectRatioLocked: true },
    ...(id === 'take' && { mediaId: 'take0', sourceWidth: 320, sourceHeight: 180, sourceEnd: 180, sourceDuration: 180, speed: 2 }),
  })
  return {
    schemaVersion: '2.1', id: 'live-analysis', name: 'Live Analysis', revision: 1, duration: SONG_SECONDS,
    metadata: { width: 1280, height: 720, fps: FPS },
    media: { clip0: CLIP, take0: TAKE, song0: song },
    timeline: {
      tracks: [track('t-v', 'video', 0), track('t-a', 'audio', 1)],
      items: [
        ...VIDEO_IDS.map(video),
        // The song from its third second on, placed at frame 20.
        {
          id: 'song', type: 'audio', trackId: 't-a', from: 20, durationInFrames: 500, label: 'Song', mediaId: 'song0',
          sourceFps: FPS, sourceStart: 90, sourceEnd: 590, sourceDuration: SONG_SECONDS * FPS,
        },
      ],
      transitions: [], keyframes: [], compositions: [], markers: [],
    },
  }
}

/** A text of `timeline.json` in every language: the app follows the system's. */
const textsOf = (...keys) =>
  fs
    .readdirSync(LOCALES)
    .map((language) => JSON.parse(fs.readFileSync(path.join(LOCALES, language, 'timeline.json'), 'utf8')).timeline)
    .map((texts) => keys.reduce((node, key) => node?.[key], texts))
    .filter(Boolean)

/** Where the first `selector` whose text or accessible name is one of `names` is, once it can be clicked. */
const named = (cdp, selector, names, timeoutMs) =>
  waitFor(`${selector} "${names[0]}"`, () =>
    cdp.evalValue(`(() => {
      const names = ${JSON.stringify(names)};
      const el = [...document.querySelectorAll(${JSON.stringify(selector)})].find((e) =>
        names.includes(e.getAttribute('aria-label') ?? e.textContent.trim()) && !e.disabled);
      const r = el?.getBoundingClientRect();
      return r?.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
    })()`), timeoutMs)

async function rightClick(cdp, { x, y }) {
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, buttons: 0 })
  for (const [type, buttons] of [['mousePressed', 2], ['mouseReleased', 0]]) {
    await cdp.send('Input.dispatchMouseEvent', { type, x, y, button: 'right', buttons, clickCount: 1 })
  }
}

const markersOf = ({ doc }) => (doc.timeline.markers ?? []).map(({ frame, color }) => ({ frame, color }))
const videoSpans = ({ doc }) =>
  doc.timeline.items.filter((item) => item.type === 'video').map(({ from, durationInFrames }) => [from, durationInFrames]).sort(([a], [b]) => a - b)
const shotsOf = ({ doc }) =>
  VIDEO_IDS.map((id) => doc.timeline.items.find((item) => item.id === id)).map(({ from, durationInFrames }) => [from, durationInFrames])

async function drive(cdp, liveLogPath, found) {
  await openProjectFromDashboard(cdp, 'live-analysis')
  await waitForEditorReady(cdp, liveLogPath)
  const session = () => getLiveSessionProject(cdp)
  const changed = (label, test) => waitFor(label, async () => { const now = await session(); return test(now) ? now : null }, 60000)
  // The app's own button: an undo sent past the interface leaves it on the revision before.
  const undo = async () => {
    const button = await waitFor('the Undo button', () =>
      cdp.evalValue(`(() => {
        const r = document.querySelector('[data-testid="timeline-undo-btn"]:not([disabled])')?.getBoundingClientRect();
        return r?.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
      })()`))
    await cdp.click(button.x, button.y, 1)
  }
  const pickFromMenu = async (clipId, text, subText) => {
    await rightClick(cdp, await waitFor(`${clipId} on the timeline`, () =>
      cdp.evalValue(`(() => {
        const r = document.querySelector('[data-timeline-item][data-item-id="${clipId}"]')?.getBoundingClientRect();
        return r?.width > 0 ? { x: r.left + Math.min(40, r.width / 2), y: r.top + r.height / 2 } : null;
      })()`)))
    const item = await named(cdp, '[role="menuitem"]', textsOf('contextMenu', text))
    if (subText) {
      await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: item.x, y: item.y, buttons: 0 })
      const subItem = await named(cdp, '[role="menuitem"]', textsOf('contextMenu', subText))
      await cdp.click(subItem.x, subItem.y, 1)
    } else {
      await cdp.click(item.x, item.y, 1)
    }
  }
  const before = shotsOf(await session())

  await pickFromMenu('song', 'markBeats', 'markBeatsAll')
  const marked = await changed('beat markers', (now) => markersOf(now).length > 0)
  await cdp.capturePng('marked.png')
  const markers = markersOf(marked)
  assert.deepEqual(markers.map((marker) => marker.frame), found.beatFrames, 'Mark Beats and the `beats` tool disagree')
  const barColor = markers.find((marker) => marker.frame === found.barFrames[0]).color
  assert.deepEqual(markers.filter((marker) => marker.color === barColor).map((marker) => marker.frame), found.barFrames)
  await undo()
  await changed('one undo to take every marker back', (now) => markersOf(now).length === 0)

  await pickFromMenu('take', 'detectScenesAndSplit')
  const split = await changed('the split', (now) => videoSpans(now).length > VIDEO_IDS.length)
  await cdp.capturePng('split.png')
  assert.deepEqual(videoSpans(split), [[0, 45], [45, 45], [90, 90], [180, 90]], 'the take is not split where its picture changes')
  await undo()
  await changed('one undo to join the take again', (now) => String(videoSpans(now)) === String(before))

  const open = await named(cdp, 'button', textsOf('smoothEdit', 'title'))
  await cdp.click(open.x, open.y, 1)
  const apply = await named(cdp, '[role="dialog"] button', textsOf('smoothEdit', 'apply'), 60000)
  await cdp.capturePng('smooth-edit.png')
  await cdp.click(apply.x, apply.y, 1)
  const cut = await changed('the smooth edit', (now) => String(shotsOf(now)) !== String(before))
  await cdp.capturePng('cut.png')
  const bars = found.barFrames
  assert.deepEqual(shotsOf(cut), VIDEO_IDS.map((_, n) => [bars[n], bars[n + 1] - bars[n]]), 'the shots are not on the bars')
  await undo()
  await changed('one undo to take the smooth edit back', (now) => String(shotsOf(now)) === String(before) && markersOf(now).length === 0)
  // The preview is still drawing the undone timeline: closing now would count its frame as one never given back.
  await sleep(1000)
  return { shots: shotsOf(cut) }
}

async function main() {
  const { values } = parseArgs({ options: { 'out-dir': { type: 'string' } } })
  assertBuiltArtifacts()
  process.env.EDITOR_CLI_BIN ??= findEditorCli()
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-live-analysis-'))
  const outDir = path.resolve(values['out-dir'] ?? path.join(os.tmpdir(), `editor-live-analysis-out-${Date.now()}`))
  fs.mkdirSync(outDir, { recursive: true })
  try {
    const [workspaceDir, userDataDir, cacheDir] = ['workspace', 'user-data', 'cache'].map((name) => path.join(scratch, name))
    for (const dir of [workspaceDir, userDataDir, cacheDir]) fs.mkdirSync(dir)
    const song = path.join(scratch, 'song0.wav')
    fs.writeFileSync(song, songWav())
    seedSimpleWorkspace(workspaceDir, project(song), [
      { id: 'clip0', filePath: CLIP, fileName: 'clip0.mp4' },
      { id: 'take0', filePath: TAKE, fileName: 'take0.mp4', duration: 6, width: 320, height: 180 },
      { id: 'song0', filePath: song, fileName: 'song0.wav', mimeType: 'audio/wav', duration: SONG_SECONDS, width: 0, height: 0 },
    ])
    const projectPath = path.join(workspaceDir, 'projects/live-analysis/project.json')
    const found = JSON.parse((await handleToolCall('beats', { projectPath, clipId: 'song' })).content[0].text)
    assert.ok(Math.abs(found.bpm - 60 / BEAT_SECONDS) < 0.1 && found.barFrames.length >= 8, JSON.stringify(found))

    const { result, exceptions, leaked, closedReports } = await withElectronSession({
      userDataDir, workspaceDir, cacheDir, outDir,
      run: (cdp, liveLogPath) => drive(cdp, liveLogPath, found),
    })
    assert.deepEqual(exceptions, [])
    assert.equal(leaked, false, JSON.stringify(closedReports))
    const report = { passed: true, bpm: found.bpm, beats: found.beatFrames.length, barFrames: found.barFrames, ...result }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    console.log(JSON.stringify({ outDir, ...report }))
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true })
  }
}

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
