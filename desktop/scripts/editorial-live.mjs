#!/usr/bin/env node
// Live check of native Source Monitor playback, Rust source edits, the 2-up trim preview and
// program reverse play, driven over CDP against the built standalone app.
//
// Usage (after `npm --prefix desktop/apps/standalone run build`):
//   node desktop/scripts/editorial-live.mjs [--out-dir <dir>] [--screens-dir <dir>]
//
// Every run seeds a fresh workspace, user data and cache folder under --out-dir (default: a new
// folder in the OS temp dir) and points EDITOR_WORKSPACE / EDITOR_USER_DATA / EDITOR_CACHE_DIR at
// them; other variables pass through unchanged. On macOS it also points EDITOR_FFMPEG_LIBDIR at
// the vendored FFmpeg (`vendor/ffmpeg/macos-arm64/lib` here or one level up) unless it is set,
// since the native addon refuses to decode with an FFmpeg it cannot place. It builds a 2 s
// audio/video clip from the testsrc2 fixture with `editor export` (debug or release `editor` CLI
// required), then:
//   1. opens that clip in the Source Monitor, plays it, shuttles L x3, K, J x3, K;
//   2. marks source In/Out, plays In->Out, inserts (,) and overwrites (.) into the timeline;
//   3. rolls an edit point between two fixture clips with Alt+drag and measures both 2-up streams;
//   4. reverse-plays the program with J.
// Full-window screenshots go to --screens-dir (default --out-dir) as ui-*.png, and the measured
// results to summary.json in --out-dir. The process exits 1 when a check fails.
import { execFileSync, spawn } from 'node:child_process'
import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'

