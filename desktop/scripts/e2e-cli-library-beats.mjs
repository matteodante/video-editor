#!/usr/bin/env node
// Hidden CDP live E2E for Slice 1B:
//   1. Projects list live sync: run CLI `create_project` while the Projects screen is open and verify
//      the new project card appears automatically without reopening the app; capture screenshot.
//   2. Open-project PID marker: open a project, verify `.project-open.json` exists with a live PID,
//      run CLI `run` and verify it succeeds while returning the open-project warning; close back to
//      dashboard and verify `.project-open.json` is cleaned up.
//   3. Mark Beats -> Strong Beats: open the Mark Beats submenu on a trimmed song clip with accented
//      downbeats, capture submenu screenshot, click "Strong Beats", verify only strong beats are
//      marked (matching CLI `beats` `beatStrengths >= 0.65`), capture timeline screenshot, and verify
//      one undo removes all beat markers.
// Usage: node desktop/scripts/e2e-cli-library-beats.mjs [--out-dir <dir>]
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { parseArgs } from 'node:util'
import { handleToolCall } from '../packages/mcp-server/src/tools.mjs'
import { cleanupScratchDir, clickBackToProjects, getLiveSessionProject, seedSimpleWorkspace } from './e2e-parity-helpers.mjs'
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
const BEAT_SECONDS = 0.5
const STRONG_THRESHOLD = 0.65
const PROJECT_ID = 'seed-beats'
const LOCALES = path.resolve(import.meta.dirname, '../packages/editor-ui/src/i18n/locales/partials')

