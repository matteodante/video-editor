#!/usr/bin/env node
// Live check of the editorial tools (native Source Monitor, Rust source edits, the 2-up trim preview,
// J/K/L shuttle) driven over CDP against the built standalone app.
//
// Usage (after `npm --prefix desktop/apps/standalone run build`):
//   node desktop/scripts/editorial-live.mjs [--out-dir <dir>] [--screens-dir <dir>]
//   EDITOR_LIVE_CLIP=/Volumes/SSD/clip0.mp4 node desktop/scripts/editorial-live.mjs --clip-env EDITOR_LIVE_CLIP [--out-dir <dir>]
//
// Every run seeds a fresh workspace, user data and cache folder under --out-dir (default: a new
// folder in the OS temp dir) and points EDITOR_WORKSPACE / EDITOR_USER_DATA / EDITOR_CACHE_DIR at
// them; other variables pass through unchanged. On macOS it also points EDITOR_FFMPEG_LIBDIR at
// the vendored FFmpeg (`vendor/ffmpeg/macos-arm64/lib` here or one level up) unless it is set,
// since the native addon refuses to decode with an FFmpeg it cannot place. It builds a 2 s
// audio/video clip from the testsrc2 fixture with `editor export` (debug or release `editor` CLI
// required).
//
// Fixture mode (default), on a timeline of three fixture clips:
//   1. 2-up tour: ripple end, ripple start, roll, slip and slide drags on the middle clip, each held
//      for a full-page capture whose two viewer canvases must hold real frames, then released where
//      it started (the timeline must not change);
//   2. Source Monitor on the audio/video clip: open, play, L x3, K, J x3, K with per-step telemetry;
//   3. source In/Out, play In->Out, insert (,) and a real click on the Overwrite button, which must
//      sit inside the Source Monitor panel; undo/redo; linked audio stays in sync;
//   4. a backward and a forward 2-up roll leg (below), then a held roll with Alt+drag that commits;
//   5. Program L x3, K, J x3, K with per-step telemetry;
//   6. an insert (,) at the cut of the crossfade between Clip D and Clip E (both clear of the earlier steps, with
//      media on both sides of the cut) parts the two clips: the session removes the crossfade and the user is told
//      with a toast;
//   7. audio-only Source Monitor on a generated 2 s WAV file: opens on the native audio-only viewer (2x2 cleared
//      canvas, waveform visible, no HTML <audio> fallback), seeks via the waveform overview, shuttles L x3 / K and
//      J x3 / K with reverse audio peaks, and inserts a marked audio-only span onto A1;
//   8. after the error checks: the engine worker is killed (SIGKILL) with a clip in the Source Monitor and another
//      clip is opened while it recovers; the Source Monitor must show that clip's frames and the program play (L)
//      and seek (Home), and the app must quit with exit code 0 at the end;
//   9. a second project holding a reversed video clip, which the engine refuses: the notice must give the reason, a
//      ripple drag and an insert must be refused with it, deleting the clip (selected from the notice) must open
//      the session and clear the notice, and a ripple then applies and survives save and reopen.
//
// A 2-up leg is one drag that moves the edit one frame per pointer move at 90 Hz from the press until 3 s after both
// halves open, then returns to the press point and releases (the timeline must not change). Each half's presented-frame
// count is read once a second; every second must present frames on both halves, and each half's source frame must move
// the leg's way (backward: earlier frames). Whether every second reaches the 2-up rate of 50 fps is a perf gate:
// summary.perfGates records its verdict and numbers, and the final line counts the verdicts, but a perf gate does not
// fail the run. A clip-mode ramp the visible timeline cuts below 270 frames (3 s of moves) moves a frame every few
// pointer moves so it lasts the whole leg; below 50 targets a second its perf gate fails when a second shows fewer
// frames than it was given targets, and is NOT MEASURED otherwise. Fixture mode rolls, a sawtooth that steps the cut up
// to 90 frames away and jumps back, since the fixture pair allows only a few frames each way; clip mode slips, a ramp
// of up to 360 frames over fresh source on both halves (3 s of moves plus a second for the halves to open; a sawtooth
// would revisit decoded frames and jump back every second, so it measures neither). Each leg opens its own viewers: the
// summary counts, per leg and half, the frames the worker delivered and main forwarded (viewer.close in live.jsonl) and
// the frames the preload dropped as stale.
//
// Clip mode (--clip-env NAME) reads the clip path only from the environment variable NAME and never
// prints or saves it: the clip is seeded under a neutral file name, every path is scrubbed from the
// summary, and the run fails if one survives. On an empty timeline at the clip's frame rate it:
//   1. opens the clip in the Source Monitor and shuttles L L (2x), K, J (-1x), K: the source frame
//      must move forward, then back;
//   2. assembles six cuts from Source Monitor marks (In at a seek-bar point, Out by Right-arrow
//      frame steps) with mixed insert (,) and overwrite (.) at the start, the end and the first cut
//      point, each checked against a reference model of the V1 track; the fourth overwrites only the
//      head of the third, so all six reach V1. After the first cut the program engine must open
//      (an empty timeline it refuses to open is recorded under knownIssues, not failed);
//   3. adds two cuts of the fixture-derived audio/video clip (exported at the clip's frame rate) and
//      checks that each linked audio item matches its video in start, duration and source start
//      (seconds) and that reverse shuttle on it carries audio; a clip with audio runs the same checks
//      on its own cuts, and the summary says whether audio with the clip was verified;
//   4. saves (Cmd+S) and checks every V1 item of the project.json on disk against the model;
//   5. shuttles the Program over the sequence: L L (2x), K, J (-1x), K;
//   6. slips a clip cut with the trim edit tool: a backward and a forward 2-up leg (above);
//   7. rolls a cut point between two clip cuts with Alt+drag (a full-page capture of the 2-up with
//      pixel check), saves again and re-checks the file.
// Both modes then close the Source Monitor and the project and compare the engine counts (threads,
// decoders, leases from the worker heartbeat in live.jsonl) with those on the project list before
// the project opened.
//
// Full-window screenshots go to --screens-dir (default --out-dir) as ui-*.png, and the results to
// summary.json in --out-dir. The process exits 1 when a check fails; knownIssues and perfGates do not fail it.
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
  let clipEnv = null
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--out-dir' && argv[i + 1]) outDir = path.resolve(argv[++i])
    else if (argv[i] === '--screens-dir' && argv[i + 1]) screensDir = path.resolve(argv[++i])
    else if (argv[i] === '--clip-env' && argv[i + 1]) clipEnv = argv[++i]
  }
  return { outDir, screensDir: screensDir ?? outDir, clipEnv }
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
  delete env.ELECTRON_RUN_AS_NODE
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