const DESKTOP_ROOT = path.resolve(import.meta.dirname, '..')
const VIDEO_EDITOR_ROOT = path.resolve(DESKTOP_ROOT, '..')
const STANDALONE_MAIN = path.join(DESKTOP_ROOT, 'apps/standalone/dist/main.cjs')
const FIXTURE = path.join(VIDEO_EDITOR_ROOT, 'crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')
const FPS = 30

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-editorial-live-${Date.now()}`)
  let screensDir = null
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
    else if (argv[i] === '--screens-dir' && argv[i + 1]) screensDir = path.resolve(argv[++i])
  }
  return { outDir, screensDir: screensDir ?? outDir }
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

async function waitFor(label, fn, timeoutMs = 30000, intervalMs = 100) {
  const deadline = Date.now() + timeoutMs
  let lastErr = null
  while (Date.now() < deadline) {
    try {
      const value = await fn()
      if (value) return value
    } catch (err) {
      lastErr = err
    }
    await sleep(intervalMs)
  }
  throw new Error(`timed out waiting for ${label}${lastErr ? ` (${lastErr.message})` : ''}`)
}

/** The vendored FFmpeg the addon links against: this repository's `vendor/`, else its parent's. */
function ffmpegLibDir() {
  if (process.platform !== 'darwin') return null
  return (
    [VIDEO_EDITOR_ROOT, path.dirname(VIDEO_EDITOR_ROOT)]
      .map((root) => path.join(root, 'vendor/ffmpeg/macos-arm64/lib'))
      .find((lib) => fs.existsSync(lib)) ?? null
  )
}

function runtimeEnv(extra) {
  const env = { ...process.env, ...extra }
  const lib = ffmpegLibDir()
  if (lib) {
    env.DYLD_LIBRARY_PATH = env.DYLD_LIBRARY_PATH ? `${lib}${path.delimiter}${env.DYLD_LIBRARY_PATH}` : lib
    env.EDITOR_FFMPEG_LIBDIR ??= lib
  }
  return env
}

function findEditorCli() {
  const exe = process.platform === 'win32' ? 'editor.exe' : 'editor'
  const candidates = ['debug', 'release']
    .flatMap((profile) => [path.join(VIDEO_EDITOR_ROOT, 'target', profile, exe), path.join(VIDEO_EDITOR_ROOT, '..', 'target', profile, exe)])
    .filter((candidate) => fs.existsSync(candidate))
    .sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)
  if (!candidates[0]) throw new Error('no `editor` CLI build found under target/{debug,release}')
  return candidates[0]
}

function electronExe() {
  const rel =
    process.platform === 'win32'
      ? 'node_modules/electron/dist/electron.exe'
      : process.platform === 'darwin'
        ? 'node_modules/electron/dist/Electron.app/Contents/MacOS/Electron'
        : 'node_modules/electron/dist/electron'
  return path.join(DESKTOP_ROOT, rel)
}

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer()
    srv.unref()
    srv.on('error', reject)
    srv.listen(0, '127.0.0.1', () => {
      const { port } = srv.address()
      srv.close(() => resolve(port))
    })
  })
}

/** A 2 s, 30 fps clip with a rising tone, exported from the fixture by the editor CLI. */
function buildAvClip(dir) {
  const rate = 48000
  const samples = rate * 2
  const pcm = Buffer.alloc(samples * 2)
  for (let i = 0; i < samples; i++) {
    const t = i / rate
    const value = Math.sin(2 * Math.PI * (220 + 220 * t) * t) * 0.4 * Math.min(1, t * 4)
    pcm.writeInt16LE(Math.round(value * 32767), i * 2)
  }
  const header = Buffer.alloc(44)
  header.write('RIFF', 0)
  header.writeUInt32LE(36 + pcm.length, 4)
  header.write('WAVEfmt ', 8)
  header.writeUInt32LE(16, 16)
  header.writeUInt16LE(1, 20)
  header.writeUInt16LE(1, 22)
  header.writeUInt32LE(rate, 24)
  header.writeUInt32LE(rate * 2, 28)
  header.writeUInt16LE(2, 32)
  header.writeUInt16LE(16, 34)
  header.write('data', 36)
  header.writeUInt32LE(pcm.length, 40)
  const tone = path.join(dir, 'tone.wav')
  fs.writeFileSync(tone, Buffer.concat([header, pcm]))
  const project = path.join(dir, 'av-project.json')
  fs.writeFileSync(
    project,
    JSON.stringify({
      schemaVersion: '2.1',
      id: 'av',
      name: 'av',
      metadata: { width: 256, height: 144, fps: FPS },
      timeline: {
        tracks: [
          { id: 'v', order: 0, visible: true, muted: false, solo: false, volume: 0 },
          { id: 'a', order: 1, visible: true, muted: false, solo: false, volume: 0 },
        ],
        items: [
          { id: 'vi', type: 'video', trackId: 'v', from: 0, durationInFrames: 60, mediaId: 'clip', sourceStart: 0, sourceEnd: 60, sourceFps: FPS, sourceDuration: 60, embeddedAudioMuted: true, transform: { x: 0, y: 0, width: 256, height: 144, rotation: 0, opacity: 1 } },
          { id: 'ai', type: 'audio', trackId: 'a', from: 0, durationInFrames: 60, mediaId: 'tone', sourceStart: 0, sourceFps: FPS, volume: 0 },
        ],
        transitions: [],
        keyframes: [],
      },
    }),
  )
  const out = path.join(dir, 'av-clip.mp4')
  execFileSync(
    findEditorCli(),
    ['export', project, '--out', out, '--media', `clip=${FIXTURE}`, '--media', `tone=${tone}`, '--codec', 'h264', '--audio-codec', 'aac'],
    { env: runtimeEnv({}), stdio: 'ignore' },
  )
  return out
}

function mediaMetadata({ id, file, audio }) {
  const now = Date.now()
  return {
    id,
    storageType: 'path',
    filePath: file,
    fileName: path.basename(file),
    fileSize: fs.statSync(file).size,
    mimeType: 'video/mp4',
    duration: 2,
    width: 256,
    height: 144,
    fps: FPS,
    frameRateIsConstant: true,
    codec: 'avc',
    ...(audio ? { audioCodec: 'aac', audioCodecSupported: true } : {}),
    createdAt: now,
    updatedAt: now,
  }
}

const videoItem = (id, from, duration, sourceStart, label) => ({
  id,
  type: 'video',
  trackId: 'v1',
  from,
  durationInFrames: duration,
  label,
  mediaId: 'clip0',
  sourceWidth: 256,
  sourceHeight: 144,
  sourceFps: FPS,
  sourceStart,
  sourceEnd: sourceStart + duration,
  sourceDuration: 60,
  embeddedAudioMuted: true,
  transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
})

function seedWorkspace(workspace, fixtureCopy, avClip) {
  const now = Date.now()
  for (const media of [
    { id: 'clip0', file: fixtureCopy, audio: false },
    { id: 'clipav', file: avClip, audio: true },
  ]) {
    fs.mkdirSync(path.join(workspace, 'media', media.id), { recursive: true })
    fs.writeFileSync(path.join(workspace, 'media', media.id, 'metadata.json'), JSON.stringify(mediaMetadata(media), null, 2))
  }
  fs.writeFileSync(
    path.join(workspace, 'index.json'),
    JSON.stringify({ version: '1.0', updatedAt: now, projects: [{ id: 'editorial', name: 'Editorial live', updatedAt: now }] }, null, 2),
  )
  const projectDir = path.join(workspace, 'projects', 'editorial')
  fs.mkdirSync(projectDir, { recursive: true })
  fs.writeFileSync(
    path.join(projectDir, 'media-links.json'),
    JSON.stringify({ version: '1.0', mediaIds: [{ id: 'clip0', addedAt: now }, { id: 'clipav', addedAt: now }] }, null, 2),
  )
  fs.writeFileSync(
    path.join(projectDir, 'project.json'),
    JSON.stringify(
      {
        schemaVersion: '2.1',
        id: 'editorial',
        name: 'Editorial live',
        createdAt: now,
        updatedAt: now,
        duration: 2,
        metadata: { width: 640, height: 360, fps: FPS, backgroundColor: '#101820' },
        media: { clip0: fixtureCopy, clipav: avClip },
        timeline: {
          tracks: [
            { id: 'v1', name: 'V1', kind: 'video', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0 },
            { id: 'a1', name: 'A1', kind: 'audio', height: 60, locked: false, visible: true, muted: false, solo: false, order: 1 },
          ],
          items: [videoItem('clip-a', 0, 30, 0, 'Clip A'), videoItem('clip-b', 30, 30, 25, 'Clip B')],
          transitions: [],
          keyframes: [],
          compositions: [],
        },
      },
      null,
      2,
    ),
  )
}

class CDP {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl)
    this.nextId = 1
    this.pending = new Map()
    this.exceptions = []
    this.ready = new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true })
      this.ws.addEventListener('error', reject, { once: true })
    })
    this.ws.addEventListener('message', (event) => {
      let msg
      try {
        msg = JSON.parse(String(event.data))
      } catch {
        return
      }
      if (typeof msg.id === 'number' && this.pending.has(msg.id)) {
        const entry = this.pending.get(msg.id)
        this.pending.delete(msg.id)
        if (msg.error) entry.reject(new Error(`${entry.method}: ${msg.error.message}`))
        else entry.resolve(msg.result ?? {})
      } else if (msg.method === 'Runtime.exceptionThrown') {
        this.exceptions.push(msg.params?.exceptionDetails?.exception?.description ?? msg.params?.exceptionDetails?.text)
      }
    })
  }

  send(method, params = {}, timeoutMs = 20000) {
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new Error(`CDP timeout: ${method}`))
      }, timeoutMs)
      this.pending.set(id, {
        method,
        resolve: (value) => (clearTimeout(timer), resolve(value)),
        reject: (err) => (clearTimeout(timer), reject(err)),
      })
      this.ws.send(JSON.stringify({ id, method, params }))
    })
  }

  async eval(expression) {
    const res = await this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })
    if (res.exceptionDetails) throw new Error(res.exceptionDetails.exception?.description ?? res.exceptionDetails.text)
    return res.result?.value
  }

  mouse(type, x, y, extra = {}) {
    return this.send('Input.dispatchMouseEvent', { type, x, y, ...extra })
  }

  async click(x, y, clickCount = 1) {
    await this.mouse('mouseMoved', x, y)
    await this.mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount })
    await sleep(40)
    await this.mouse('mouseReleased', x, y, { button: 'left', buttons: 0, clickCount })
  }

  async key(name, modifiers = 0) {
    const spec = KEYS[name]
    const base = { key: spec.key, code: spec.code, windowsVirtualKeyCode: spec.keyCode, nativeVirtualKeyCode: spec.keyCode, modifiers }
    await this.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...base })
    await sleep(25)
    await this.send('Input.dispatchKeyEvent', { type: 'keyUp', ...base })
    await sleep(25)
  }

  async screenshot(file) {
    await sleep(150)
    const shot = await this.send('Page.captureScreenshot', { format: 'png' })
    fs.writeFileSync(file, Buffer.from(shot.data, 'base64'))
  }
}

const KEYS = {
  j: { key: 'j', code: 'KeyJ', keyCode: 74 },
  k: { key: 'k', code: 'KeyK', keyCode: 75 },
  l: { key: 'l', code: 'KeyL', keyCode: 76 },
  z: { key: 'z', code: 'KeyZ', keyCode: 90 },
  home: { key: 'Home', code: 'Home', keyCode: 36 },
  right: { key: 'ArrowRight', code: 'ArrowRight', keyCode: 39 },
  comma: { key: ',', code: 'Comma', keyCode: 188 },
  period: { key: '.', code: 'Period', keyCode: 190 },
  backslash: { key: '\\', code: 'Backslash', keyCode: 220 },
  equal: { key: '=', code: 'Equal', keyCode: 187 },
}
const MOD_ALT = 1
const MOD_META = 4
const MOD_SHIFT = 8

function liveEvents(logPath) {
  if (!fs.existsSync(logPath)) return []
  return fs
    .readFileSync(logPath, 'utf8')
    .split('\n')
    .flatMap((line) => {
      try {
        return line.trim() ? [JSON.parse(line)] : []
      } catch {
        return []
      }
    })
}

async function rectOf(cdp, selector) {
  return cdp.eval(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? { left: r.left, top: r.top, right: r.right, bottom: r.bottom, x: r.left + r.width / 2, y: r.top + r.height / 2, width: r.width } : null;
  })()`)
}