/** Accented 120 BPM 4/4 track: loud kick (0.9) on beat 0 of every bar, softer beats (0.4) on 1..3. */
function accentedSongWav() {
  const rate = 22050
  const data = Buffer.alloc(SONG_SECONDS * rate * 2)
  for (let i = 0; i < data.length / 2; i += 1) {
    const t = i / rate - 0.31
    if (t < 0) continue
    const tone = (hz) => Math.sin(2 * Math.PI * hz * t)
    const beat = Math.floor(t / BEAT_SECONDS)
    const since = t - beat * BEAT_SECONDS
    const root = [110, 146.8, 98, 130.8][Math.floor(beat / 4) % 4]
    const isAccent = beat % 4 === 0
    const kickLevel = isAccent ? 0.85 : 0.35
    const kick = kickLevel * Math.exp(-since / 0.045) * tone(65)
    const accentClick = isAccent ? 0.3 * Math.exp(-since / 0.025) * tone(1400) : 0
    const chord = 0.08 * Math.exp(-(t % (4 * BEAT_SECONDS)) / 0.8) * (tone(root) + tone(root * 1.25) + tone(root * 1.5))
    const v = Math.max(-0.98, Math.min(0.98, kick + accentClick + chord))
    data.writeInt16LE(Math.trunc(v * 32000), i * 2)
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

function makeSeedProject(songPath) {
  const now = Date.now() - 60_000
  return {
    schemaVersion: '2.1',
    id: PROJECT_ID,
    name: 'Seed Beats',
    createdAt: now,
    updatedAt: now,
    revision: 1,
    duration: SONG_SECONDS,
    metadata: { width: 1280, height: 720, fps: FPS },
    media: { song0: songPath },
    timeline: {
      tracks: [
        { id: 't-v', name: 'V1', kind: 'video', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0 },
        { id: 't-a', name: 'A1', kind: 'audio', height: 60, locked: false, visible: true, muted: false, solo: false, order: 1 },
      ],
      items: [
        {
          id: 'bg',
          type: 'shape',
          trackId: 't-v',
          from: 0,
          durationInFrames: 360,
          label: 'Backdrop',
          shapeType: 'rectangle',
          fillColor: '#1e293b',
        },
        {
          id: 'song',
          type: 'audio',
          trackId: 't-a',
          from: 30,
          durationInFrames: 300,
          label: 'Accented Song',
          mediaId: 'song0',
          sourceFps: FPS,
          sourceStart: 60,
          sourceEnd: 360,
          sourceDuration: SONG_SECONDS * FPS,
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: [],
      markers: [],
    },
  }
}

const textsOf = (...keys) =>
  fs
    .readdirSync(LOCALES)
    .map((language) => JSON.parse(fs.readFileSync(path.join(LOCALES, language, 'timeline.json'), 'utf8')).timeline)
    .map((texts) => keys.reduce((node, key) => node?.[key], texts))
    .filter(Boolean)

const named = (cdp, selector, names, timeoutMs = 15000) =>
  waitFor(
    `${selector} "${names[0]}"`,
    () =>
      cdp.evalValue(`(() => {
        const names = ${JSON.stringify(names)};
        const el = [...document.querySelectorAll(${JSON.stringify(selector)})].find((e) =>
          names.includes(e.getAttribute('aria-label') ?? e.textContent.trim()) && !e.disabled);
        const r = el?.getBoundingClientRect();
        return r?.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
      })()`),
    timeoutMs,
  )

async function rightClick(cdp, { x, y }) {
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, buttons: 0 })
  for (const [type, buttons] of [['mousePressed', 2], ['mouseReleased', 0]]) {
    await cdp.send('Input.dispatchMouseEvent', { type, x, y, button: 'right', buttons, clickCount: 1 })
  }
}

const markersOf = ({ doc }) => (doc.timeline.markers ?? []).map(({ frame, color }) => ({ frame, color }))

async function drive(cdp, liveLogPath, { workspaceDir, seedProjectPath, expectedBeats, outDir }) {
  // 1. Wait for the Projects dashboard with the initial seeded project card visible.
  await waitFor('Seed Beats project card on dashboard', () =>
    cdp.evalValue(`document.body.innerText.includes('Seed Beats')`),
  )

  // Run CLI `create_project` into the SAME live workspace while the dashboard stays open.
  const createdRaw = await handleToolCall('create_project', {
    name: 'CLI Live Project',
    workspace: workspaceDir,
  })
  const created = JSON.parse(createdRaw.content[0].text)
  assert.equal(created.name, 'CLI Live Project')

  // Verify the new project card appears automatically without reopening or manually reloading the app.
  await waitFor(
    'CLI Live Project card to appear automatically via live index watcher',
    () => cdp.evalValue(`document.body.innerText.includes('CLI Live Project')`),
    20000,
  )
  await sleep(300)
  await cdp.capturePng('projects-live-sync.png')

  // 2. Open Seed Beats and verify `.project-open.json` marker + CLI open-project warning.
  await openProjectFromDashboard(cdp, PROJECT_ID)
  await waitForEditorReady(cdp, liveLogPath)

  const openMarkerPath = path.join(path.dirname(seedProjectPath), '.project-open.json')
  const marker = await waitFor('open project PID marker', () => {
    if (!fs.existsSync(openMarkerPath)) return null
    try {
      return JSON.parse(fs.readFileSync(openMarkerPath, 'utf8'))
    } catch {
      return null
    }
  })
  assert.equal(marker.projectId, PROJECT_ID)
  assert.ok(Number.isInteger(marker.pid) && marker.pid > 0, `expected live pid in marker: ${JSON.stringify(marker)}`)
  assert.doesNotThrow(() => process.kill(marker.pid, 0), 'marker PID must refer to a running Electron process')

  const cliRunRaw = await handleToolCall('run', {
    projectPath: seedProjectPath,
    command: { op: 'setProjectMetadata', background: [16, 24, 36] },
  })
  const cliRun = JSON.parse(cliRunRaw.content[0].text)
  assert.equal(cliRun.saved, true)
  assert.ok(
    Array.isArray(cliRun.warnings) &&
      cliRun.warnings.some((w) => w.includes('currently open in the desktop app') && w.includes(`PID ${marker.pid}`)),
    `expected open-project warning from CLI run, got: ${JSON.stringify(cliRun.warnings)}`,
  )

  // Wait briefly for the app to settle after the external disk sync reload.
  await waitFor('editor timeline item visible after external update', () =>
    cdp.evalValue(`Boolean(document.querySelector('[data-timeline-item][data-item-id="song"]'))`),
  )

  // 3. Open the Mark Beats submenu, inspect screenshot, select Strong Beats, verify markers + undo.
  const clipPos = await waitFor('song clip on timeline', () =>
    cdp.evalValue(`(() => {
      const r = document.querySelector('[data-timeline-item][data-item-id="song"]')?.getBoundingClientRect();
      return r?.width > 0 ? { x: r.left + Math.min(48, r.width / 2), y: r.top + r.height / 2 } : null;
    })()`),
  )
  await rightClick(cdp, clipPos)

  const subTrigger = await named(cdp, '[role="menuitem"]', textsOf('contextMenu', 'markBeats'))
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: subTrigger.x, y: subTrigger.y, buttons: 0 })
  const strongItem = await named(cdp, '[role="menuitem"]', textsOf('contextMenu', 'markBeatsStrong'))
  // Confirm all 3 choices are visible in the submenu.
  await named(cdp, '[role="menuitem"]', textsOf('contextMenu', 'markBeatsAll'))
  await named(cdp, '[role="menuitem"]', textsOf('contextMenu', 'markBeatsBars'))
  await sleep(150)
  await cdp.capturePng('mark-beats-submenu.png')

  await cdp.click(strongItem.x, strongItem.y, 1)
  const session = () => getLiveSessionProject(cdp)
  const marked = await waitFor(
    'strong beat markers written to timeline',
    async () => {
      const now = await session()
      return markersOf(now).length > 0 ? now : null
    },
    60000,
  )
  await sleep(300)
  await cdp.capturePng('strong-beats-marked.png')

  const writtenFrames = markersOf(marked).map((m) => m.frame)
  const expectedStrongFrames = expectedBeats.beatFrames.filter(
    (_, i) => (expectedBeats.beatStrengths[i] ?? 0) >= STRONG_THRESHOLD,
  )
  assert.ok(
    expectedStrongFrames.length > 0 && expectedStrongFrames.length < expectedBeats.beatFrames.length,
    `expected strict subset of strong beats (${expectedStrongFrames.length} vs ${expectedBeats.beatFrames.length})`,
  )
  assert.deepEqual(
    writtenFrames,
    expectedStrongFrames,
    'Strong Beats UI markers must match CLI beats beatStrengths >= 0.65',
  )

  // Verify ONE undo removes all strong beat markers.
  const undoBtn = await waitFor('enabled Undo button', () =>
    cdp.evalValue(`(() => {
      const r = document.querySelector('[data-testid="timeline-undo-btn"]:not([disabled])')?.getBoundingClientRect();
      return r?.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
    })()`),
  )
  await cdp.click(undoBtn.x, undoBtn.y, 1)
  await waitFor('one undo clears all beat markers', async () => markersOf(await session()).length === 0)

  // 4. Return to Projects dashboard (dismissing unsaved-changes dialog if shown) and verify `.project-open.json` cleanup.
  await clickBackToProjects(cdp)
  const discardPos = await waitFor(
    'dashboard or Discard button',
    () =>
      cdp.evalValue(`(() => {
        if (document.body.innerText.includes('CLI Live Project')) return { done: true };
        const btn = [...document.querySelectorAll('button')].find((b) => /discard/i.test(b.textContent ?? ''));
        const r = btn?.getBoundingClientRect();
        return r?.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
      })()`),
    10000,
  )
  if (!discardPos.done) {
    await cdp.click(discardPos.x, discardPos.y, 1)
  }
  await waitFor(
    'open-project PID marker removed after closing project',
    () => !fs.existsSync(openMarkerPath),
    15000,
  )
  await waitFor('dashboard shows both projects after return', () =>
    cdp.evalValue(`document.body.innerText.includes('CLI Live Project') && document.body.innerText.includes('Seed Beats')`),
  )
  await sleep(400)

  return {
    cliCreatedProjectId: created.projectId,
    openMarkerPid: marker.pid,
    allBeatCount: expectedBeats.beatFrames.length,
    strongBeatCount: writtenFrames.length,
    strongFrames: writtenFrames,
    screenshots: {
      projectsLiveSync: path.join(outDir, 'projects-live-sync.png'),
      markBeatsSubmenu: path.join(outDir, 'mark-beats-submenu.png'),
      strongBeatsMarked: path.join(outDir, 'strong-beats-marked.png'),
    },
  }
}