/** Writes a `durationSeconds` mono 48 kHz 16-bit PCM WAV holding a rising 220-440 Hz tone. */
function writeToneWav(file, durationSeconds = 2) {
  const sampleRate = 48000
  const samples = Math.round(sampleRate * durationSeconds)
  const pcm = Buffer.alloc(samples * 2)
  for (let i = 0; i < samples; i++) {
    const t = i / sampleRate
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
  header.writeUInt32LE(sampleRate, 24)
  header.writeUInt32LE(sampleRate * 2, 28)
  header.writeUInt16LE(2, 32)
  header.writeUInt16LE(16, 34)
  header.write('data', 36)
  header.writeUInt32LE(pcm.length, 40)
  fs.writeFileSync(file, Buffer.concat([header, pcm]))
  return file
}

/** A 2 s clip at `rate` fps (at most 2 s of the 30 fps fixture) with a rising tone, exported by the editor CLI. */
function buildAvClip(dir, rate = FPS) {
  const tone = writeToneWav(path.join(dir, 'tone.wav'), 2)
  const frames = Math.floor(2 * rate + 1e-9)
  const project = path.join(dir, 'av-project.json')
  fs.writeFileSync(
    project,
    JSON.stringify({
      schemaVersion: '2.1',
      id: 'av',
      name: 'av',
      metadata: { width: 256, height: 144, fps: rate },
      timeline: {
        tracks: [
          { id: 'v', order: 0, visible: true, muted: false, solo: false, volume: 0 },
          { id: 'a', order: 1, visible: true, muted: false, solo: false, volume: 0 },
        ],
        items: [
          { id: 'vi', type: 'video', trackId: 'v', from: 0, durationInFrames: frames, mediaId: 'clip', sourceStart: 0, sourceEnd: 60, sourceFps: FPS, sourceDuration: 60, embeddedAudioMuted: true, transform: { x: 0, y: 0, width: 256, height: 144, rotation: 0, opacity: 1 } },
          { id: 'ai', type: 'audio', trackId: 'a', from: 0, durationInFrames: frames, mediaId: 'tone', sourceStart: 0, sourceFps: rate, volume: 0 },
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

/** `editor probe` of a media file. Its output names the file: never print or save it. */
function probeMedia(file) {
  try {
    return JSON.parse(execFileSync(findEditorCli(), ['probe', file], { env: runtimeEnv({}), encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }))
  } catch {
    // The error would quote the command line, path included.
    throw new Error('`editor probe` failed on a media file')
  }
}

/** The exact frame rate of a probe (60000/1001, not the rounded 59.94). */
function probeRate(probe) {
  const fraction = probe.library?.fpsFraction ?? probe.frameRate
  return Array.isArray(fraction) && fraction[1] ? fraction[0] / fraction[1] : (probe.library?.fps ?? FPS)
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

function audioMetadata({ id, file, duration = 2 }) {
  const now = Date.now()
  return {
    id,
    storageType: 'path',
    filePath: file,
    fileName: path.basename(file),
    fileSize: fs.statSync(file).size,
    mimeType: 'audio/wav',
    duration,
    width: 0,
    height: 0,
    fps: FPS,
    audioCodec: 'pcm_s16le',
    audioCodecSupported: true,
    createdAt: now,
    updatedAt: now,
  }
}

/** Library metadata from a probe, under `fileName` (the clip's own name never reaches the UI). */
function probedMetadata({ id, file, fileName, probe }) {
  const now = Date.now()
  const hasAudio = probe.audioSampleRate != null
  return {
    ...probe.library,
    id,
    storageType: 'path',
    filePath: file,
    fileName,
    fileSize: fs.statSync(file).size,
    fps: probeRate(probe),
    ...(hasAudio ? { audioCodec: probe.library?.audioCodec ?? 'aac', audioCodecSupported: true } : {}),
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

/** Writes the media, the project index and one project; `media` is [{ id, metadata }]. */
function writeWorkspace(workspace, { id = 'editorial', name = 'Editorial live', media, metadata, items, transitions = [] }) {
  const now = Date.now()
  for (const entry of media) {
    fs.mkdirSync(path.join(workspace, 'media', entry.id), { recursive: true })
    fs.writeFileSync(path.join(workspace, 'media', entry.id, 'metadata.json'), JSON.stringify(entry.metadata, null, 2))
  }
  const indexFile = path.join(workspace, 'index.json')
  const listed = fs.existsSync(indexFile) ? JSON.parse(fs.readFileSync(indexFile, 'utf8')).projects : []
  fs.writeFileSync(
    indexFile,
    JSON.stringify({ version: '1.0', updatedAt: now, projects: [...listed, { id, name, updatedAt: now }] }, null, 2),
  )
  const projectDir = path.join(workspace, 'projects', id)
  fs.mkdirSync(projectDir, { recursive: true })
  fs.writeFileSync(
    path.join(projectDir, 'media-links.json'),
    JSON.stringify({ version: '1.0', mediaIds: media.map((entry) => ({ id: entry.id, addedAt: now })) }, null, 2),
  )
  fs.writeFileSync(
    path.join(projectDir, 'project.json'),
    JSON.stringify(
      {
        schemaVersion: '2.1',
        id,
        name,
        createdAt: now,
        updatedAt: now,
        duration: Math.max(1, items.reduce((end, item) => Math.max(end, item.from + item.durationInFrames), 0) / metadata.fps),
        metadata: { ...metadata, backgroundColor: '#101820' },
        media: Object.fromEntries(media.map((entry) => [entry.id, entry.metadata.filePath])),
        timeline: {
          tracks: [
            { id: 'v1', name: 'V1', kind: 'video', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0 },
            { id: 'a1', name: 'A1', kind: 'audio', height: 60, locked: false, visible: true, muted: false, solo: false, order: 1 },
          ],
          items,
          transitions,
          keyframes: [],
          compositions: [],
        },
      },
      null,
      2,
    ),
  )
  return path.join(projectDir, 'project.json')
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

  /** A full-page PNG (base64), also written to `file` when given. */
  async capture(file) {
    await sleep(150)
    const shot = await this.send('Page.captureScreenshot', { format: 'png' })
    if (file) fs.writeFileSync(file, Buffer.from(shot.data, 'base64'))
    return shot.data
  }
}

const KEYS = {
  i: { key: 'i', code: 'KeyI', keyCode: 73 },
  j: { key: 'j', code: 'KeyJ', keyCode: 74 },
  k: { key: 'k', code: 'KeyK', keyCode: 75 },
  l: { key: 'l', code: 'KeyL', keyCode: 76 },
  o: { key: 'o', code: 'KeyO', keyCode: 79 },
  s: { key: 's', code: 'KeyS', keyCode: 83 },
  t: { key: 't', code: 'KeyT', keyCode: 84 },
  u: { key: 'u', code: 'KeyU', keyCode: 85 },
  v: { key: 'v', code: 'KeyV', keyCode: 86 },
  y: { key: 'y', code: 'KeyY', keyCode: 89 },
  z: { key: 'z', code: 'KeyZ', keyCode: 90 },
  home: { key: 'Home', code: 'Home', keyCode: 36 },
  end: { key: 'End', code: 'End', keyCode: 35 },
  right: { key: 'ArrowRight', code: 'ArrowRight', keyCode: 39 },
  down: { key: 'ArrowDown', code: 'ArrowDown', keyCode: 40 },
  comma: { key: ',', code: 'Comma', keyCode: 188 },
  period: { key: '.', code: 'Period', keyCode: 190 },
  backslash: { key: '\\', code: 'Backslash', keyCode: 220 },
  equal: { key: '=', code: 'Equal', keyCode: 187 },
  delete: { key: 'Delete', code: 'Delete', keyCode: 46 },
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

/** The element's rect after scrolling it into view. */
async function rectOf(cdp, selector) {
  return cdp.eval(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? { left: r.left, top: r.top, right: r.right, bottom: r.bottom, x: r.left + r.width / 2, y: r.top + r.height / 2, width: r.width, height: r.height } : null;
  })()`)
}

/** The element's rect where it is now (no scrolling), clipped to its nearest `clipTo` ancestor when given. */
async function rectHere(cdp, selector, clipTo = null) {
  return cdp.eval(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    let r = el.getBoundingClientRect();
    let left = r.left, top = r.top, right = r.right, bottom = r.bottom;
    const clip = ${JSON.stringify(clipTo)} ? el.closest(${JSON.stringify(clipTo ?? '')}) : null;
    if (clip) {
      const c = clip.getBoundingClientRect();
      left = Math.max(left, c.left); top = Math.max(top, c.top); right = Math.min(right, c.right); bottom = Math.min(bottom, c.bottom);
    }
    left = Math.max(0, left); top = Math.max(0, top); right = Math.min(window.innerWidth, right); bottom = Math.min(window.innerHeight, bottom);
    const width = right - left, height = bottom - top;
    return width > 0 && height > 0 ? { left, top, right, bottom, width, height, x: left + width / 2, y: top + height / 2 } : null;
  })()`)
}

/**
 * Where the labelled Source Monitor button sits, without scrolling anything: its rect, the panel's,
 * whether it lies inside the panel and whether a click at its centre reaches it.
 */
function probeSourceButton(cdp, label) {
  return cdp.eval(`(() => {
    const button = document.querySelector('button[aria-label="${label}"]');
    const panel = document.querySelector('[data-testid="source-monitor-picture"]')?.closest('[tabindex="-1"]');
    if (!button || !panel) return null;
    const r = button.getBoundingClientRect();
    const p = panel.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    const round = (v) => Math.round(v * 10) / 10;
    return {
      button: { left: round(r.left), top: round(r.top), right: round(r.right), bottom: round(r.bottom) },
      panel: { left: round(p.left), top: round(p.top), right: round(p.right), bottom: round(p.bottom) },
      x, y,
      inside: r.left >= p.left && r.right <= p.right && r.top >= p.top && r.bottom <= p.bottom,
      reachable: Boolean(hit && button.contains(hit)),
      hit: hit ? { tag: hit.tagName, cls: String(hit.className).slice(0, 60), label: hit.closest('[aria-label]')?.getAttribute('aria-label') ?? null } : null,
    };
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

/** The current frame a time display shows; null until it is in frame-number mode. */
function readFrame(cdp, testId) {
  return cdp.eval(`(() => {
    const text = document.querySelector('[data-testid="${testId}"] > span')?.textContent?.trim() ?? '';
    return /^\\d+$/.test(text) ? Number(text) : null;
  })()`)
}

/** Switches a time display to frame numbers (a click toggles it). */
async function ensureFrameMode(cdp, testId) {
  if ((await readFrame(cdp, testId)) !== null) return true
  const rect = await rectHere(cdp, `[data-testid="${testId}"]`)
  if (!rect) return false
  await cdp.click(rect.x, rect.y)
  return waitFor(`${testId} in frames`, async () => (await readFrame(cdp, testId)) !== null, 3000).catch(() => false)
}

/** The frame a time display settles on (two equal reads 200 ms apart). */
async function settledFrame(cdp, testId, timeoutMs = 8000) {
  let last = null
  return waitFor(`${testId} settles`, async () => {
    const now = await readFrame(cdp, testId)
    const settled = now !== null && now === last
    last = now
    return settled ? { frame: now } : null
  }, timeoutMs, 200).then((v) => v.frame).catch(() => last)
}

/**
 * Luma statistics of rects (CSS px) cropped from one full-page PNG. The page is captured whole and
 * cropped here: on macOS a clipped capture returns the engine surfaces all black.
 */
function pixelStats(cdp, png64, rects) {
  return cdp.eval(`(async () => {
    const bin = atob(${JSON.stringify(png64)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const sx = bmp.width / window.innerWidth, sy = bmp.height / window.innerHeight;
    const out = {};
    for (const [name, r] of Object.entries(${JSON.stringify(rects)})) {
      if (!r) { out[name] = null; continue; }
      const w = Math.max(1, Math.min(Math.round(r.width * sx), 192));
      const h = Math.max(1, Math.min(Math.round(r.height * sy), 108));
      const canvas = document.createElement('canvas');
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext('2d');
      ctx.drawImage(bmp, r.left * sx, r.top * sy, r.width * sx, r.height * sy, 0, 0, w, h);
      const d = ctx.getImageData(0, 0, w, h).data;
      let sum = 0, sumSq = 0, nonBlack = 0;
      for (let i = 0; i < d.length; i += 4) {
        const luma = 0.2126 * d[i] + 0.7152 * d[i + 1] + 0.0722 * d[i + 2];
        sum += luma;
        sumSq += luma * luma;
        if (luma > 16) nonBlack++;
      }
      const n = w * h, mean = sum / n;
      out[name] = {
        width: Math.round(r.width), height: Math.round(r.height),
        meanLuma: Number(mean.toFixed(1)),
        lumaStdDev: Number(Math.sqrt(Math.max(0, sumSq / n - mean * mean)).toFixed(1)),
        nonBlackPct: Number(((100 * nonBlack) / n).toFixed(1)),
      };
    }
    bmp.close();
    return out;
  })()`)
}

/** A crop that holds a picture rather than black or a flat slate. */
const realFrame = (stats) => Boolean(stats && stats.nonBlackPct >= 5 && stats.lumaStdDev > 1)

/** Samples a telemetry expression for `ms` and reduces it to what the shuttle note needs. */
async function pollTelemetry(cdp, expression, ms) {
  const samples = []
  const t0 = Date.now()
  while (Date.now() - t0 < ms) {
    const sample = await cdp.eval(expression).catch(() => null)
    if (sample) samples.push(sample)
    await sleep(50)
  }
  if (samples.length === 0) return { samples: 0 }
  const peak = Math.max(...samples.map((s) => Math.max(s.peakL ?? 0, s.peakR ?? 0)))
  return {
    samples: samples.length,
    reverse: samples.some((s) => s.reverse === true),
    playing: samples.some((s) => s.playing === true),
    peakMax: Number(peak.toFixed(4)),
    underrunsDelta: (samples.at(-1).underruns ?? 0) - (samples[0].underruns ?? 0),
    frames: [samples[0].frame, samples.at(-1).frame],
  }
}

const SOURCE_TELEMETRY = `window.editorHost.viewers.telemetry('source')`
const PROGRAM_TELEMETRY = `window.editorHost.audio?.telemetry?.()`

/** The V1 video items as a comparable list: media, position, length and source start, in time order. */
const v1Segments = (items) =>
  items
    .filter((item) => item.trackId === 'v1' && item.type === 'video')
    .map((item) => ({ mediaId: item.mediaId, from: item.from, dur: item.durationInFrames, src: item.sourceStart }))
    .sort((a, b) => a.from - b.from)

const sameSegments = (a, b) => JSON.stringify(a) === JSON.stringify(b)

/** Insert: segments at or after `at` move right by the new span; one straddling `at` splits. */
function modelInsert(model, at, seg) {
  const out = []
  for (const s of model) {
    if (s.from >= at) out.push({ ...s, from: s.from + seg.dur })
    else if (s.from + s.dur > at) {
      out.push({ ...s, dur: at - s.from })
      out.push({ ...s, from: at + seg.dur, dur: s.from + s.dur - at, src: s.src + (at - s.from) })
    } else out.push(s)
  }
  out.push({ ...seg, from: at })
  return out.sort((a, b) => a.from - b.from)
}

/** Overwrite: the new span replaces whatever lies in [at, at + span). */
function modelOverwrite(model, at, seg) {
  const end = at + seg.dur
  const out = []
  for (const s of model) {
    const sEnd = s.from + s.dur
    if (sEnd <= at || s.from >= end) {
      out.push(s)
      continue
    }
    if (s.from < at) out.push({ ...s, dur: at - s.from })
    if (sEnd > end) out.push({ ...s, from: end, dur: sEnd - end, src: s.src + (end - s.from) })
  }
  out.push({ ...seg, from: at })
  return out.sort((a, b) => a.from - b.from)
}

/** Roll: the cut point at `at` moves by `delta`. */
function modelRoll(model, at, delta) {
  return model.map((s) => {
    if (s.from + s.dur === at) return { ...s, dur: s.dur + delta }
    if (s.from === at) return { ...s, from: s.from + delta, dur: s.dur - delta, src: s.src + delta }
    return s
  })
}

const modelEnd = (model) => model.reduce((end, s) => Math.max(end, s.from + s.dur), 0)
const firstCut = (model) => model.map((s) => s.from + s.dur).filter((edge) => edge > 0).sort((a, b) => a - b)[0] ?? 0

/** Each video with a link group against its audio partner, in seconds; within half a frame passes. */
function syncPairs(items, fps) {
  const seconds = (item) => ({
    start: Number((item.from / fps).toFixed(4)),
    duration: Number((item.durationInFrames / fps).toFixed(4)),
    sourceStart: Number(((item.sourceStart ?? 0) / (item.sourceFps ?? fps)).toFixed(4)),
  })
  return items
    .filter((item) => item.type === 'video' && item.linkedGroupId)
    .map((video) => {
      const audio = items.find((item) => item.type === 'audio' && item.linkedGroupId === video.linkedGroupId)
      if (!audio) return { video: video.id, audio: null, ok: false }
      const v = seconds(video)
      const a = seconds(audio)
      const tolerance = 0.5 / fps
      const ok = ['start', 'duration', 'sourceStart'].every((key) => Math.abs(v[key] - a[key]) <= tolerance)
      return { video: v, audio: a, track: audio.trackId, ok }
    })
}

/** Text with every occurrence of the secrets (and their JSON-escaped forms) replaced. */
function scrubber(secrets) {
  const pairs = secrets
    .filter(([secret]) => secret && secret.length >= 4)
    .flatMap(([secret, mask]) => [[secret, mask], [JSON.stringify(secret).slice(1, -1), mask]])
    .sort((a, b) => b[0].length - a[0].length)
  const text = (value) => pairs.reduce((out, [secret, mask]) => out.split(secret).join(mask), value)
  return {
    text,
    value: (value) => (value === undefined ? undefined : JSON.parse(text(JSON.stringify(value)))),
    leaks: (value) => pairs.filter(([secret]) => JSON.stringify(value).includes(secret)).length,
  }
}

async function run() {
  const { outDir, screensDir, clipEnv } = parseArgs(process.argv.slice(2))
  for (const dir of [outDir, screensDir]) fs.mkdirSync(dir, { recursive: true })
  if (!fs.existsSync(STANDALONE_MAIN)) throw new Error(`missing ${STANDALONE_MAIN}; build apps/standalone first`)
  const clipPath = clipEnv ? process.env[clipEnv] : null
  if (clipEnv && (!clipPath || !fs.existsSync(clipPath))) throw new Error(`--clip-env ${clipEnv}: the variable must name an existing media file`)
  const scrub = scrubber(
    clipPath
      ? [
          [clipPath, '<clip>'],
          [path.dirname(clipPath), '<clip-dir>'],
          [path.basename(clipPath), '<clip-name>'],
          [path.basename(clipPath, path.extname(clipPath)), '<clip-stem>'],
        ].filter(([secret]) => secret.length >= 4)
      : [],
  )

  const workspace = path.join(outDir, 'workspace')
  const userData = path.join(outDir, 'user-data')
  const cacheDir = path.join(outDir, 'cache')
  const mediaDir = path.join(outDir, 'media')
  for (const dir of [workspace, userData, cacheDir, mediaDir]) fs.mkdirSync(dir, { recursive: true })

  const summary = { mode: clipEnv ? 'clip' : 'fixture', checks: [], knownIssues: [], perfGates: [], measurements: {}, screenshots: [] }
  const check = (name, ok, detail) => {
    summary.checks.push({ name, ok: Boolean(ok), detail: scrub.value(detail) })
    console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail === undefined ? '' : ` ${scrub.text(JSON.stringify(detail))}`}`)
  }
  /** `pass` null: the run could not measure the gate (the detail says why). */
  const perfGate = (name, pass, detail) => {
    const verdict = pass === null ? 'NOT MEASURED' : pass ? 'PASS' : 'FAIL'
    summary.perfGates.push({ name, verdict, detail: scrub.value(detail) })
    console.log(`PERF ${verdict} ${name} ${scrub.text(JSON.stringify(detail))}`)
  }
  let clip = null
  let projectFile
  let refusedFile = null
  if (clipEnv) {
    const probe = probeMedia(clipPath)
    const rate = probeRate(probe)
    const fileName = `clip-source${path.extname(clipPath).toLowerCase() || '.mp4'}`
    clip = {
      rate,
      fileName,
      width: probe.width,
      height: probe.height,
      codec: probe.codec,
      bitDepth: probe.bitDepth,
      durationSeconds: probe.durationSeconds,
      frames: Math.round(probe.durationSeconds * rate),
      hasAudio: probe.audioSampleRate != null,
    }
    const avClip = buildAvClip(mediaDir, rate)
    projectFile = writeWorkspace(workspace, {
      media: [
        { id: 'clip4k', metadata: probedMetadata({ id: 'clip4k', file: clipPath, fileName, probe }) },
        { id: 'clipav', metadata: probedMetadata({ id: 'clipav', file: avClip, fileName: 'av-clip.mp4', probe: probeMedia(avClip) }) },
      ],
      metadata: { width: probe.width, height: probe.height, fps: rate },
      items: [],
    })
    summary.clip = { env: clipEnv, ...clip, rate: Number(rate.toFixed(5)) }
  } else {
    const fixtureCopy = path.join(mediaDir, 'testsrc2-256x144-30fps.mp4')
    fs.copyFileSync(FIXTURE, fixtureCopy)
    const avClip = buildAvClip(mediaDir)
    const audioOnlyFile = writeToneWav(path.join(mediaDir, 'audio-only.wav'), 2)
    projectFile = writeWorkspace(workspace, {
      media: [
        { id: 'clip0', metadata: mediaMetadata({ id: 'clip0', file: fixtureCopy, audio: false }) },
        { id: 'clipav', metadata: mediaMetadata({ id: 'clipav', file: avClip, audio: true }) },
        { id: 'clipaudio', metadata: audioMetadata({ id: 'clipaudio', file: audioOnlyFile, duration: 2 }) },
      ],
      metadata: { width: 640, height: 360, fps: FPS },
      items: [
        videoItem('clip-a', 0, 30, 0, 'Clip A'),
        videoItem('clip-b', 30, 30, 25, 'Clip B'),
        videoItem('clip-c', 60, 30, 10, 'Clip C'),
        videoItem('clip-d', 120, 30, 0, 'Clip D'),
        videoItem('clip-e', 150, 30, 20, 'Clip E'),
      ],
      transitions: [
        { id: 'tr-de', type: 'crossfade', presentation: 'fade', timing: 'linear', leftClipId: 'clip-d', rightClipId: 'clip-e', trackId: 'v1', durationInFrames: 10 },
      ],
    })
    refusedFile = writeWorkspace(workspace, {
      id: 'refused',
      name: 'Refused live',
      media: [
        { id: 'clip0', metadata: mediaMetadata({ id: 'clip0', file: fixtureCopy, audio: false }) },
        { id: 'clipav', metadata: mediaMetadata({ id: 'clipav', file: avClip, audio: true }) },
      ],
      metadata: { width: 640, height: 360, fps: FPS },
      items: [
        { ...videoItem('clip-r', 0, 30, 0, 'Clip R'), look: { id: 'bad-look', intensity: 'invalid' } },
        videoItem('clip-s', 30, 30, 20, 'Clip S'),
      ],
    })
  }

  const port = await freePort()
  const logPath = path.join(userData, 'logs', 'live.jsonl')
  const child = spawn(electronExe(), [STANDALONE_MAIN, `--remote-debugging-port=${port}`, '--disable-gpu-sandbox'], {
    env: runtimeEnv({ EDITOR_USER_DATA: userData, EDITOR_WORKSPACE: workspace, EDITOR_CACHE_DIR: cacheDir }),
    stdio: ['ignore', 'ignore', 'ignore'],
  })
  const events = (prefix, since = 0) => liveEvents(logPath).slice(since).filter((e) => String(e.ev ?? '').startsWith(prefix))
  const mark = () => liveEvents(logPath).length
  /** Engine counts from the first worker heartbeat after a quiet second. */
  const quietCounts = async (label) => {
    await sleep(1500)
    const t0 = Date.now()
    const beat = await waitFor(`heartbeat (${label})`, () =>
      liveEvents(logPath).filter((e) => e.ev === 'heartbeat' && Date.parse(e.ts) > t0 && e.d?.worker?.counts).at(-1),
    15000, 250).catch(() => null)
    return beat ? { ...beat.d.worker.counts, viewers: (beat.d.worker.viewers ?? []).map((v) => v.viewportKey), at: label } : { at: label, missing: true }
  }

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
    const shot = async (name) => {
      const file = path.join(screensDir, `ui-${name}.png`)
      summary.screenshots.push(path.basename(file))
      return cdp.capture(file)
    }

    const card = await waitFor('project card', () => rectOf(cdp, '[data-project-card][data-project-id="editorial"]'))
    const countsListStart = await quietCounts('project list before open')
    await cdp.click(card.x, card.y)
    await sleep(70)
    await cdp.click(card.x, card.y, 2)
    // Clip mode starts on an empty timeline, which the engine may refuse to open (checked below).
    await waitFor('editor ready', async () =>
      (clip || events('open.ok').length > 0) && (await cdp.eval(`Boolean(document.querySelector('[data-engine-preview]') && document.querySelector('[data-testid="program-time"]'))`)),
    60000)
    await sleep(800)
    if (clip) {
      // Outside what this check covers, so it is reported, not failed: the engine pads an empty
      // timeline to one second, which is no whole frame count at 59.94 fps, and then counts zero frames.
      await sleep(1500)
      const refusals = events('open.err').map((e) => e.d?.message)
      if (events('open.ok').length === 0) {
        const issue = { issue: `the engine refuses to open the empty project at ${summary.clip.rate} fps`, refusals: [...new Set(refusals)], attempts: refusals.length }
        summary.knownIssues.push(issue)
        console.log(`warn ${JSON.stringify(issue)}`)
      }
    }
    const countsEditorStart = await quietCounts('editor open, before the Source Monitor')
    const ctx = { cdp, check, perfGate, shot, events, mark, summary, clip, projectFile, scrub }
    if (clip) await runClipFlow(ctx)
    else await runFixtureFlow(ctx)

    summary.exceptions = [...cdp.exceptions]
    const firstCheck = mark()
    summary.windowErrors = liveEvents(logPath).filter((e) => ['window.error', 'window.unhandledrejection', 'crash'].includes(e.ev)).map((e) => e.d)
    summary.commandErrors = liveEvents(logPath).filter((e) => String(e.ev).includes('commandError')).map((e) => e.d)
    check('no renderer exceptions or window errors', summary.exceptions.length === 0 && summary.windowErrors.length === 0, { exceptions: summary.exceptions, windowErrors: summary.windowErrors })
    // A decoder the engine refuses still opens viewers and plays, but every picture is the offline slate.
    // The empty project's refusal is a known issue recorded above.
    summary.mediaErrors = liveEvents(logPath)
      .filter((e) => e.level === 'error' || /extraction failed/i.test(String(e.d?.message ?? '')))
      .filter((e) => !/a project of no frames/.test(String(e.d?.message ?? '')))
      .map((e) => ({ src: e.src, ev: e.ev, d: e.d }))
    check('media decodes without engine errors (no offline slates)', summary.mediaErrors.length === 0, summary.mediaErrors.slice(0, 3))
    // These two log engine errors on purpose (a killed worker, a refused project), so they run after the checks above.
    if (!clip) {
      await crashDuringRecovery(ctx)
      await refusedProject(ctx, refusedFile)
    }

    // Tear down to the matched state the run started from and compare the engine counts.
    const closeButton = await rectHere(cdp, 'button[aria-label="Close source monitor"]')
    if (closeButton) await cdp.click(closeButton.x, closeButton.y)
    const preview = await rectHere(cdp, '[data-engine-preview]')
    await cdp.mouse('mouseMoved', preview.x, preview.y)
    await cdp.key('k')
    const countsEditorEnd = await quietCounts('editor open, Source Monitor closed')
    await cdp.key('s', MOD_META)
    await sleep(500)
    const back = await rectHere(cdp, 'button:has(svg.lucide-arrow-left)')
    if (back) await cdp.click(back.x, back.y)
    const backOnList = await waitFor('project list', () => rectHere(cdp, '[data-project-card][data-project-id="editorial"]'), 15000).catch(() => null)
    const countsListEnd = backOnList ? await quietCounts('project list after closing the project') : { missing: true }
    summary.engineCounts = { listStart: countsListStart, editorStart: countsEditorStart, editorEnd: countsEditorEnd, listEnd: countsListEnd }
    const counted = (c) => ({ threads: c.threads, decoders: c.decoders, leases: c.leases })
    check(
      'engine counts (threads, decoders, leases) back at the project-list baseline after closing the project',
      backOnList && !countsListStart.missing && !countsListEnd.missing && JSON.stringify(counted(countsListStart)) === JSON.stringify(counted(countsListEnd)),
      { before: counted(countsListStart), after: counted(countsListEnd) },
    )
    // The steps after the first check, and the saves of teardown, must not raise either: only the worker crash the
    // driver causes is expected.
    summary.lateExceptions = cdp.exceptions.slice(summary.exceptions.length)
    summary.lateWindowErrors = liveEvents(logPath).slice(firstCheck).filter((e) => ['window.error', 'window.unhandledrejection'].includes(e.ev)).map((e) => e.d)
    check('no renderer exceptions or window errors after the first check (worker crash, refused project, saves on reopen, teardown)', summary.lateExceptions.length === 0 && summary.lateWindowErrors.length === 0, { exceptions: summary.lateExceptions, windowErrors: summary.lateWindowErrors })
    await cdp.eval('window.close()').catch(() => {})
    await waitFor('electron exit', () => child.exitCode !== null, 20000).catch(() => null)
    check('the app quits cleanly (exit code 0)', child.exitCode === 0, { exitCode: child.exitCode, signal: child.signalCode })
  } finally {
    cdp?.ws.close()
    if (child.exitCode === null) {
      try {
        process.kill(child.pid)
      } catch {}
    }
    const scrubbed = scrub.value(summary)
    if (clipPath && scrub.leaks(scrubbed) > 0) {
      scrubbed.checks.push({ name: 'summary carries no clip path or name', ok: false })
      console.log('FAIL summary carries no clip path or name')
    }
    fs.writeFileSync(path.join(outDir, 'summary.json'), JSON.stringify(scrubbed, null, 2))
  }
  const failed = summary.checks.filter((c) => !c.ok)
  const issues = summary.knownIssues.length > 0 ? ` (${summary.knownIssues.length} known issue(s) recorded, not failed)` : ''
  const verdicts = (v) => summary.perfGates.filter((g) => g.verdict === v).length
  const perf = summary.perfGates.length > 0 ? `; perf gates: ${verdicts('PASS')}/${summary.perfGates.length} PASS, ${verdicts('FAIL')} FAIL, ${verdicts('NOT MEASURED')} not measured (recorded, not failed)` : ''
  console.log(`${summary.checks.length - failed.length}/${summary.checks.length} checks passed${issues}${perf}; summary at ${path.join(outDir, 'summary.json')}`)
  if (failed.length > 0) process.exitCode = 1
}

/**
 * Kills the engine worker while the Source Monitor shows a clip and opens another clip while it recovers; then the
 * Source Monitor must show that clip's frames and the program play and seek.
 */
async function crashDuringRecovery(ctx) {
  const { cdp, check, events, mark, shot } = ctx
  await openInSource(ctx, 'clip0')
  const since = mark()
  const pid = events('worker.ready').at(-1)?.d?.pid
  check('engine worker pid read from live.jsonl before the kill', Number.isInteger(pid), { pid })
  if (!Number.isInteger(pid)) return
  process.kill(pid, 'SIGKILL')
  await openInSource(ctx, 'clipav')
  const recovered = await waitFor('worker recovery', () => events('worker.recovered', since).at(-1), 30000).catch(() => null)
  check('the engine worker recovers after a kill with a clip in the Source Monitor', recovered, recovered?.d ?? events('worker.', since).map((e) => e.ev))
  await sleep(1500)
  const png = await shot('crash-recovered')
  const stats = await pixelStats(cdp, png, { source: await rectHere(cdp, '[data-testid="source-monitor-picture"] canvas', '[data-testid="source-monitor-picture"]') })
  check('the clip opened during the recovery shows real frames in the Source Monitor', realFrame(stats.source), stats)
  const preview = await rectHere(cdp, '[data-engine-preview]')
  await cdp.mouse('mouseMoved', preview.x, preview.y)
  await ensureFrameMode(cdp, 'program-time')
  await cdp.key('home')
  const start = await settledFrame(cdp, 'program-time')
  await cdp.key('l')
  await sleep(1500)
  await cdp.key('k')
  const played = await settledFrame(cdp, 'program-time')
  await cdp.key('home')
  const sought = await settledFrame(cdp, 'program-time')
  check('after the recovery the program plays (L) and seeks (Home)', start === 0 && played > start && sought === 0, { start, played, sought })
}

/** A ripple of the end of `itemId` by `frames` with the trim edit tool; `durationFrames` sizes the zoom. */
async function rippleEndDrag(cdp, itemId, durationFrames, frames) {
  let rect = await rectOf(cdp, `[data-item-id="${itemId}"]`)
  for (let i = 0; i < 6 && rect.width / durationFrames < 8 && rect.width < 500; i++) {
    await cdp.mouse('mouseMoved', rect.x, rect.bottom + 20)
    await cdp.key('equal', MOD_META)
    await sleep(350)
    rect = await rectOf(cdp, `[data-item-id="${itemId}"]`)
  }
  const step = Math.max(1, Math.ceil(rect.width / durationFrames))
  const x = rect.right - 8
  const y = rect.bottom - 4
  await cdp.mouse('mouseMoved', x, rect.bottom + 20)
  await cdp.key('t')
  await sleep(150)
  await cdp.mouse('mouseMoved', x, y)
  await sleep(150)
  await cdp.mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount: 1 })
  const dir = Math.sign(frames)
  for (let i = 1; i <= Math.abs(frames) * 2; i++) {
    await cdp.mouse('mouseMoved', x + (dir * i * step) / 2, y, { button: 'left', buttons: 1 })
    await sleep(30)
  }
  await sleep(150)
  await cdp.mouse('mouseReleased', x + dir * Math.abs(frames) * step, y, { button: 'left', buttons: 0, clickCount: 1 })
  await sleep(400)
  await cdp.mouse('mouseMoved', x, rect.bottom + 20)
  await cdp.key('v')
  await sleep(150)
  return rect
}

/** Saves, goes back to the project list and opens project `id` there. */
async function switchProject(ctx, id) {
  const { cdp } = ctx
  const preview = await rectHere(cdp, '[data-engine-preview]')
  if (preview) await cdp.mouse('mouseMoved', preview.x, preview.y)
  await cdp.key('s', MOD_META)
  await sleep(500)
  const back = await rectHere(cdp, 'button:has(svg.lucide-arrow-left)')
  if (back) await cdp.click(back.x, back.y)
  const card = await waitFor(`project card ${id}`, () => rectHere(cdp, `[data-project-card][data-project-id="${id}"]`), 15000)
  await cdp.click(card.x, card.y)
  await sleep(70)
  await cdp.click(card.x, card.y, 2)
  await waitFor('editor ready', () => cdp.eval(`Boolean(document.querySelector('[data-engine-preview]') && document.querySelector('[data-testid="program-time"]'))`), 60000)
  await sleep(1500)
}

/**
 * The project with an invalid item property (`look.intensity`), which the engine's project reader refuses:
 * the notice, the refused ripple and insert, deleting the clip from the notice, then a ripple that survives save and reopen.
 */
async function refusedProject(ctx, refusedFile) {
  const { cdp, check, events, mark, shot } = ctx
  const notice = () => cdp.eval(`(() => {
    const el = document.querySelector('[data-testid="session-refusal-notice"]');
    return el ? { text: el.textContent, reason: el.querySelector('[data-testid="session-refusal-reason"]')?.textContent ?? null } : null;
  })()`)
  await switchProject(ctx, 'refused')
  const shown = await waitFor('refusal notice', notice, 15000).catch(() => null)
  await shot('refused-notice')
  check('a refused project shows the notice with the reader\'s reason and the clip it names', shown && /look\.intensity/.test(shown.reason ?? '') && /Clip R/.test(shown.reason ?? ''), shown)

  // The UI may run in any locale: a refusal is the new toast that carries the reader's own (English) reason.
  const refusalToast = async (label, action) => {
    const before = new Set(await toasts(cdp))
    const result = await action()
    const toast = await waitFor(label, async () => (await toasts(cdp)).find((t) => !before.has(t) && /`clip-r`.*look\.intensity/.test(t)), 5000).catch(() => null)
    return { result, toast }
  }
  const { result: clipS, toast: rippleToast } = await refusalToast('ripple refusal toast', () => rippleEndDrag(cdp, 'clip-s', 30, -4))
  const clipSAfter = await rectOf(cdp, '[data-item-id="clip-s"]')
  check('without a session a ripple drag is refused with the reason, and the clip is unchanged', rippleToast && Math.abs(clipSAfter.width - clipS.width) < 1, { toast: rippleToast, widthBefore: Math.round(clipS.width), widthAfter: Math.round(clipSAfter.width) })

  const picture = await openInSource(ctx, 'clip0')
  await cdp.click(picture.x, picture.y)
  await sleep(200)
  const { toast: insertToast } = await refusalToast('insert refusal toast', () => cdp.key('comma'))
  check('without a session an insert (,) is refused with the reason', insertToast, { toast: insertToast })

  const since = mark()
  const select = await cdp.eval(`(() => {
    // The notice's buttons: Select clip, and the dismiss X (the one with an aria-label).
    const b = [...document.querySelectorAll('[data-testid="session-refusal-notice"] button')].find((el) => !el.hasAttribute('aria-label'));
    if (!b) return null;
    const r = b.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  })()`)
  if (select) await cdp.click(select.x, select.y)
  await sleep(200)
  const timeline = await rectOf(cdp, '[data-item-id="clip-s"]')
  await cdp.mouse('mouseMoved', timeline.x, timeline.bottom + 20)
  await cdp.key('delete')
  const opened = await waitFor('session opens', async () => (!(await notice()) && events('open.ok', since).length > 0 ? true : null), 20000).catch(() => null)
  const items = opened ? ((await sessionDoc(cdp).catch(() => null))?.timeline.items.map(itemSummary) ?? null) : null
  check('deleting the reversed clip (selected from the notice) opens the session and clears the notice', select && opened && items && !items.some((i) => i.id === 'clip-r'), { selectButton: Boolean(select), opened: Boolean(opened), items })
  if (!opened) return

  const before = (await sessionDoc(cdp)).timeline.items.find((i) => i.id === 'clip-s')
  await rippleEndDrag(cdp, 'clip-s', 30, -4)
  const after = await waitFor('ripple applies', async () => {
    const item = (await sessionDoc(cdp)).timeline.items.find((i) => i.id === 'clip-s')
    return item && item.durationInFrames < before.durationInFrames ? item : null
  }, 10000).catch(() => null)
  check('once the session is open a ripple of Clip S applies', after, { before: before.durationInFrames, after: after?.durationInFrames ?? null })
  if (!after) return
  const saved = await saveAndRead(ctx, refusedFile)
  const savedS = saved.timeline.items.find((i) => i.id === 'clip-s')
  check('the ripple and the deletion are on disk after save', savedS?.durationInFrames === after.durationInFrames && !saved.timeline.items.some((i) => i.id === 'clip-r'), { saved: savedS?.durationInFrames ?? null, ids: saved.timeline.items.map((i) => i.id) })
  await switchProject(ctx, 'editorial')
  await switchProject(ctx, 'refused')
  // Only the refused project holds Clip S, so its session is the one read.
  const reopenedS = await waitFor('reopened session', async () => {
    if (await notice()) return null
    return (await sessionDoc(cdp).catch(() => null))?.timeline.items.find((i) => i.id === 'clip-s') ?? null
  }, 20000).catch(() => null)
  check('after reopening, the project opens with the ripple and no notice', reopenedS?.durationInFrames === after.durationInFrames && !(await notice()), { reopened: reopenedS?.durationInFrames ?? null })
}

/** Double-clicks a media card and waits for the native Source Monitor to attach to it. */
async function openInSource({ cdp, check, events, mark }, mediaId) {
  const since = mark()
  const mediaCard = await waitFor('media card', () => rectOf(cdp, `[data-media-id="${mediaId}"]`), 15000)
  await cdp.click(mediaCard.x, mediaCard.y)
  await sleep(60)
  await cdp.click(mediaCard.x, mediaCard.y, 2)
  const attached = await waitFor('source viewer attach', () => events('source_viewer.attach', since).at(-1), 20000).catch(() => null)
  check(`source viewer opens ${mediaId}`, attached, events('source_viewer.open', since).at(-1)?.d)
  const picture = await waitFor('source picture', () => rectOf(cdp, '[data-testid="source-monitor-picture"]'), 10000)
  await sleep(500)
  return picture
}

/** Whether keyboard focus is inside the Source Monitor, where its I and O keys are handled. */
function sourceHasFocus(cdp) {
  return cdp.eval(`Boolean(document.querySelector('[data-testid="source-monitor-picture"]')?.closest('[tabindex="-1"]')?.contains(document.activeElement))`)
}

/**
 * Marks In with the I key at `fraction` of the source seek bar, then steps `span - 1` frames with the
 * Right arrow and marks Out with O (the Out mark includes its frame), reading each mark from the frame
 * readout. Stepping keeps the pointer off the In handle that appears next to the clicked point.
 */
async function markSpan({ cdp, check }, fraction, span, frames) {
  const picture = await rectHere(cdp, '[data-testid="source-monitor-picture"]')
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  const before = await readFrame(cdp, 'source-monitor-time')
  const rect = await rectHere(cdp, '[data-testid="source-monitor-seek-bar"]')
  await cdp.click(rect.left + fraction * rect.width, rect.y)
  await waitFor('source seek', async () => (await readFrame(cdp, 'source-monitor-time')) !== before, 5000).catch(() => null)
  const markIn = await settledFrame(cdp, 'source-monitor-time')
  const focusIn = await sourceHasFocus(cdp)
  await cdp.key('i')
  await sleep(150)
  const steps = Math.max(1, Math.min(span - 1, frames - 1 - markIn))
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  for (let i = 0; i < steps; i++) await cdp.key('right')
  const target = markIn + steps
  await waitFor('source steps', async () => (await readFrame(cdp, 'source-monitor-time')) === target, 15000).catch(() => null)
  const markOut = await settledFrame(cdp, 'source-monitor-time')
  const focusOut = await sourceHasFocus(cdp)
  await cdp.key('o')
  await sleep(150)
  const timeline = (await sessionDoc(cdp)).timeline
  const marks = { in: markIn, out: markOut, span: markOut - markIn + 1 }
  check(
    `source marks ${markIn}-${markOut} set with I/O in the Source Monitor, Out ${steps} Right-arrow frames after In (timeline In/Out untouched)`,
    focusIn && focusOut && markIn !== null && markOut === target && timeline.inPoint == null && timeline.outPoint == null,
    { ...marks, steps, focusIn, focusOut, timelineIn: timeline.inPoint ?? null, timelineOut: timeline.outPoint ?? null },
  )
  return marks
}

/** Parks the program playhead at the start, the end or the first cut with Home, End and Down. */
async function parkProgram(cdp, at) {
  const preview = await rectHere(cdp, '[data-engine-preview]')
  await cdp.mouse('mouseMoved', preview.x, preview.y)
  await sleep(80)
  if (at === 'end') await cdp.key('end')
  else {
    await cdp.key('home')
    if (at === 'first-cut') {
      await sleep(100)
      await cdp.key('down')
    }
  }
  await sleep(250)
  return settledFrame(cdp, 'program-time', 3000)
}

/** Waits for the V1 track to change from `before`; returns the session items. */
async function v1Changed(cdp, before, timeoutMs = 15000) {
  return waitFor('V1 change', async () => {
    const items = (await sessionDoc(cdp)).timeline.items
    return sameSegments(v1Segments(items), before) ? null : items
  }, timeoutMs).catch(() => null)
}

/** Saves with Cmd+S and returns the project read back from disk. */
async function saveAndRead({ cdp }, projectFile) {
  const before = fs.statSync(projectFile).mtimeMs
  const preview = await rectHere(cdp, '[data-engine-preview]')
  await cdp.mouse('mouseMoved', preview.x, preview.y)
  await cdp.key('s', MOD_META)
  await waitFor('project saved', () => fs.statSync(projectFile).mtimeMs > before, 10000).catch(() => null)
  await sleep(300)
  return JSON.parse(fs.readFileSync(projectFile, 'utf8'))
}

/**
 * Holds a trim gesture still for a full-page capture and measures both 2-up canvases from it.
 * Returns the overlay description and the pixel statistics.
 */
async function capture2up(ctx, kind, shotName) {
  const { cdp, shot } = ctx
  const ready = await waitFor(`2-up ${kind}`, () => cdp.eval(`(() => {
    const root = document.querySelector('[data-trim-preview="${kind}"]');
    if (!root || root.querySelector('[data-trim-preview-empty]')) return false;
    const sides = [...root.querySelectorAll('[data-trim-preview-side]')];
    return sides.length === 2 && sides.every((el) => el.dataset.viewerState === 'open' && Number(el.dataset.presentedCount ?? 0) > 0);
  })()`), 8000).catch(() => false)
  await sleep(250)
  const png = await shot(shotName)
  const rects = {
    outgoing: await rectHere(cdp, '[data-trim-preview-side="outgoing"] canvas', '[data-trim-preview-side]'),
    incoming: await rectHere(cdp, '[data-trim-preview-side="incoming"] canvas', '[data-trim-preview-side]'),
  }
  const pixels = await pixelStats(cdp, png, rects)
  const overlay = await cdp.eval(`(() => {
    const root = document.querySelector('[data-trim-preview]');
    if (!root) return null;
    return { kind: root.dataset.trimPreview, sides: [...root.querySelectorAll('[data-trim-preview-side]')].map((el) => ({ side: el.dataset.trimPreviewSide, key: el.dataset.viewerKey, state: el.dataset.viewerState, presented: Number(el.dataset.presentedCount ?? 0), frame: el.dataset.presentedFrame, label: el.querySelector('[data-trim-preview-label]')?.textContent, timecode: el.querySelector('[data-trim-preview-timecode]')?.textContent, sourceFrame: el.querySelector('[data-trim-preview-timecode]')?.dataset.sourceFrame, empty: el.querySelector('[data-trim-preview-empty]')?.dataset.trimPreviewEmpty })) };
  })()`)
  return { ready, overlay, pixels, ok: Boolean(ready) && overlay?.kind === kind && realFrame(pixels.outgoing) && realFrame(pixels.incoming) }
}

/**
 * Ripple end, ripple start, roll, slip and slide on `midId` (neighbours `leftId` and `rightId`):
 * each drag moves inward, holds for the 2-up capture and returns to where it started before release.
 */
async function trimTour(ctx, { leftId, midId, rightId }) {
  const { cdp, check, summary } = ctx
  const docItems = async () => (await sessionDoc(cdp)).timeline.items.map(itemSummary)
  const before = await docItems()
  const midItem = before.find((i) => i.id === midId)
  const frames = midItem.to - midItem.from
  // Zoom in around the middle clip until a frame spans 8 px, so a 4-frame drag clears the snap distance
  // (zoom to fit spans at least 10 s and leaves this short timeline at under 3 px a frame).
  let mid = await rectOf(cdp, `[data-item-id="${midId}"]`)
  for (let i = 0; i < 6 && mid.width / frames < 8 && mid.width < 500; i++) {
    await cdp.mouse('mouseMoved', mid.x, mid.bottom + 20)
    await cdp.key('equal', MOD_META)
    await sleep(350)
    mid = await rectOf(cdp, `[data-item-id="${midId}"]`)
  }
  const left = await rectHere(cdp, `[data-item-id="${leftId}"]`)
  const pxPerFrame = mid.width / frames
  summary.measurements.twoUpTourPxPerFrame = Number(pxPerFrame.toFixed(2))
  const step = Math.max(1, Math.ceil(pxPerFrame))
  const edgeY = mid.bottom - 4
  // The trim edit tool (T) ripples from 4-12 px inside an edge and slips or slides from the body (the
  // label row slides); with the select tool Alt rolls within 2 px of a shared edge.
  const gestures = [
    { name: 'roll', kind: 'roll', tool: 'v', x: left.right - Math.min(2, pxPerFrame / 2), y: edgeY, mods: MOD_ALT, frames: -4 },
    { name: 'ripple-end', kind: 'ripple', tool: 't', x: mid.right - 8, y: edgeY, mods: 0, frames: -4 },
    { name: 'ripple-start', kind: 'ripple', tool: 't', x: mid.left + 8, y: edgeY, mods: 0, frames: 4 },
    { name: 'slip', kind: 'slip', tool: 't', x: mid.x, y: mid.top + mid.height * 0.75, mods: 0, frames: 4 },
    { name: 'slide', kind: 'slide', tool: 't', x: mid.x, y: mid.top + 5, mods: 0, frames: 4 },
  ]
  summary.measurements.twoUpTour = {}
  let tool = 'v'
  for (const g of gestures) {
    if (g.tool !== tool) {
      // T toggles between the trim edit tool and select; V always selects.
      await cdp.mouse('mouseMoved', g.x, mid.bottom + 20)
      await cdp.key(g.tool)
      await sleep(150)
      tool = g.tool
    }
    await cdp.mouse('mouseMoved', g.x, g.y, { modifiers: g.mods })
    await sleep(150)
    await cdp.mouse('mousePressed', g.x, g.y, { button: 'left', buttons: 1, clickCount: 1, modifiers: g.mods })
    const dir = Math.sign(g.frames)
    for (let i = 1; i <= Math.abs(g.frames) * 2; i++) {
      await cdp.mouse('mouseMoved', g.x + (dir * i * step) / 2, g.y, { button: 'left', buttons: 1, modifiers: g.mods })
      await sleep(30)
    }
    const result = await capture2up(ctx, g.kind, `2up-${g.name}`)
    for (let i = Math.abs(g.frames) * 2 - 1; i >= 0; i--) {
      await cdp.mouse('mouseMoved', g.x + (dir * i * step) / 2, g.y, { button: 'left', buttons: 1, modifiers: g.mods })
      await sleep(30)
    }
    await sleep(150)
    await cdp.mouse('mouseReleased', g.x, g.y, { button: 'left', buttons: 0, clickCount: 1, modifiers: g.mods })
    await sleep(400)
    const after = await docItems()
    const closed = !(await cdp.eval(`Boolean(document.querySelector('[data-trim-preview]'))`))
    summary.measurements.twoUpTour[g.name] = { overlay: result.overlay, pixels: result.pixels }
    check(`2-up ${g.name}: ${g.kind} overlay, both canvases hold real frames in one full-page capture`, result.ok, { kind: result.overlay?.kind, pixels: result.pixels, sides: result.overlay?.sides?.map((s) => `${s.side}:${s.label}@${s.sourceFrame}`) })
    check(`2-up ${g.name}: released where it started, the timeline is unchanged and the 2-up closes`, JSON.stringify(after) === JSON.stringify(before) && closed, JSON.stringify(after) === JSON.stringify(before) ? { closed } : { before, after })
  }
  if (tool !== 'v') {
    await cdp.mouse('mouseMoved', mid.x, mid.bottom + 20)
    await cdp.key('v')
    await sleep(150)
  }

  // Probe, not a check: Shift held before the press (as a person does it) and a drag 4-12 px inside
  // the end edge with the select tool. Records which edit the drag becomes after its first move.
  await cdp.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', key: 'Shift', code: 'ShiftLeft', windowsVirtualKeyCode: 16, nativeVirtualKeyCode: 16, modifiers: MOD_SHIFT })
  const px = mid.right - 8
  await cdp.mouse('mouseMoved', px, edgeY, { modifiers: MOD_SHIFT })
  await sleep(150)
  await cdp.mouse('mousePressed', px, edgeY, { button: 'left', buttons: 1, clickCount: 1, modifiers: MOD_SHIFT })
  for (let i = 1; i <= 8; i++) {
    await cdp.mouse('mouseMoved', px - (i * step) / 2, edgeY, { button: 'left', buttons: 1, modifiers: MOD_SHIFT })
    await sleep(30)
  }
  await sleep(300)
  const shiftProbe = await cdp.eval(`(() => {
    const root = document.querySelector('[data-trim-preview]');
    const c = document.querySelector('[data-item-id="${rightId}"]')?.getBoundingClientRect();
    return { overlay: root?.dataset.trimPreview ?? null, nextClipLeft: c ? Math.round(c.left) : null };
  })()`)
  for (let i = 7; i >= 0; i--) {
    await cdp.mouse('mouseMoved', px - (i * step) / 2, edgeY, { button: 'left', buttons: 1, modifiers: MOD_SHIFT })
    await sleep(30)
  }
  await cdp.mouse('mouseReleased', px, edgeY, { button: 'left', buttons: 0, clickCount: 1, modifiers: MOD_SHIFT })
  await cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Shift', code: 'ShiftLeft', windowsVirtualKeyCode: 16, nativeVirtualKeyCode: 16, modifiers: 0 })
  await sleep(300)
  const afterProbe = await docItems()
  summary.measurements.selectToolShiftRipple = {
    ...shiftProbe,
    nextClipLeftAtRest: Math.round((await rectHere(cdp, `[data-item-id="${rightId}"]`))?.left ?? 0),
    timelineUnchanged: JSON.stringify(afterProbe) === JSON.stringify(before),
  }
}

/** Frames each 2-up half must present in every second of a drag. */
const TWO_UP_MIN_FPS = 50
const POINTER_HZ = 90
/** Seconds each 2-up leg moves the edit once both halves are open. */
const LEG_SECONDS = 3
/** Frames a ramp leg may move: its measured seconds of pointer moves, plus a second for the halves to open. */
const RAMP_FRAMES = (LEG_SECONDS + 1) * POINTER_HZ
/** The longest one-way run of a sawtooth leg: one second of pointer moves. */
const SAWTOOTH_FRAMES = POINTER_HZ
const TWO_UP_SIDE_KEYS = { outgoing: 'trim-out', incoming: 'trim-in' }

/** Whether both 2-up halves are open and, per half, the frames presented so far and the source frame it shows, at renderer time `t`. */
const TWO_UP_STATE = `(() => {
  const sides = [...document.querySelectorAll('[data-trim-preview-side]')];
  const source = (el) => { const v = el.querySelector('[data-trim-preview-timecode]')?.dataset.sourceFrame; return v === undefined ? null : Number(v); };
  return { t: performance.now(), open: sides.length === 2 && sides.every((el) => el.dataset.viewerState === 'open'),
    presented: Object.fromEntries(sides.map((el) => [el.dataset.trimPreviewSide, Number(el.dataset.presentedCount ?? 0)])),
    source: Object.fromEntries(sides.map((el) => [el.dataset.trimPreviewSide, source(el)])) };
})()`

/**
 * One 2-up leg, one drag: presses at (`x`, `y`) with `mods` and moves the edit one frame per pointer move at 90 Hz,
 * `dir` (+1 right, -1 left) away from the press, until LEG_SECONDS after both halves open. The leg moves from the press
 * on, so the viewers never sit still long enough to warm their caches. A ramp stops at `limit` frames and shows a fresh
 * frame on every move; a sawtooth (`wrap`), for edits too short for a ramp, jumps back to the press point every `limit`
 * frames and revisits frames. With `stepEvery` above 1 the edit moves a frame every `stepEvery` pointer moves instead,
 * so a ramp the visible timeline cuts short still moves for the whole leg, at a lower target rate. Moves are sent
 * without waiting for the previous one, so the input rate does not cap the measured frame rate. Each half's presented
 * count and source frame are read once a second from the moment both halves are open; `home` is the source frame at the
 * press point, read once the pointer is back there. Releases at the press point.
 */
async function leg2up(cdp, { x, y, mods, pxPerFrame, dir, limit, wrap, stepEvery = 1 }) {
  const held = { button: 'left', buttons: 1, modifiers: mods }
  const moveTo = (offset) => cdp.mouse('mouseMoved', x + dir * offset * pxPerFrame, y, held)
  await cdp.mouse('mouseMoved', x, y, { modifiers: mods })
  await sleep(150)
  await cdp.mouse('mousePressed', x, y, { ...held, clickCount: 1 })
  const t0 = Date.now()
  const reads = []
  const sent = []
  let opened = false
  let nextRead = t0
  let offset = 0
  let reached = 0
  for (let tick = 1; ; tick++) {
    const now = Date.now()
    if (opened ? reads.length > LEG_SECONDS : now - t0 > 10000) break
    if (tick % stepEvery === 0) offset = offset < limit ? offset + 1 : wrap ? 0 : limit
    reached = Math.max(reached, offset)
    sent.push(moveTo(offset))
    if (now >= nextRead) {
      const state = await cdp.eval(TWO_UP_STATE)
      if (!opened && state.open) {
        opened = true
        nextRead = Date.now()
      }
      if (opened) {
        reads.push(state)
        nextRead += 1000
      } else {
        nextRead = Date.now() + 100
      }
    }
    await sleep(Math.max(0, t0 + (tick * 1000) / POINTER_HZ - Date.now()))
  }
  const elapsed = (Date.now() - t0) / 1000
  await Promise.all(sent)
  await moveTo(0)
  await sleep(200)
  const home = (await cdp.eval(TWO_UP_STATE)).source
  await sleep(150)
  await cdp.mouse('mouseReleased', x, y, { button: 'left', buttons: 0, clickCount: 1, modifiers: mods })
  const intervals = reads.slice(0, -1).map((read, i) => {
    const next = reads[i + 1]
    const seconds = (next.t - read.t) / 1000
    return Object.fromEntries(Object.keys(TWO_UP_SIDE_KEYS).map((side) => [side, Number(((next.presented[side] - read.presented[side]) / seconds).toFixed(1))]))
  })
  return { opened, reads, intervals, home, reached, limitReached: !wrap && reached >= limit, pointerMovesPerSecond: Number((sent.length / elapsed).toFixed(1)), targetsPerSecond: Number((POINTER_HZ / stepEvery).toFixed(1)) }
}

/**
 * Runs a 2-up leg (see leg2up) and checks it: every second presents >= TWO_UP_MIN_FPS on both halves, each half's
 * source frame moves `direction` from the press point (backward: earlier frames), and the release leaves the
 * timeline unchanged and closes the 2-up. Each leg opens its own viewers, so the frames their worker delivered and
 * main forwarded (from the viewer.close events in live.jsonl) and the preload's stale drops count that leg alone.
 */
async function twoUpLeg(ctx, { edit, direction, ...leg }) {
  const { cdp, check, perfGate, summary, events, mark } = ctx
  const timeline = async () => JSON.stringify((await sessionDoc(cdp)).timeline.items.map(itemSummary))
  const before = await timeline()
  const since = mark()
  const run = await leg2up(cdp, leg)
  await sleep(500)
  const after = await timeline()
  const closed = !(await cdp.eval(`Boolean(document.querySelector('[data-trim-preview]'))`))
  const keys = Object.values(TWO_UP_SIDE_KEYS)
  const closes = (await waitFor('2-up viewers closed', () => {
    const found = events('viewer.close', since).filter((e) => keys.includes(e.d?.viewportKey))
    return found.length >= keys.length ? found : null
  }, 5000).catch(() => null)) ?? events('viewer.close', since).filter((e) => keys.includes(e.d?.viewportKey))
  const stale = events('preload.viewer_stale_frame_drop', since)
  const sessions = Object.fromEntries(Object.entries(TWO_UP_SIDE_KEYS).map(([side, key]) => {
    const close = closes.filter((e) => e.d.viewportKey === key).at(-1)?.d
    return [side, {
      generation: close?.generation ?? null,
      workerDelivered: close?.closedReport?.framesDelivered ?? null,
      mainForwarded: close?.framesDelivered ?? null,
      preloadDroppedStale: stale.filter((e) => e.d?.viewportKey === key).reduce((sum, e) => sum + Number(e.d?.count ?? 0), 0),
    }]
  }))
  const sign = direction === 'backward' ? -1 : 1
  const moved = Object.fromEntries(Object.keys(TWO_UP_SIDE_KEYS).map((side) => {
    const home = run.home?.[side]
    const seen = run.reads.map((r) => r.source?.[side])
    return [side, home != null && seen.length > 0 && seen.every((s) => s != null && sign * (s - home) >= 0) && seen.some((s) => sign * (s - home) > 0)]
  }))
  const record = {
    edit,
    direction,
    pointer: leg.dir > 0 ? 'right' : 'left',
    shape: leg.wrap ? 'sawtooth' : 'ramp',
    frames: leg.limit,
    reached: run.reached,
    limitReached: run.limitReached,
    pxPerFrame: Number(leg.pxPerFrame.toFixed(2)),
    pointerHz: POINTER_HZ,
    pointerMovesPerSecond: run.pointerMovesPerSecond,
    targetsPerSecond: run.targetsPerSecond,
    opened: run.opened,
    perSecond: run.intervals,
    home: run.home,
    sourceFrames: run.reads.map((r) => r.source),
    sessions,
  }
  ;(summary.measurements.twoUpLegs ??= []).push(record)
  const everySecond = run.opened && run.intervals.length === LEG_SECONDS
  check(
    `2-up ${edit} ${direction} drag: both halves present frames in every second and move the drag's way`,
    everySecond && run.intervals.every((fps) => fps.outgoing > 0 && fps.incoming > 0) && moved.outgoing && moved.incoming && !run.limitReached,
    { shape: record.shape, frames: record.frames, perSecond: run.intervals, moved, limitReached: run.limitReached, sessions },
  )
  // Below TWO_UP_MIN_FPS targets a second the gate cannot pass, but a second that shows fewer frames than it was
  // given targets (one frame of slack) still fails it.
  const everySecondAtLeast = (fps) => everySecond && run.intervals.every((s) => s.outgoing >= fps && s.incoming >= fps)
  perfGate(
    `2-up ${edit} ${direction} drag: both halves present >= ${TWO_UP_MIN_FPS} fps in every second`,
    run.targetsPerSecond < TWO_UP_MIN_FPS ? (everySecondAtLeast(run.targetsPerSecond - 1) ? null : false) : everySecondAtLeast(TWO_UP_MIN_FPS),
    { shape: record.shape, frames: record.frames, targetsPerSecond: run.targetsPerSecond, perSecond: run.intervals },
  )
  check(`2-up ${edit} ${direction} drag: released at the press point, the timeline is unchanged and the 2-up closes`, after === before && closed, after === before ? { closed } : { before: JSON.parse(before), after: JSON.parse(after) })
  return record
}

/**
 * With `legs`, a backward then a forward sawtooth roll leg on the cut between `left` and `right` (see twoUpLeg); then
 * Alt+drags the cut `framesLeft` frames left, captures the 2-up and releases. Returns the rolled pair or null.
 */
async function rollWith2up(ctx, left, right, { shotName, framesLeft = 4, legs }) {
  const { cdp, check } = ctx
  const leftRect = await rectOf(cdp, `[data-item-id="${left.id}"]`)
  const pxPerFrame = leftRect.width / left.durationInFrames
  const edgeX = leftRect.right - Math.min(2, pxPerFrame / 2)
  // Bottom edge: the top corners hold the fade handles.
  const y = leftRect.bottom - 4
  const stepPx = Math.max(1, Math.ceil(pxPerFrame))
  if (legs) {
    // How far the roll can go each way (a clip keeps one frame; the other needs the source handle), less a margin
    // of at least 16 px so a leg never reaches a neighbouring cut it could snap to.
    const margin = Math.max(6, Math.ceil(16 / pxPerFrame))
    const back = Math.min(SAWTOOTH_FRAMES, left.durationInFrames - 1 - margin, (right.sourceStart ?? 0) - margin)
    const tail = left.sourceDuration != null && left.sourceEnd != null ? left.sourceDuration - left.sourceEnd : Infinity
    const forward = Math.min(SAWTOOTH_FRAMES, right.durationInFrames - 1 - margin, tail - margin)
    const at = { x: edgeX, y, mods: MOD_ALT, pxPerFrame, wrap: true }
    await twoUpLeg(ctx, { edit: 'roll', direction: 'backward', ...at, dir: -1, limit: back })
    await twoUpLeg(ctx, { edit: 'roll', direction: 'forward', ...at, dir: 1, limit: forward })
  }
  await cdp.mouse('mouseMoved', edgeX, y, { modifiers: MOD_ALT })
  await sleep(150)
  await cdp.mouse('mousePressed', edgeX, y, { button: 'left', buttons: 1, clickCount: 1, modifiers: MOD_ALT })
  for (let i = 1; i <= framesLeft; i++) {
    await cdp.mouse('mouseMoved', edgeX - i * stepPx, y, { button: 'left', buttons: 1, modifiers: MOD_ALT })
    await sleep(30)
  }
  const held = await capture2up(ctx, 'roll', shotName)
  check('roll 2-up: both canvases hold real frames in one full-page capture, trim-out | trim-in labelled', held.ok && held.overlay.sides.every((s) => s.label && s.timecode), { pixels: held.pixels, sides: held.overlay?.sides?.map((s) => `${s.side}:${s.label}@${s.sourceFrame}`) })
  await sleep(300)
  await cdp.mouse('mouseReleased', edgeX - framesLeft * stepPx, y, { button: 'left', buttons: 0, clickCount: 1, modifiers: MOD_ALT })
  const rolled = await waitFor('roll applied', async () => {
    const items = (await sessionDoc(cdp)).timeline.items
    const l = items.find((i) => i.id === left.id)
    const r = items.find((i) => i.id === right.id)
    return l && r && l.durationInFrames !== left.durationInFrames ? [l, r] : null
  }, 8000).catch(() => null)
  const cut = left.from + left.durationInFrames
  check(
    'roll commits through the session: the cut point moves left, the pair keeps its length and source sync',
    rolled &&
      rolled[0].from + rolled[0].durationInFrames === rolled[1].from &&
      rolled[1].from < cut &&
      rolled[0].durationInFrames + rolled[1].durationInFrames === left.durationInFrames + right.durationInFrames &&
      rolled[1].sourceStart - right.sourceStart === rolled[1].from - cut,
    { before: [left, right].map(itemSummary), after: rolled?.map(itemSummary) },
  )
  await sleep(400)
  check('2-up closes at drag end', !(await cdp.eval(`Boolean(document.querySelector('[data-trim-preview]'))`)))
  return rolled ? { cut, delta: rolled[1].from - cut, items: rolled } : null
}

/**
 * A backward then a forward ramp slip leg (see twoUpLeg) with the trim edit tool on whichever of `items` sits nearest
 * the middle of the timeline among those with RAMP_FRAMES of source handle at both ends. A slip moves both 2-up
 * halves over fresh frames for as long as the handles last, so neither leg revisits a frame; dragging right shows
 * earlier source frames, so the backward leg goes right.
 */
async function slipLegs(ctx, items) {
  const { cdp, check, summary } = ctx
  const view = await cdp.eval(`(() => {
    const el = document.querySelector('[data-item-id]');
    let sc = el?.parentElement;
    while (sc && !(sc.scrollWidth > sc.clientWidth + 1 && /(auto|scroll)/.test(getComputedStyle(sc).overflowX))) sc = sc.parentElement;
    const box = (sc ?? document.documentElement).getBoundingClientRect();
    return { left: Math.max(0, box.left), right: Math.min(window.innerWidth, box.right) };
  })()`)
  const handles = (item) => ({ head: item.sourceStart ?? 0, tail: item.sourceDuration != null && item.sourceEnd != null ? item.sourceDuration - item.sourceEnd : 0 })
  const middle = (view.left + view.right) / 2
  const placed = []
  for (const item of items.filter((i) => Math.min(handles(i).head, handles(i).tail) > RAMP_FRAMES)) {
    const rect = await rectHere(cdp, `[data-item-id="${item.id}"]`)
    if (rect && rect.left > view.left && rect.right < view.right) placed.push({ item, rect })
  }
  placed.sort((a, b) => Math.abs(a.rect.x - middle) - Math.abs(b.rect.x - middle))
  const pick = placed[0]
  check(`found a clip cut with ${RAMP_FRAMES} frames of source handle at both ends to slip`, pick, pick ? { item: itemSummary(pick.item), handles: handles(pick.item) } : { items: items.map((i) => ({ ...itemSummary(i), handles: handles(i) })) })
  if (!pick) return
  const { item } = pick
  // Scroll the clip to the middle of the timeline and press its body there, so both ramps get the same room.
  await cdp.eval(`(() => {
    const el = document.querySelector('[data-item-id="${item.id}"]');
    let sc = el?.parentElement;
    while (sc && !(sc.scrollWidth > sc.clientWidth + 1 && /(auto|scroll)/.test(getComputedStyle(sc).overflowX))) sc = sc.parentElement;
    if (!sc) return;
    const r = el.getBoundingClientRect();
    sc.scrollLeft += r.left + r.width / 2 - ${middle};
  })()`)
  await sleep(300)
  const rect = await rectHere(cdp, `[data-item-id="${item.id}"]`)
  const pxPerFrame = item.durationInFrames > 0 ? rect.width / item.durationInFrames : 1
  const x = Math.min(Math.max(middle, rect.left + 4), rect.right - 4)
  const y = rect.top + rect.height * 0.75
  // Each ramp stops short of the source handle and 24 px short of the timeline's visible edge.
  const room = { right: Math.floor((view.right - 24 - x) / pxPerFrame), left: Math.floor((x - view.left - 24) / pxPerFrame) }
  const { head, tail } = handles(item)
  summary.measurements.twoUpSlip = { item: itemSummary(item), handles: { head, tail }, room, pressX: Math.round(x), view, pxPerFrame: Number(pxPerFrame.toFixed(2)) }
  await cdp.mouse('mouseMoved', x, rect.bottom + 20)
  await cdp.key('t')
  await sleep(150)
  const at = { x, y, mods: 0, pxPerFrame, wrap: false }
  // A ramp too short to last LEG_SECONDS at a frame per pointer move moves a frame every few moves instead.
  const ramp = (limit) => ({ limit, stepEvery: limit >= LEG_SECONDS * POINTER_HZ ? 1 : Math.ceil(RAMP_FRAMES / Math.max(1, limit)) })
  await twoUpLeg(ctx, { edit: 'slip', direction: 'backward', ...at, dir: 1, ...ramp(Math.min(RAMP_FRAMES, head - 1, room.right)) })
  await twoUpLeg(ctx, { edit: 'slip', direction: 'forward', ...at, dir: -1, ...ramp(Math.min(RAMP_FRAMES, tail - 1, room.left)) })
  await cdp.mouse('mouseMoved', x, rect.bottom + 20)
  await cdp.key('v')
  await sleep(150)
}

/**
 * Presses `keys` one by one over a monitor, sampling its frame readout and telemetry after each:
 * the per-step record behind the shuttle note.
 */
async function shuttleSteps(ctx, { hover, keys, telemetry, timeTestId, holdMs }) {
  const { cdp, events, mark } = ctx
  const steps = []
  for (const key of keys) {
    await cdp.mouse('mouseMoved', hover.x, hover.y)
    const since = mark()
    const before = await readFrame(cdp, timeTestId)
    await cdp.key(key)
    const tel = key === 'k' ? null : await pollTelemetry(cdp, telemetry, holdMs)
    if (key === 'k') await sleep(300)
    const after = await readFrame(cdp, timeTestId)
    const commands = [
      ...events('source_viewer.play', since).filter((e) => e.ev === 'source_viewer.play').map((e) => ({ play: e.d?.rate })),
      ...events('source_viewer.play_reverse', since).map((e) => ({ reverse: e.d?.speed })),
      ...events('transport', since)
        .filter((e) => /playback:(play|playReverse|pause|stop)$/.test(e.d?.channel ?? ''))
        .map((e) => ({ channel: e.d.channel.split(':').at(-1), rate: e.d.rate, speed: e.d.speed, frame: e.d.frame })),
    ]
    steps.push({ key: key.toUpperCase(), frameBefore: before, frameAfter: after, moved: before === null || after === null ? null : after - before, commands, telemetry: tel })
  }
  return steps
}

const rateValue = (rate) => (rate && typeof rate === 'object' ? rate.num / rate.den : rate)

async function runFixtureFlow(ctx) {
  const { cdp, check, shot, events, mark, summary } = ctx

  // 1. The 2-up tour on the pristine three-clip timeline.
  await trimTour(ctx, { leftId: 'clip-a', midId: 'clip-b', rightId: 'clip-c' })

  // 2. Source Monitor on the native viewer.
  const picture = await openInSource(ctx, 'clipav')
  await ensureFrameMode(cdp, 'source-monitor-time')
  await shot('source-open')
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  let since = mark()
  const progress0 = await sourceProgress(cdp)
  await clickLabel(cdp, 'Play (Space)')
  await sleep(600)
  const playingPng = await shot('source-playing')
  const progress1 = await sourceProgress(cdp)
  const sourcePixels = await pixelStats(cdp, playingPng, { source: await rectHere(cdp, '[data-testid="source-monitor-picture"] canvas', '[data-testid="source-monitor-picture"]') })
  check('Space plays the source viewer, the time display advances and the playing picture is a real frame', events('source_viewer.play', since).length > 0 && progress1 > progress0 && realFrame(sourcePixels.source), { progress0, progress1, play: events('source_viewer.play', since)[0]?.d, pixels: sourcePixels.source })
  await waitFor('source playback end', async () => !(await rectOf(cdp, 'button[aria-label="Pause (Space)"]')), 5000).catch(() => null)

  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await clickLabel(cdp, 'Go to start (Home)')
  await sleep(200)
  const forward = await shuttleSteps(ctx, { hover: picture, keys: ['l', 'l', 'l', 'k'], telemetry: SOURCE_TELEMETRY, timeTestId: 'source-monitor-time', holdMs: 200 })
  const forwardRates = forward.flatMap((s) => s.commands.filter((c) => 'play' in c).map((c) => rateValue(c.play)))
  check('source L ladder plays forward at 1x, 2x, 4x and the frame advances', JSON.stringify(forwardRates) === '[1,2,4]' && forward.slice(0, 3).every((s) => s.moved > 0), forward.map((s) => ({ key: s.key, moved: s.moved, rates: s.commands })))
  await sleep(200)
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await clickLabel(cdp, 'Go to end (End)')
  await sleep(300)
  const reverse = await shuttleSteps(ctx, { hover: picture, keys: ['j', 'j', 'j', 'k'], telemetry: SOURCE_TELEMETRY, timeTestId: 'source-monitor-time', holdMs: 200 })
  await shot('source-reverse')
  const reverseSpeeds = reverse.flatMap((s) => s.commands.filter((c) => 'reverse' in c).map((c) => c.reverse))
  check(
    'source J ladder reverse-plays at 1x, 2x, 4x: the frame goes back, telemetry reports reverse audio with non-zero peaks',
    JSON.stringify(reverseSpeeds) === '[1,2,4]' && reverse.slice(0, 3).every((s) => s.moved < 0 && s.telemetry?.reverse && s.telemetry.peakMax > 0),
    reverse.map((s) => ({ key: s.key, moved: s.moved, telemetry: s.telemetry })),
  )
  summary.shuttle = { sourceForward: forward, sourceReverse: reverse }

  // 3. Marks, play In->Out, insert with the key and overwrite with a real click on the button.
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
  await shot('source-marks')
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

  const before = (await sessionDoc(cdp)).timeline.items.map(itemSummary)
  await parkPlayhead(15)
  await cdp.key('comma')
  const afterInsert = await waitFor('insert applied', async () => {
    const items = (await sessionDoc(cdp)).timeline.items
    return items.length > before.length ? items.map(itemSummary) : null
  }, 10000).catch(() => null)
  const inserted = afterInsert?.filter((i) => i.mediaId === 'clipav') ?? []
  check(
    'insert (,) puts the 21-frame span at the playhead, splits Clip A and pushes Clip B',
    inserted.some((i) => i.track === 'v1' && i.from === 15 && i.to === 36 && i.sourceStart === 10) &&
      inserted.some((i) => i.track === 'a1' && i.from === 15 && i.to === 36) &&
      afterInsert.some((i) => i.id === 'clip-a' && i.to === 15) &&
      afterInsert.some((i) => i.id === 'clip-b' && i.from === 51),
    { before, afterInsert, toasts: await toasts(cdp) },
  )
  await sleep(300)
  await shot('insert')

  // The Overwrite button, clicked where it is: no scrolling, it must lie inside the panel and take the click.
  await parkPlayhead(0)
  const overwriteProbe = await probeSourceButton(cdp, 'Overwrite (.)')
  summary.measurements.editButtons = { insert: await probeSourceButton(cdp, 'Insert (,)'), overwrite: overwriteProbe }
  check('the Overwrite button lies inside the Source Monitor panel and a click at its centre reaches it', overwriteProbe?.inside && overwriteProbe.reachable, overwriteProbe)
  if (overwriteProbe) await cdp.click(overwriteProbe.x, overwriteProbe.y)
  const afterOverwrite = await waitFor('overwrite applied', async () => {
    const items = (await sessionDoc(cdp)).timeline.items.map(itemSummary)
    return items.filter((i) => i.mediaId === 'clipav').length > inserted.length ? items : null
  }, 10000).catch(() => null)
  check(
    'clicking Overwrite lays the span over frames 0-21 without moving later clips',
    afterOverwrite?.some((i) => i.mediaId === 'clipav' && i.track === 'v1' && i.from === 0 && i.to === 21) &&
      afterOverwrite.filter((i) => i.track === 'v1').reduce((end, i) => Math.max(end, i.to), 0) === afterInsert?.filter((i) => i.track === 'v1').reduce((end, i) => Math.max(end, i.to), 0),
    { afterOverwrite, toasts: await toasts(cdp) },
  )
  await sleep(300)
  await shot('overwrite-click')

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
  // The link groups live in the saved project (the session JSON leaves them out).
  const saved = await saveAndRead(ctx, ctx.projectFile)
  const pairs = syncPairs(saved.timeline.items, saved.metadata.fps)
  check('saved project: the linked audio of every source edit matches its video in start, duration and source start', pairs.length >= 2 && pairs.every((p) => p.ok), pairs)

  // 4. Roll an edit point between two adjacent fixture clips and measure the 2-up streams.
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
    const rolled = await rollWith2up(ctx, left, right, { shotName: 'roll-2up', legs: true })
    if (rolled) {
      await shot('roll-committed')
      // The session JSON has no labels: the projection must carry them over the roll. Zoom in first,
      // since clips narrower than the label threshold render no content at all.
      await cdp.mouse('mouseMoved', timelineRect.x, timelineRect.bottom + 20)
      for (let i = 0; i < 3; i++) await cdp.key('equal', MOD_META)
      await sleep(400)
      const rolledLabels = await cdp.eval(`[${JSON.stringify(left.id)}, ${JSON.stringify(right.id)}].map((id) => document.querySelector('[data-item-id="' + id + '"]')?.textContent?.trim().slice(0, 40) ?? null)`)
      check('rolled clips keep their labels', rolledLabels[0]?.startsWith('Clip A') && rolledLabels[1]?.startsWith('Clip B'), rolledLabels)
    }
  }

  // 5. Program shuttle: L x3, K, then J x3, K from the end.
  await ensureFrameMode(cdp, 'program-time')
  await parkPlayhead(10)
  const programForward = await shuttleSteps(ctx, { hover: preview, keys: ['l', 'l', 'l', 'k'], telemetry: PROGRAM_TELEMETRY, timeTestId: 'program-time', holdMs: 300 })
  await parkProgram(cdp, 'end')
  const programReverse = await shuttleSteps(ctx, { hover: preview, keys: ['j', 'j', 'j', 'k'], telemetry: PROGRAM_TELEMETRY, timeTestId: 'program-time', holdMs: 300 })
  await shot('program-reverse')
  const programReverseCommands = programReverse.flatMap((s) => s.commands.filter((c) => c.channel === 'playReverse'))
  check('program L ladder plays forward and the playhead advances', programForward.slice(0, 3).every((s) => s.moved > 0), programForward.map((s) => ({ key: s.key, moved: s.moved, commands: s.commands })))
  check('program J ladder sends native reverse play and the playhead goes back', programReverseCommands.length > 0 && programReverse.slice(0, 3).every((s) => s.moved < 0), programReverse.map((s) => ({ key: s.key, moved: s.moved, commands: s.commands })))
  summary.shuttle.programForward = programForward
  summary.shuttle.programReverse = programReverse

  // 6. An insert at the crossfade's cut parts its clips: the session removes it and the user hears why.
  const withCrossfade = await sessionDoc(cdp)
  const crossfade = (withCrossfade.timeline.transitions ?? []).find((t) => t.id === 'tr-de')
  const rightOfCut = withCrossfade.timeline.items.find((i) => i.id === 'clip-e')
  check('the seeded crossfade between Clip D and Clip E is still in the session before the insert', crossfade && rightOfCut, { crossfade, clipE: rightOfCut && itemSummary(rightOfCut) })
  if (crossfade && rightOfCut) {
    const toastsBefore = await toasts(cdp)
    await parkPlayhead(rightOfCut.from)
    await cdp.key('comma')
    const afterPart = await waitFor('crossfade removed', async () => {
      const doc = await sessionDoc(cdp)
      return (doc.timeline.transitions ?? []).some((t) => t.id === 'tr-de') ? null : doc
    }, 10000).catch(() => null)
    const breakageToasts = await waitFor('breakage toast', async () => {
      const found = (await toasts(cdp)).filter((text) => /Transition removed/i.test(text ?? ''))
      return found.length > 0 ? found : null
    }, 5000).catch(() => [])
    await shot('transition-removed')
    check(
      'an insert at the crossfade cut removes the crossfade in the session and a toast says why',
      afterPart && breakageToasts.length > 0,
      { at: rightOfCut.from, removed: Boolean(afterPart), toastsBefore, breakageToasts, items: afterPart?.timeline.items.filter((i) => i.trackId === 'v1').map(itemSummary) },
    )
  }

  // 7. Audio-only Source Monitor on the native 2x2 viewer: waveform, seek, forward/reverse JKL audio, and insert to A1.
  await checkAudioOnlySourceMonitor(ctx)
}

async function checkAudioOnlySourceMonitor(ctx) {
  const { cdp, check, shot, events, mark, summary } = ctx
  const openSince = mark()
  const picture = await openInSource(ctx, 'clipaudio')
  await ensureFrameMode(cdp, 'source-monitor-time')
  const openEvent = events('source_viewer.open', openSince).filter((e) => e.d?.mediaId === 'clipaudio').at(-1)?.d
  const waveform = await waitFor('source audio waveform', () => rectHere(cdp, '[data-testid="source-audio-waveform"]'), 10000).catch(() => null)
  const hasHtmlAudio = await cdp.eval(`Boolean(document.querySelector('[data-testid="source-monitor-picture"] audio'))`)
  check(
    'audio-only media opens on the native 2x2 source viewer with its waveform and no HTML audio fallback',
    openEvent?.renderWidth === 2 && openEvent?.renderHeight === 2 && Boolean(waveform) && !hasHtmlAudio,
    { openEvent, waveform, hasHtmlAudio },
  )
  await shot('source-audio-only-open')

  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await clickLabel(cdp, 'Go to start (Home)')
  await settledFrame(cdp, 'source-monitor-time')
  if (waveform) {
    // Clicking the top overview strip (height 34 px) maps x linearly across the full 2 s clip (60 frames at 30 fps).
    await cdp.click(waveform.left + waveform.width * 0.5, waveform.top + Math.min(16, waveform.height / 2))
    const soughtFrame = await waitFor('audio waveform seek', async () => {
      const f = await readFrame(cdp, 'source-monitor-time')
      return f !== null && f > 0 ? f : null
    }, 5000).catch(() => null)
    check('clicking the audio-only waveform overview seeks the native source viewer', soughtFrame !== null && soughtFrame >= 20 && soughtFrame <= 40, { soughtFrame })
  }

  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await clickLabel(cdp, 'Go to start (Home)')
  await sleep(200)
  const audioForward = await shuttleSteps(ctx, { hover: picture, keys: ['l', 'l', 'l', 'k'], telemetry: SOURCE_TELEMETRY, timeTestId: 'source-monitor-time', holdMs: 200 })
  const audioForwardRates = audioForward.flatMap((s) => s.commands.filter((c) => 'play' in c).map((c) => rateValue(c.play)))
  check(
    'audio-only source L ladder plays forward at 1x, 2x, 4x with advancing frame and non-zero audio peaks',
    JSON.stringify(audioForwardRates) === '[1,2,4]' && audioForward.slice(0, 3).every((s) => s.moved > 0 && (s.telemetry?.peakMax ?? 0) > 0),
    audioForward.map((s) => ({ key: s.key, moved: s.moved, rates: s.commands, telemetry: s.telemetry })),
  )

  await sleep(200)
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await clickLabel(cdp, 'Go to end (End)')
  await sleep(300)
  const audioReverse = await shuttleSteps(ctx, { hover: picture, keys: ['j', 'j', 'j', 'k'], telemetry: SOURCE_TELEMETRY, timeTestId: 'source-monitor-time', holdMs: 200 })
  await shot('source-audio-only-reverse')
  const audioReverseSpeeds = audioReverse.flatMap((s) => s.commands.filter((c) => 'reverse' in c).map((c) => c.reverse))
  check(
    'audio-only source J ladder reverse-plays at 1x, 2x, 4x with reverse audio and non-zero peaks',
    JSON.stringify(audioReverseSpeeds) === '[1,2,4]' && audioReverse.slice(0, 3).every((s) => s.moved < 0 && s.telemetry?.reverse && s.telemetry.peakMax > 0),
    audioReverse.map((s) => ({ key: s.key, moved: s.moved, telemetry: s.telemetry })),
  )
  summary.shuttle.audioSourceForward = audioForward
  summary.shuttle.audioSourceReverse = audioReverse

  // Mark a 16-frame audio-only span [10, 26) and insert (,) at the end of the timeline onto A1.
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await clickLabel(cdp, 'Go to start (Home)')
  for (let i = 0; i < 10; i++) await clickLabel(cdp, 'Next frame (Right Arrow)')
  await clickLabel(cdp, 'Mark In (I)')
  for (let i = 0; i < 15; i++) await clickLabel(cdp, 'Next frame (Right Arrow)')
  await clickLabel(cdp, 'Mark Out (O)')
  await sleep(200)
  const beforeAudioInsert = (await sessionDoc(cdp)).timeline.items
  await parkProgram(cdp, 'end')
  await cdp.key('comma')
  const afterAudioInsert = await waitFor('audio-only insert applied', async () => {
    const items = (await sessionDoc(cdp)).timeline.items
    return items.length > beforeAudioInsert.length ? items : null
  }, 10000).catch(() => null)
  const addedAudio = (afterAudioInsert ?? []).filter((i) => i.mediaId === 'clipaudio')
  check(
    'audio-only source insert (,) adds the marked 16-frame audio span to A1 with no video item',
    addedAudio.length === 1 && addedAudio[0].type === 'audio' && addedAudio[0].trackId === 'a1' && addedAudio[0].durationInFrames === 16 && addedAudio[0].sourceStart === 10,
    { addedAudio: addedAudio.map((i) => ({ ...itemSummary(i), type: i.type, durationInFrames: i.durationInFrames })), toasts: await toasts(cdp) },
  )
}

async function runClipFlow(ctx) {
  const { cdp, check, shot, events, summary, clip, projectFile } = ctx
  const rate = clip.rate
  await ensureFrameMode(cdp, 'program-time')

  // 1. The clip in the Source Monitor: shuttle 2x forward, then 1x reverse.
  let picture = await openInSource(ctx, 'clip4k')
  await ensureFrameMode(cdp, 'source-monitor-time')
  const openPng = await shot('clip-source-open')
  const sourceCanvas = () => rectHere(cdp, '[data-testid="source-monitor-picture"] canvas', '[data-testid="source-monitor-picture"]')
  const openPixels = await pixelStats(cdp, openPng, { source: await sourceCanvas() })
  const uiText = await cdp.eval('document.body.innerText')
  check('the clip opens in the Source Monitor with a real picture under its neutral name', realFrame(openPixels.source) && uiText.includes(clip.fileName) && ctx.scrub.leaks(uiText) === 0, { pixels: openPixels.source, fileName: clip.fileName })
  const bar = await rectHere(cdp, '[data-testid="source-monitor-seek-bar"]')
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await cdp.click(bar.left + 0.3 * bar.width, bar.y)
  await settledFrame(cdp, 'source-monitor-time')
  const sourceStep = (keys, holdMs) => shuttleSteps(ctx, { hover: picture, keys, telemetry: SOURCE_TELEMETRY, timeTestId: 'source-monitor-time', holdMs })
  const sourceForward = await sourceStep(['l', 'l'], 1000)
  const shuttlePixels = await pixelStats(cdp, await shot('clip-source-shuttle-2x'), { source: await sourceCanvas() })
  const sourceStop = await sourceStep(['k'], 0)
  const sourceReverse = await sourceStep(['j'], 1200)
  await shot('clip-source-reverse')
  const sourceEnd = await sourceStep(['k'], 0)
  const rates = sourceForward.flatMap((s) => s.commands.filter((c) => 'play' in c).map((c) => rateValue(c.play)))
  const speeds = sourceReverse.flatMap((s) => s.commands.filter((c) => 'reverse' in c).map((c) => c.reverse))
  check('source L L shuttles at 1x then 2x, the frame moves forward and the playing picture is a real frame', JSON.stringify(rates) === '[1,2]' && sourceForward.every((s) => s.moved > 0) && realFrame(shuttlePixels.source), { steps: sourceForward.map((s) => ({ moved: s.moved, commands: s.commands })), pixels: shuttlePixels.source })
  check(
    `source J reverse-plays at 1x and the frame moves back (reverse audio telemetry${clip.hasAudio ? ' with non-zero peaks' : '; the clip has no audio'})`,
    JSON.stringify(speeds) === '[1]' && sourceReverse[0].moved < 0 && sourceReverse[0].telemetry?.reverse && (!clip.hasAudio || sourceReverse[0].telemetry.peakMax > 0),
    { moved: sourceReverse[0].moved, telemetry: sourceReverse[0].telemetry },
  )
  summary.shuttle = { sourceForward, sourceStop, sourceReverse, sourceEnd }

  // 2. Six cuts from Source Monitor marks, mixing insert and overwrite at the start, the end and the
  // first cut, each checked against the model of V1. The fourth overwrites only the head of the third,
  // so all six reach the saved project and one overwrite splits a clip.
  let model = []
  summary.cuts = []
  const cut = async (mediaId, step, span, frames) => {
    const marks = await markSpan(ctx, step.fraction, span, frames)
    const at = step.at === 'start' ? 0 : step.at === 'end' ? modelEnd(model) : firstCut(model)
    const playhead = await parkProgram(cdp, step.at)
    const before = v1Segments((await sessionDoc(cdp)).timeline.items)
    await cdp.key(step.key)
    const items = await v1Changed(cdp, before)
    const seg = { mediaId, from: at, dur: marks.span, src: marks.in }
    model = step.key === 'comma' ? modelInsert(model, at, seg) : modelOverwrite(model, at, seg)
    const got = items ? v1Segments(items) : null
    const record = { mediaId, key: step.key === 'comma' ? 'insert (,)' : 'overwrite (.)', at, playhead, ...marks }
    summary.cuts.push(record)
    const matches = got && sameSegments(got, model)
    check(`${record.key} of ${mediaId} [${marks.in}, ${marks.out}] at frame ${at}: V1 matches the model`, matches && playhead === at, matches ? record : { ...record, expected: model, got })
    // Keep checking later edits against what the session holds.
    if (got && !matches) model = got
  }
  const span = Math.max(3, Math.min(Math.round(rate * 1.5), Math.floor(clip.frames / 12)))
  const steps = [
    { fraction: 0.1, key: 'comma', at: 'start' },
    { fraction: 0.25, key: 'period', at: 'end' },
    { fraction: 0.4, key: 'comma', at: 'first-cut' },
    { fraction: 0.55, key: 'period', at: 'first-cut', span: Math.max(2, Math.floor(span / 3)) },
    { fraction: 0.7, key: 'comma', at: 'start' },
    { fraction: 0.85, key: 'period', at: 'end' },
  ]
  for (const [index, step] of steps.entries()) {
    await cut('clip4k', step, step.span ?? span, clip.frames)
    if (index === 0) {
      const opened = await waitFor('program open', () => events('open.ok').some((e) => e.d?.frames > 0), 15000).catch(() => false)
      const ok = events('open.ok').find((e) => e.d?.frames > 0)?.d
      check('the program engine opens once the timeline has frames', opened, ok ? { frames: ok.frames, rateNum: ok.rateNum, rateDen: ok.rateDen } : { openOk: 0 })
    }
  }
  const clipItems = model.filter((s) => s.mediaId === 'clip4k')
  check('all six clip cuts reach V1 (the partial overwrite split the third)', clipItems.length === 6 && new Set(clipItems.map((s) => s.src)).size === 6, clipItems)
  await shot('clip-assembled')

  // 3. Two cuts of the fixture-derived audio/video clip for the linked audio check.
  picture = await openInSource(ctx, 'clipav')
  await ensureFrameMode(cdp, 'source-monitor-time')
  const avFrames = Math.floor(2 * rate + 1e-9)
  for (const step of [
    { fraction: 0.15, key: 'comma', at: 'first-cut' },
    { fraction: 0.5, key: 'period', at: 'end' },
  ]) {
    await cut('clipav', step, Math.max(3, Math.floor(avFrames / 4)), avFrames)
  }
  await cdp.mouse('mouseMoved', picture.x, picture.y)
  await clickLabel(cdp, 'Go to end (End)')
  await sleep(300)
  const avReverse = await shuttleSteps(ctx, { hover: picture, keys: ['j', 'k'], telemetry: SOURCE_TELEMETRY, timeTestId: 'source-monitor-time', holdMs: 800 })
  check('fixture-derived audio/video clip: source J reverse-plays with reverse audio and non-zero peaks', avReverse[0].moved < 0 && avReverse[0].telemetry?.reverse && avReverse[0].telemetry.peakMax > 0, avReverse[0])
  summary.shuttle.fixtureAvReverse = avReverse

  // 4. Save, then check the file on disk.
  const checkDisk = async (label) => {
    const saved = await saveAndRead(ctx, projectFile)
    const onDisk = v1Segments(saved.timeline.items)
    check(`${label}: every V1 item on disk has the from, durationInFrames and sourceStart of its marks`, sameSegments(onDisk, model), sameSegments(onDisk, model) ? { items: onDisk.length } : { expected: model, onDisk })
    const pairs = syncPairs(saved.timeline.items, saved.metadata.fps)
    check(`${label}: each linked audio item matches its video in start, duration and source start (seconds)`, pairs.length >= 2 && pairs.every((p) => p.ok), pairs)
    check(`${label}: timeline In/Out stays unset`, saved.timeline.inPoint == null && saved.timeline.outPoint == null, { inPoint: saved.timeline.inPoint ?? null, outPoint: saved.timeline.outPoint ?? null })
  }
  await checkDisk('saved after the cuts')
  summary.audioWithClip = clip.hasAudio
    ? "verified on the clip's own cuts"
    : "NOT VERIFIED: the clip has no audio stream; linked audio sync and reverse audio were checked on the fixture-derived clip exported at the clip's frame rate"

  // 5. Program shuttle over the sequence: L L (2x), K, J (-1x), K.
  await parkProgram(cdp, 'first-cut')
  const preview = await rectHere(cdp, '[data-engine-preview]')
  const programStep = (keys, holdMs) => shuttleSteps(ctx, { hover: preview, keys, telemetry: PROGRAM_TELEMETRY, timeTestId: 'program-time', holdMs })
  const programForward = await programStep(['l', 'l'], 1000)
  await shot('clip-program-shuttle-2x')
  const programStop = await programStep(['k'], 0)
  const programReverse = await programStep(['j'], 1200)
  const programEnd = await programStep(['k'], 0)
  check('program L L moves the playhead forward', programForward.every((s) => s.moved > 0), programForward.map((s) => ({ moved: s.moved, commands: s.commands })))
  check('program J moves the playhead back with native reverse play', programReverse[0].moved < 0 && programReverse[0].commands.some((c) => c.channel === 'playReverse'), { moved: programReverse[0].moved, commands: programReverse[0].commands, telemetry: programReverse[0].telemetry })
  Object.assign(summary.shuttle, { programForward, programStop, programReverse, programEnd })

  // 6. Slip a clip cut backward, then forward, with the 2-up.
  const anyItem = await rectHere(cdp, '[data-item-id]')
  await cdp.mouse('mouseMoved', anyItem.x, anyItem.bottom + 20)
  await cdp.key('backslash')
  await sleep(500)
  const clipCuts = () => sessionDoc(cdp).then((doc) => doc.timeline.items.filter((i) => i.trackId === 'v1' && i.type === 'video' && i.mediaId === 'clip4k'))
  await slipLegs(ctx, await clipCuts())

  // 7. Roll a cut between two clip cuts with the 2-up, then save and re-check the file.
  const items = (await sessionDoc(cdp)).timeline.items
  const v1 = items.filter((i) => i.trackId === 'v1' && i.type === 'video').sort((a, b) => a.from - b.from)
  const pair = v1
    .slice(1)
    .map((right, index) => [v1[index], right])
    .find(([left, right]) => left.from + left.durationInFrames === right.from && left.mediaId === 'clip4k' && right.mediaId === 'clip4k' && right.durationInFrames > 4 && left.durationInFrames > 4 && right.sourceStart >= 4)
  check('found two adjacent clip cuts to roll (the right one has a head handle)', pair, pair?.map(itemSummary))
  if (pair) {
    const rolled = await rollWith2up(ctx, pair[0], pair[1], { shotName: 'clip-roll-2up', framesLeft: Math.min(4, pair[0].durationInFrames - 1), legs: false })
    if (rolled) {
      model = modelRoll(model, rolled.cut, rolled.delta)
      summary.roll = { cut: rolled.cut, delta: rolled.delta }
      await shot('clip-roll-committed')
      await checkDisk('saved after the roll')
    }
  }
}

run().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