/** Whether a click at the centre of the labelled button reaches it (the panel may clip it). */
function buttonReachable(cdp, label) {
  return cdp.eval(`(() => {
    const button = document.querySelector('button[aria-label="${label}"]');
    if (!button) return false;
    const r = button.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return Boolean(hit && button.contains(hit));
  })()`)
}

async function clickLabel(cdp, label) {
  const rect = await waitFor(`button "${label}"`, () => rectOf(cdp, `button[aria-label="${label}"]`), 10000)
  await cdp.click(rect.x, rect.y)
}

async function sessionDoc(cdp) {
  return JSON.parse(await cdp.eval('window.editorHost.session.projectJson()'))
}

const itemSummary = (item) => ({ id: item.id, track: item.trackId, mediaId: item.mediaId, from: item.from, to: item.from + item.durationInFrames, sourceStart: item.sourceStart })

/** The text of the toasts on screen. */
function toasts(cdp) {
  return cdp.eval(`[...document.querySelectorAll('[data-sonner-toast]')].map((el) => el.textContent?.trim())`)
}

/** Source Monitor progress as a fraction of the seek bar. */
function sourceProgress(cdp) {
  return cdp.eval(`(() => {
    const bar = document.querySelector('[data-testid="source-monitor-seek-bar"]');
    const fill = bar?.firstElementChild;
    return bar && fill ? fill.getBoundingClientRect().width / bar.getBoundingClientRect().width : null;
  })()`)
}