async function main() {
  const { values } = parseArgs({ options: { 'out-dir': { type: 'string' } } })
  assertBuiltArtifacts()
  process.env.EDITOR_CLI_BIN ??= findEditorCli()
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-cli-library-beats-'))
  const outDir = path.resolve(values['out-dir'] ?? path.join(os.tmpdir(), `editor-e2e-cli-library-beats-out-${Date.now()}`))
  fs.mkdirSync(outDir, { recursive: true })
  try {
    const [workspaceDir, userDataDir, cacheDir] = ['workspace', 'user-data', 'cache'].map((n) => path.join(scratch, n))
    for (const dir of [workspaceDir, userDataDir, cacheDir]) fs.mkdirSync(dir)

    const songPath = path.join(scratch, 'accented-song.wav')
    fs.writeFileSync(songPath, accentedSongWav())
    seedSimpleWorkspace(workspaceDir, makeSeedProject(songPath), [
      { id: 'song0', filePath: songPath, fileName: 'accented-song.wav', mimeType: 'audio/wav', duration: SONG_SECONDS, width: 0, height: 0 },
    ])
    const seedProjectPath = path.join(workspaceDir, 'projects', PROJECT_ID, 'project.json')
    const expectedBeats = JSON.parse(
      (await handleToolCall('beats', { projectPath: seedProjectPath, clipId: 'song' })).content[0].text,
    )
    assert.ok(expectedBeats.beatFrames.length >= 10, `expected >=10 beats, got ${JSON.stringify(expectedBeats)}`)
    assert.equal(expectedBeats.beatStrengths.length, expectedBeats.beatFrames.length)

    const { result, exceptions, leaked, closedReports } = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: (cdp, liveLogPath) => drive(cdp, liveLogPath, { workspaceDir, seedProjectPath, expectedBeats, outDir }),
    })
    assert.deepEqual(exceptions, [])
    assert.equal(leaked, false, JSON.stringify(closedReports))
    const report = { passed: true, outDir, ...result }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    console.log(JSON.stringify(report, null, 2))
  } finally {
    await cleanupScratchDir(scratch)
  }
}

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