async function run() {
  const { outDir, screensDir } = parseArgs(process.argv.slice(2))
  for (const dir of [outDir, screensDir]) fs.mkdirSync(dir, { recursive: true })
  if (!fs.existsSync(STANDALONE_MAIN)) throw new Error(`missing ${STANDALONE_MAIN}; build apps/standalone first`)
  const workspace = path.join(outDir, 'workspace')
  const userData = path.join(outDir, 'user-data')
  const cacheDir = path.join(outDir, 'cache')
  const mediaDir = path.join(outDir, 'media')
  for (const dir of [workspace, userData, cacheDir, mediaDir]) fs.mkdirSync(dir, { recursive: true })
  const fixtureCopy = path.join(mediaDir, 'testsrc2-256x144-30fps.mp4')
  fs.copyFileSync(FIXTURE, fixtureCopy)
  const avClip = buildAvClip(mediaDir)
  seedWorkspace(workspace, fixtureCopy, avClip)

  const summary = { checks: [], measurements: {} }
  const check = (name, ok, detail) => {
    summary.checks.push({ name, ok: Boolean(ok), detail })
    console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail === undefined ? '' : ` ${JSON.stringify(detail)}`}`)
  }
  const shot = (cdp, name) => cdp.screenshot(path.join(screensDir, `ui-${name}.png`))

  const port = await freePort()
  const logPath = path.join(userData, 'logs', 'live.jsonl')
  const child = spawn(electronExe(), [STANDALONE_MAIN, `--remote-debugging-port=${port}`, '--disable-gpu-sandbox'], {
    env: runtimeEnv({ EDITOR_USER_DATA: userData, EDITOR_WORKSPACE: workspace, EDITOR_CACHE_DIR: cacheDir }),
    stdio: ['ignore', 'ignore', 'ignore'],
  })
  const events = (prefix, since = 0) => liveEvents(logPath).slice(since).filter((e) => String(e.ev ?? '').startsWith(prefix))
  const mark = () => liveEvents(logPath).length

  let cdp = null
  try {
    const target = await waitFor('CDP target', async () => {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()
      return list.find((t) => t.type === 'page' && t.webSocketDebuggerUrl && !String(t.url).startsWith('devtools://'))
    })
    cdp = new CDP(target.webSocketDebuggerUrl)
    await cdp.ready
    await cdp.send('Runtime.enable')
    await cdp.send('Page.enable')

    const card = await waitFor('project card', () => rectOf(cdp, '[data-project-card][data-project-id="editorial"]'))
    await cdp.click(card.x, card.y)
    await sleep(70)
    await cdp.click(card.x, card.y, 2)
    await waitFor('editor ready', async () =>
      events('open.ok').length > 0 && (await cdp.eval(`Boolean(document.querySelector('[data-engine-preview]') && document.querySelector('[data-item-id="clip-a"]'))`)),
    60000)
    await sleep(800)

    // 1. Source Monitor on the native viewer.
    let since = mark()
    const mediaCard = await waitFor('media card', () => rectOf(cdp, '[data-media-id="clipav"]'), 15000)
    await cdp.click(mediaCard.x, mediaCard.y)
    await sleep(60)
    await cdp.click(mediaCard.x, mediaCard.y, 2)
    const opened = await waitFor('source viewer open', () => events('source_viewer.attach', since)[0], 15000).catch(() => null)
    const openEvent = events('source_viewer.open', since)[0]
    check('source viewer opens on the clip', opened, openEvent?.d)
    const picture = await waitFor('source picture', () => rectOf(cdp, '[data-testid="source-monitor-picture"]'), 10000)
    await sleep(500)
    await shot(cdp, 'source-open')

    await cdp.mouse('mouseMoved', picture.x, picture.y)
    since = mark()
    const progress0 = await sourceProgress(cdp)
    await clickLabel(cdp, 'Play (Space)')
    await sleep(600)
    await shot(cdp, 'source-playing')
    const progress1 = await sourceProgress(cdp)
    check('Space plays the source viewer and the time display advances', events('source_viewer.play', since).length > 0 && progress1 > progress0, { progress0, progress1, play: events('source_viewer.play', since)[0]?.d })
    await waitFor('source playback end', async () => !(await rectOf(cdp, 'button[aria-label="Pause (Space)"]')), 5000).catch(() => null)

    await cdp.mouse('mouseMoved', picture.x, picture.y)
    await clickLabel(cdp, 'Go to start (Home)')
    await sleep(200)
    await cdp.mouse('mouseMoved', picture.x, picture.y)
    since = mark()
    for (let i = 0; i < 3; i++) {
      await cdp.key('l')
      await sleep(150)
    }
    await cdp.key('k')
    const forwardRates = events('source_viewer.play', since).map((e) => e.d?.rate)
    check('L ladder plays forward at 1x, 2x, 4x', JSON.stringify(forwardRates.map((r) => (typeof r === 'object' ? r.num / r.den : r))).includes('[1,2,4]'), forwardRates)
    await sleep(200)
    await cdp.mouse('mouseMoved', picture.x, picture.y)
    await clickLabel(cdp, 'Go to end (End)')
    await sleep(300)
    await cdp.mouse('mouseMoved', picture.x, picture.y)
    since = mark()
    await cdp.key('j')
    await sleep(250)
    const reverseTelemetry = await cdp.eval(`window.editorHost.viewers.telemetry('source')`).catch((err) => ({ error: String(err) }))
    await cdp.key('j')
    await sleep(150)
    await cdp.key('j')
    await sleep(150)
    await shot(cdp, 'source-reverse')
    await cdp.key('k')
    const reverseSpeeds = events('source_viewer.play_reverse', since).map((e) => e.d?.speed)
    check('J ladder reverse-plays at 1x, 2x, 4x with reverse audio', JSON.stringify(reverseSpeeds) === '[1,2,4]' && reverseTelemetry?.reverse === true, { reverseSpeeds, reverseTelemetry })
    summary.measurements.sourceReverseTelemetry = reverseTelemetry

    // 2. Marks, play In->Out, insert and overwrite.
    await cdp.mouse('mouseMoved', picture.x, picture.y)
    await clickLabel(cdp, 'Go to start (Home)')
    for (let i = 0; i < 10; i++) await clickLabel(cdp, 'Next frame (Right Arrow)')
    await clickLabel(cdp, 'Mark In (I)')
    for (let i = 0; i < 20; i++) await clickLabel(cdp, 'Next frame (Right Arrow)')
    await clickLabel(cdp, 'Mark Out (O)')
    await sleep(200)
    since = mark()
    await clickLabel(cdp, 'Play In to Out')
    await sleep(1200)
    await shot(cdp, 'source-marks')
    const spanPlay = events('source_viewer.play', since)[0]?.d
    // The Out mark includes its frame: In 10, Out 30 is the 21-frame span [10, 31).
    check('Play In to Out plays the marked span', spanPlay && spanPlay.from === 10 && spanPlay.end === 31, spanPlay)

    const preview = await rectOf(cdp, '[data-engine-preview]')
    const parkPlayhead = async (frame) => {
      await cdp.mouse('mouseMoved', preview.x, preview.y)
      await cdp.key('home')
      for (let i = 0; i < frame; i++) await cdp.key('right')
      await sleep(150)
    }

    summary.measurements.editButtonsReachable = {
      insert: await buttonReachable(cdp, 'Insert (,)'),
      overwrite: await buttonReachable(cdp, 'Overwrite (.)'),
    }
    const before = (await sessionDoc(cdp)).timeline.items.map(itemSummary)
    await parkPlayhead(15)
    await cdp.key('comma')
    const afterInsert = await waitFor('insert applied', async () => {
      const items = (await sessionDoc(cdp)).timeline.items
      return items.length > before.length ? items.map(itemSummary) : null
    }, 10000).catch(() => null)
    const inserted = afterInsert?.filter((i) => i.mediaId === 'clipav') ?? []
    check(
      'insert puts the 21-frame span at the playhead, splits Clip A and pushes Clip B',
      inserted.some((i) => i.track === 'v1' && i.from === 15 && i.to === 36 && i.sourceStart === 10) &&
        inserted.some((i) => i.track === 'a1' && i.from === 15 && i.to === 36) &&
        afterInsert.some((i) => i.id === 'clip-a' && i.to === 15) &&
        afterInsert.some((i) => i.id === 'clip-b' && i.from === 51),
      { before, afterInsert, toasts: await toasts(cdp) },
    )
    const insertedUi = await cdp.eval(`[...document.querySelectorAll('[data-item-id]')].map((el) => el.textContent?.trim().slice(0, 40))`)
    summary.measurements.timelineLabelsAfterInsert = insertedUi
    await sleep(300)
    await shot(cdp, 'insert')

    await parkPlayhead(0)
    await cdp.key('period')
    const afterOverwrite = await waitFor('overwrite applied', async () => {
      const items = (await sessionDoc(cdp)).timeline.items.map(itemSummary)
      return items.filter((i) => i.mediaId === 'clipav').length > inserted.length ? items : null
    }, 10000).catch(() => null)
    check(
      'overwrite lays the span over frames 0-21 without moving later clips',
      afterOverwrite?.some((i) => i.mediaId === 'clipav' && i.track === 'v1' && i.from === 0 && i.to === 21) &&
        afterOverwrite.filter((i) => i.track === 'v1').reduce((end, i) => Math.max(end, i.to), 0) === afterInsert?.filter((i) => i.track === 'v1').reduce((end, i) => Math.max(end, i.to), 0),
      { afterOverwrite, toasts: await toasts(cdp) },
    )
    await sleep(300)
    await shot(cdp, 'overwrite')

    await cdp.mouse('mouseMoved', preview.x, preview.y)
    await cdp.key('z', MOD_META)
    const afterUndo = await waitFor('undo', async () => {
      const items = (await sessionDoc(cdp)).timeline.items
      return items.length === afterInsert?.length ? items.map(itemSummary) : null
    }, 5000).catch(() => null)
    await cdp.key('z', MOD_META | MOD_SHIFT)
    const afterRedo = await waitFor('redo', async () => {
      const items = (await sessionDoc(cdp)).timeline.items
      return items.length === afterOverwrite?.length ? items.map(itemSummary) : null
    }, 5000).catch(() => null)
    const labelsAfterRedo = await cdp.eval(`[...document.querySelectorAll('[data-item-id]')].map((el) => el.textContent?.trim().slice(0, 40))`)
    check('undo and redo of the overwrite keep the timeline labels', afterUndo && afterRedo && labelsAfterRedo.every((label) => label && !/^[0-9a-f-]{36}/.test(label)), { labelsAfterRedo })

    // 3. Roll an edit point between two adjacent fixture clips and watch the 2-up.
    const timelineRect = await rectOf(cdp, '[data-item-id="clip-b"]')
    await cdp.mouse('mouseMoved', timelineRect.x, timelineRect.bottom + 20)
    await cdp.key('backslash')
    await sleep(400)
    const doc = await sessionDoc(cdp)
    const v1 = doc.timeline.items.filter((i) => i.trackId === 'v1' && i.type === 'video').sort((a, b) => a.from - b.from)
    const pair = v1.slice(1).map((right, index) => [v1[index], right]).find(([left, right]) => left.from + left.durationInFrames === right.from && left.mediaId === 'clip0' && right.mediaId === 'clip0')
    check('found two adjacent fixture clips to roll', pair, pair?.map(itemSummary))
    if (pair) {
      const [left, right] = pair
      const leftRect = await rectOf(cdp, `[data-item-id="${left.id}"]`)
      const pxPerFrame = leftRect.width / left.durationInFrames
      const edgeX = leftRect.right - Math.min(2, pxPerFrame / 2)
      // Bottom edge: the top corners hold the fade handles.
      const y = leftRect.bottom - 4
      summary.measurements.rollPressTarget = await cdp.eval(`(() => {
        const hit = document.elementFromPoint(${edgeX}, ${y});
        return hit ? { tag: hit.tagName, cls: String(hit.className).slice(0, 120), label: hit.getAttribute('aria-label'), item: hit.closest('[data-item-id]')?.getAttribute('data-item-id') } : null;
      })()`)
      await cdp.mouse('mouseMoved', edgeX, y)
      await sleep(150)
      await cdp.mouse('mousePressed', edgeX, y, { button: 'left', buttons: 1, clickCount: 1, modifiers: MOD_ALT })
      const stepPx = Math.max(1, Math.ceil(pxPerFrame))
      let x = edgeX
      for (let i = 0; i < 6; i++) {
        x -= stepPx
        await cdp.mouse('mouseMoved', x, y, { button: 'left', buttons: 1, modifiers: MOD_ALT })
        await sleep(16)
      }
      await waitFor('2-up open', () => cdp.eval(`[...document.querySelectorAll('[data-trim-preview-side]')].every((el) => el.dataset.viewerState === 'open') && document.querySelectorAll('[data-trim-preview-side]').length === 2`), 5000).catch(() => null)
      const counts = () => cdp.eval(`Object.fromEntries([...document.querySelectorAll('[data-trim-preview-side]')].map((el) => [el.dataset.trimPreviewSide, Number(el.dataset.presentedCount ?? 0)]))`)
      // Pointer moves at 90 Hz, each one frame further along a +-6 frame sweep, sent without
      // waiting for the previous one so the input rate does not cap the measured frame rate.
      const startCounts = await counts()
      const t0 = Date.now()
      const sent = []
      let direction = 1
      let offset = -6
      for (let tick = 1; Date.now() - t0 < 2000; tick++) {
        offset += direction
        if (offset >= 6 || offset <= -6) direction = -direction
        sent.push(cdp.mouse('mouseMoved', edgeX + offset * stepPx, y, { button: 'left', buttons: 1, modifiers: MOD_ALT }))
        await sleep(Math.max(0, t0 + (tick * 1000) / 90 - Date.now()))
      }
      await Promise.all(sent)
      const elapsed = (Date.now() - t0) / 1000
      const endCounts = await counts()
      const fps = Object.fromEntries(Object.keys(endCounts).map((side) => [side, Number(((endCounts[side] - (startCounts[side] ?? 0)) / elapsed).toFixed(1))]))
      summary.measurements.twoUpFps = { ...fps, pointerMovesPerSecond: Number((sent.length / elapsed).toFixed(1)) }
      const overlay = await cdp.eval(`(() => {
        const root = document.querySelector('[data-trim-preview]');
        if (!root) return null;
        return { kind: root.dataset.trimPreview, sides: [...root.querySelectorAll('[data-trim-preview-side]')].map((el) => ({ side: el.dataset.trimPreviewSide, key: el.dataset.viewerKey, state: el.dataset.viewerState, label: el.querySelector('[data-trim-preview-label]')?.textContent, timecode: el.querySelector('[data-trim-preview-timecode]')?.textContent, empty: el.querySelector('[data-trim-preview-empty]')?.dataset.trimPreviewEmpty })) };
      })()`)
      // Park 4 frames left of the original edit point for the screenshot and the commit.
      await cdp.mouse('mouseMoved', edgeX - 4 * stepPx, y, { button: 'left', buttons: 1, modifiers: MOD_ALT })
      await sleep(300)
      await shot(cdp, 'roll-2up')
      check('roll shows the 2-up with trim-out | trim-in labelled', overlay?.kind === 'roll' && overlay.sides.length === 2 && overlay.sides.every((s) => s.state === 'open' && s.label && s.timecode), overlay)
      check('both 2-up streams present at >= 50 fps while dragging', fps.outgoing >= 50 && fps.incoming >= 50, fps)
      since = mark()
      await cdp.mouse('mouseReleased', edgeX - 4 * stepPx, y, { button: 'left', buttons: 0, clickCount: 1, modifiers: MOD_ALT })
      const rolled = await waitFor('roll applied', async () => {
        const items = (await sessionDoc(cdp)).timeline.items
        const l = items.find((i) => i.id === left.id)
        const r = items.find((i) => i.id === right.id)
        return l && r && l.durationInFrames !== left.durationInFrames ? [itemSummary(l), itemSummary(r)] : null
      }, 5000).catch(() => null)
      check('roll commits through the session: the edit point moves by the drag', rolled && rolled[0].to === rolled[1].from && rolled[0].to < left.from + left.durationInFrames, { before: pair.map(itemSummary), after: rolled })
      await sleep(400)
      check('2-up closes at drag end', !(await cdp.eval(`Boolean(document.querySelector('[data-trim-preview]'))`)))
      await shot(cdp, 'roll-committed')
      // The session JSON has no labels: the projection must carry them over the roll. Zoom in first,
      // since clips narrower than the label threshold render no content at all.
      await cdp.mouse('mouseMoved', timelineRect.x, timelineRect.bottom + 20)
      for (let i = 0; i < 3; i++) await cdp.key('equal', MOD_META)
      await sleep(400)
      const rolledLabels = await cdp.eval(`[${JSON.stringify(left.id)}, ${JSON.stringify(right.id)}].map((id) => document.querySelector('[data-item-id="' + id + '"]')?.textContent?.trim().slice(0, 40) ?? null)`)
      check('rolled clips keep their labels', rolledLabels[0]?.startsWith('Clip A') && rolledLabels[1]?.startsWith('Clip B'), rolledLabels)
    }

    // 4. Program reverse play.
    await parkPlayhead(40)
    since = mark()
    await cdp.mouse('mouseMoved', preview.x, preview.y)
    await cdp.key('j')
    await sleep(300)
    const programTelemetry = await cdp.eval(`window.editorHost.audio?.telemetry?.()`).catch((err) => ({ error: String(err) }))
    await shot(cdp, 'program-reverse')
    await sleep(900)
    const reverseCommands = events('transport', since).filter((e) => e.d?.channel === 'editor:playback:playReverse').map((e) => e.d)
    check('program J sends native reverse play', reverseCommands.length > 0 && typeof (await cdp.eval('typeof window.editorHost.playback.playReverse')) === 'string', { reverseCommands, programTelemetry })
    summary.measurements.programReverseTelemetry = programTelemetry
    await cdp.key('k')
    await sleep(200)

    summary.exceptions = cdp.exceptions
    summary.windowErrors = liveEvents(logPath).filter((e) => ['window.error', 'window.unhandledrejection', 'crash'].includes(e.ev)).map((e) => e.d)
    summary.commandErrors = liveEvents(logPath).filter((e) => String(e.ev).includes('commandError')).map((e) => e.d)
    check('no renderer exceptions or window errors', summary.exceptions.length === 0 && summary.windowErrors.length === 0, { exceptions: summary.exceptions, windowErrors: summary.windowErrors })
    // A decoder the engine refuses still opens viewers and plays, but every picture is the offline slate.
    summary.mediaErrors = liveEvents(logPath)
      .filter((e) => e.level === 'error' || /extraction failed/i.test(String(e.d?.message ?? '')))
      .map((e) => ({ src: e.src, ev: e.ev, d: e.d }))
    check('media decodes without engine errors (no offline slates)', summary.mediaErrors.length === 0, summary.mediaErrors.slice(0, 3))
    await cdp.eval('window.close()').catch(() => {})
    await waitFor('electron exit', () => child.exitCode !== null, 20000).catch(() => null)
  } finally {
    cdp?.ws.close()
    if (child.exitCode === null) {
      try {
        process.kill(child.pid)
      } catch {}
    }
    fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(summary, null, 2))
  }
  const failed = summary.checks.filter((c) => !c.ok)
  console.log(`${summary.checks.length - failed.length}/${summary.checks.length} checks passed; summary at ${path.join(outDir, 'summary.json')}`)
  if (failed.length > 0) process.exitCode = 1
}

run().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
