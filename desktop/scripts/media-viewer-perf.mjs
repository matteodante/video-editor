#!/usr/bin/env node
// Perf driver for the keyed media viewers (Source Monitor and 2-up trim preview) in the built standalone app,
// driven over CDP. It measures three series and writes them, with the machine load around each, to one JSON file:
//
//   cold    N fresh app launches; per launch the first viewer open of the process, at frame 0: time from
//           viewers.open('source', spec) to frame 0 arriving in viewers.subscribe.
//   midgop  one app launch, one discarded warm-up open, then opens at GOP positions 27, 28 and 29 of G GOPs
//           spread over the clip; each sample opens the `source` viewer, seeks to the frame, waits for it and
//           closes the viewer again.
//   twoup   one app launch on a seeded 3840x2160 project holding two adjacent items of the clip; Alt+drag rolls
//           the edit point back and forth past the 2-up viewers' warm window. One sample is one second of a drag:
//           frames each 2-up half presented (its data-presented-count), over that second. The frames main forwarded
//           and the worker received per 2-up session come from the live log's viewer.close events, as a cross-check.
//           A drag whose page was hidden or drew under 55 animation frames a second is void.
//
// Usage (after `npm --prefix desktop/apps/standalone run build`; the clip path comes only from the environment):
//   BENCH_CLIP=<clip> node desktop/scripts/media-viewer-perf.mjs [--quick] [--series cold,midgop,twoup]
//     [--out <file.json>] [--launches N] [--gops N] [--drags N] [--drag-seconds S]
//     [--condition none|program] [--isolate-prefix NAME]...
//
// --quick         a short smoke run (2 launches, 4 GOPs, one 3 s drag); its numbers are not gate samples.
// --condition     for the midgop series: `program` opens a program playback of the clip and draws its frame 0 first;
//                 `none` (the default) is the gate's condition.
// --isolate-prefix  also point NAME_WORKSPACE, NAME_USER_DATA and NAME_CACHE_DIR at the scratch folders (a host
//                 app's own variables); EDITOR_WORKSPACE, EDITOR_USER_DATA and EDITOR_CACHE_DIR always are.
//
// Every launch gets fresh scratch folders under the OS temp dir. On macOS EDITOR_FFMPEG_LIBDIR points at the
// vendored FFmpeg unless it is set. The clip path never reaches the output: stderr is saved next to the JSON
// with it replaced by <BENCH_CLIP>. Run it alone on the machine (it logs `uptime` before each launch and
// around each series); the exit code is 1 when a series misses its threshold or fails to run.
import { execFileSync, spawn } from 'node:child_process'
import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { hiddenWindowArgs } from './e2e-smoke.mjs'

const DESKTOP_ROOT = path.resolve(import.meta.dirname, '..')
const VIDEO_EDITOR_ROOT = path.resolve(DESKTOP_ROOT, '..')
const STANDALONE_MAIN = path.join(DESKTOP_ROOT, 'apps/standalone/dist/main.cjs')
const STANDALONE_ADDON = path.join(DESKTOP_ROOT, 'apps/standalone/dist/editor_bridge.node')

const OPEN_LIMIT_MS = 120
const TWO_UP_MIN_FPS = 50
const SOURCE_RENDER = { width: 1920, height: 1440 }
const LATE_GOP_POSITIONS = [27, 28, 29]
const POINTER_HZ = 90
/** The warm window of a 2-up viewer, as `warmRadius` in trim-viewer-controller.ts computes it. */
const WARM_CACHE_BYTES = 96 * 1024 * 1024
const COLD_SETTLE_MS = 2500

function parseArgs(argv) {
  const opts = {
    quick: false,
    series: ['cold', 'midgop', 'twoup'],
    out: path.join(os.tmpdir(), `media-viewer-perf-${Date.now()}.json`),
    launches: null,
    gops: null,
    drags: null,
    dragSeconds: null,
    condition: 'none',
    isolatePrefixes: ['EDITOR'],
  }
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]
    const value = () => {
      if (argv[i + 1] === undefined) throw new Error(`${arg} needs a value`)
      return argv[++i]
    }
    if (arg === '--quick') opts.quick = true
    else if (arg === '--series') opts.series = value().split(',').map((s) => s.trim()).filter(Boolean)
    else if (arg === '--out') opts.out = path.resolve(value())
    else if (arg === '--launches') opts.launches = Number(value())
    else if (arg === '--gops') opts.gops = Number(value())
    else if (arg === '--drags') opts.drags = Number(value())
    else if (arg === '--drag-seconds') opts.dragSeconds = Number(value())
    else if (arg === '--condition') opts.condition = value()
    else if (arg === '--isolate-prefix') opts.isolatePrefixes.push(value())
    else throw new Error(`unknown argument ${arg}`)
  }
  for (const s of opts.series) {
    if (!['cold', 'midgop', 'twoup'].includes(s)) throw new Error(`unknown series ${s}`)
  }
  if (!['none', 'program'].includes(opts.condition)) throw new Error(`unknown condition ${opts.condition}`)
  opts.launches ??= opts.quick ? 2 : 30
  opts.gops ??= opts.quick ? 4 : 60
  opts.drags ??= opts.quick ? 1 : 3
  opts.dragSeconds ??= opts.quick ? 3 : 10
  return opts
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

function electronExe() {
  const rel =
    process.platform === 'win32'
      ? 'node_modules/electron/dist/electron.exe'
      : process.platform === 'darwin'
        ? 'node_modules/electron/dist/Electron.app/Contents/MacOS/Electron'
        : 'node_modules/electron/dist/electron'
  return path.join(DESKTOP_ROOT, rel)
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

/** `uptime` as printed, and the 1, 5 and 15 minute load averages. */
function loadNow() {
  let uptime = null
  try {
    uptime = execFileSync('uptime', { encoding: 'utf8' }).trim()
  } catch {}
  return { at: new Date().toISOString(), uptime, loadAverage: os.loadavg().map((v) => Number(v.toFixed(2))) }
}

/** The five busiest processes by CPU share, by program name only. */
function busiestProcesses() {
  if (process.platform === 'win32') return null
  try {
    return execFileSync('ps', ['-A', '-o', '%cpu=,comm='], { encoding: 'utf8' })
      .split('\n')
      .map((line) => line.trim().match(/^([\d.]+)\s+(.*)$/))
      .filter(Boolean)
      .map(([, cpu, comm]) => ({ cpu: Number(cpu), name: path.basename(comm) }))
      .sort((a, b) => b.cpu - a.cpu)
      .slice(0, 5)
  } catch {
    return null
  }
}

function gitHead() {
  try {
    return execFileSync('git', ['-C', VIDEO_EDITOR_ROOT, 'rev-parse', '--short=9', 'HEAD'], { encoding: 'utf8' }).trim()
  } catch {
    return null
  }
}

const stats = (values) => {
  const sorted = values.filter((v) => typeof v === 'number' && Number.isFinite(v)).sort((a, b) => a - b)
  if (sorted.length === 0) return { n: 0 }
  const at = (q) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))]
  return {
    n: sorted.length,
    min: sorted[0],
    median: at(0.5),
    p95: at(0.95),
    max: sorted[sorted.length - 1],
  }
}

const round1 = (v) => (typeof v === 'number' ? Math.round(v * 10) / 10 : v)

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

  send(method, params = {}, timeoutMs = 60000) {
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

  async key(key, code, keyCode, modifiers = 0) {
    const base = { key, code, windowsVirtualKeyCode: keyCode, nativeVirtualKeyCode: keyCode, modifiers }
    await this.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...base })
    await sleep(25)
    await this.send('Input.dispatchKeyEvent', { type: 'keyUp', ...base })
    await sleep(25)
  }
}

const MOD_ALT = 1
const MOD_META = 4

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

/** Records each Source Monitor frame's arrival (wall-clock ms, comparable across processes) and holds it until the next. */
const PAGE_HELPERS = String.raw`(() => {
  if (window.__viewerPerf) return true
  const v = window.editorHost.viewers
  const now = () => performance.timeOrigin + performance.now()
  const arrivals = { source: [] }
  const held = {}
  const waiters = []
  const canvas = document.createElement('canvas')
  canvas.width = 640
  canvas.height = 480
  const ctx = canvas.getContext('2d')
  for (const key of Object.keys(arrivals)) {
    v.subscribe(key, (f) => {
      const at = now()
      arrivals[key].push({ n: f.n, request: f.request, at })
      if (arrivals[key].length > 4000) arrivals[key].splice(0, 2000)
      const frame = f.open()
      ctx.drawImage(frame, 0, 0, canvas.width, canvas.height)
      held[key]?.close()
      held[key] = frame
      for (const w of [...waiters]) {
        if (w.key === key && w.n === f.n && at >= w.since) {
          waiters.splice(waiters.indexOf(w), 1)
          w.resolve(at)
        }
      }
    })
  }
  const frameAfter = (key, n, since, timeoutMs = 15000) => new Promise((resolve, reject) => {
    const hit = arrivals[key].find((a) => a.at >= since && a.n === n)
    if (hit) return resolve(hit.at)
    const waiter = { key, n, since, resolve }
    waiters.push(waiter)
    setTimeout(() => {
      const i = waiters.indexOf(waiter)
      if (i >= 0) {
        waiters.splice(i, 1)
        reject(new Error('no frame ' + n + ' on ' + key + ' within ' + timeoutMs + ' ms'))
      }
    }, timeoutMs)
  })
  window.__viewerPerf = {
    async openTimed(key, spec, frame) {
      const t0 = now()
      const info = await v.open(key, spec)
      const opened = now()
      v.seek(key, frame)
      const at = await frameAfter(key, frame, t0)
      return {
        t0,
        frame,
        generation: info.generation,
        width: info.width,
        height: info.height,
        engineOpenMs: info.openMs,
        openResolvedMs: opened - t0,
        firstFrameMs: at - t0,
      }
    },
    async close(key) {
      await v.close(key)
      held[key]?.close()
      delete held[key]
    },
  }
  return true
})()`

/**
 * One app launch with fresh scratch folders. `seed(dirs)` may fill the workspace before the app starts; `helpers`
 * installs the Source Monitor timing helpers in the page. Returns the CDP session, the live log path and a `quit()`
 * that closes the window and reaps the process.
 */
async function launchApp({ runDir, label, isolatePrefixes, scrub, seed, helpers = true }) {
  const root = path.join(runDir, label)
  const dirs = {}
  for (const prefix of isolatePrefixes) {
    for (const suffix of ['WORKSPACE', 'USER_DATA', 'CACHE_DIR']) {
      dirs[`${prefix}_${suffix}`] = path.join(root, suffix.toLowerCase())
    }
  }
  for (const dir of Object.values(dirs)) fs.mkdirSync(dir, { recursive: true })
  seed?.(dirs)
  const env = { ...process.env, ...dirs }
  delete env.ELECTRON_RUN_AS_NODE
  const lib = ffmpegLibDir()
  if (lib) {
    env.DYLD_LIBRARY_PATH = env.DYLD_LIBRARY_PATH ? `${lib}${path.delimiter}${env.DYLD_LIBRARY_PATH}` : lib
    env.EDITOR_FFMPEG_LIBDIR ??= lib
  }
  const port = await freePort()
  const launchedAt = Date.now()
  const child = spawn(electronExe(), [...hiddenWindowArgs(), STANDALONE_MAIN, `--remote-debugging-port=${port}`], {
    env,
    stdio: ['ignore', 'ignore', 'pipe'],
  })
  const stderr = []
  let partial = ''
  child.stderr.on('data', (chunk) => {
    const text = partial + chunk.toString()
    const lines = text.split('\n')
    partial = lines.pop() ?? ''
    for (const line of lines) if (stderr.length < 20000) stderr.push(scrub(line))
  })
  const logPath = path.join(dirs.EDITOR_USER_DATA, 'logs', 'live.jsonl')
  let cdp = null
  const quit = async () => {
    try {
      await cdp?.eval('window.close()')
    } catch {}
    await waitFor('app exit', () => child.exitCode !== null || child.signalCode !== null, 20000).catch(() => null)
    cdp?.ws.close()
    if (child.exitCode === null && child.signalCode === null) {
      try {
        process.kill(child.pid)
      } catch {}
    }
    if (partial) stderr.push(scrub(partial))
    return { exitCode: child.exitCode, stderr }
  }
  try {
    const target = await waitFor('CDP target', async () => {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()
      return list.find((t) => t.type === 'page' && t.webSocketDebuggerUrl && !String(t.url).startsWith('devtools://'))
    })
    cdp = new CDP(target.webSocketDebuggerUrl)
    await cdp.ready
    await cdp.send('Runtime.enable')
    await cdp.send('Page.enable')
    await waitFor('editorHost.viewers', () => cdp.eval('Boolean(window.editorHost && window.editorHost.viewers && document.body)'), 60000)
    const readyMs = Date.now() - launchedAt
    if (helpers) await cdp.eval(PAGE_HELPERS)
    return { cdp, dirs, logPath, quit, readyMs, stderr }
  } catch (err) {
    await quit()
    throw err
  }
}

/** The clip as the app probes it, and the viewer spec of the Source Monitor for it. */
async function probeClip(cdp, clip) {
  const p = await cdp.eval(`window.editorHost.media.probe(${JSON.stringify(clip)})`)
  const frames = Math.floor((p.duration * p.fpsNum) / p.fpsDen)
  const gopFrames = Math.max(1, Math.round((p.gopInterval * p.fpsNum) / p.fpsDen))
  return {
    asset: {
      codec: p.codec,
      bitDepth: p.bitDepth,
      width: p.width,
      height: p.height,
      rate: `${p.fpsNum}/${p.fpsDen}`,
      frames,
      duration: p.duration,
      gopSeconds: p.gopInterval,
      gopFrames,
      hasAudio: Boolean(p.audioCodec),
    },
    probe: p,
    spec: {
      mediaId: 'bench',
      path: clip,
      frames,
      rate: { num: p.fpsNum, den: p.fpsDen },
      width: p.width,
      height: p.height,
      hasAudio: Boolean(p.audioCodec),
      renderWidth: Math.min(SOURCE_RENDER.width, p.width),
      renderHeight: Math.min(SOURCE_RENDER.height, p.height),
    },
  }
}

/** Worker-side open time and open-to-first-frame of each closed viewer, by generation, from the live log. */
function workerCloseReports(logPath) {
  const out = new Map()
  for (const e of liveEvents(logPath)) {
    if (e.ev !== 'viewer.close') continue
    const reports = e.d?.closedReports ?? [e.d]
    for (const d of reports) {
      if (!d) continue
      const report = d.closedReport ?? d
      if (typeof d.generation === 'number' || typeof report.generation === 'number') {
        out.set(d.generation ?? report.generation, {
          workerOpenMs: report.openMs ?? null,
          workerFirstFrameMs: report.firstFrameMs ?? null,
        })
      }
    }
  }
  return out
}

const engineDiag = (stderr) => stderr.filter((line) => line.includes('[rust-diag]')).slice(0, 40)

async function coldSeries(ctx) {
  const { opts, clip } = ctx
  const launches = []
  const errors = []
  const before = loadNow()
  for (let i = 0; i < opts.launches; i++) {
    const load = loadNow()
    let app = null
    try {
      app = await launchApp({ ...ctx.launch, label: `cold-${i + 1}` })
      await sleep(COLD_SETTLE_MS)
      const spec = ctx.spec ?? (await probeClip(app.cdp, clip)).spec
      const sample = await app.cdp.eval(`window.__viewerPerf.openTimed('source', ${JSON.stringify(spec)}, 0)`)
      await app.cdp.eval(`window.__viewerPerf.close('source')`)
      await sleep(200)
      const worker = workerCloseReports(app.logPath).get(sample.generation) ?? {}
      const readyMs = app.readyMs
      const { stderr } = await app.quit()
      app = null
      launches.push({
        launch: i + 1,
        load,
        appReadyMs: readyMs,
        firstFrameMs: round1(sample.firstFrameMs),
        engineOpenMs: sample.engineOpenMs,
        openResolvedMs: round1(sample.openResolvedMs),
        ...worker,
        engineDiag: engineDiag(stderr),
      })
      console.log(`cold ${i + 1}/${opts.launches}: ${round1(sample.firstFrameMs)} ms (load ${load.loadAverage.join(' ')})`)
    } catch (err) {
      errors.push({ launch: i + 1, error: String(err?.message ?? err) })
      console.log(`cold ${i + 1}/${opts.launches}: ERROR ${err?.message ?? err}`)
      if (app) await app.quit()
    }
  }
  const after = loadNow()
  const values = launches.map((l) => l.firstFrameMs)
  const over = values.filter((v) => v > OPEN_LIMIT_MS)
  return {
    sample: 'first viewer open of a fresh launch: viewers.open("source") to frame 0 arriving in viewers.subscribe',
    settleMsBeforeOpen: COLD_SETTLE_MS,
    loadBefore: before,
    loadAfter: after,
    busiestBefore: ctx.busiest,
    launches,
    errors,
    summary: { ...stats(values), overLimit: over.length, limitMs: OPEN_LIMIT_MS },
    verdict: errors.length > 0 || launches.length < opts.launches ? 'ERROR' : over.length > 0 ? 'FAIL' : 'PASS',
  }
}

/** GOP starts spread evenly over the clip: the middle of each of `count` equal stretches, snapped to a GOP. */
function lateGopStarts(frames, gopFrames, count) {
  return Array.from({ length: count }, (_, k) => gopFrames * Math.floor(((2 * k + 1) * frames) / (2 * gopFrames * count)))
}

async function midGopSeries(ctx) {
  const { opts } = ctx
  const before = loadNow()
  const busiest = busiestProcesses()
  const app = await launchApp({ ...ctx.launch, label: `midgop-${opts.condition}` })
  const errors = []
  const samples = []
  let warmup = null
  let stderr = []
  let condition = { name: opts.condition }
  try {
    const probed = await probeClip(app.cdp, ctx.clip)
    const spec = probed.spec
    if (opts.condition === 'program') condition = { ...condition, ...(await openProgram(app.cdp, probed)) }
    await sleep(1000)
    warmup = await app.cdp.eval(`window.__viewerPerf.openTimed('source', ${JSON.stringify(spec)}, 0)`)
    await app.cdp.eval(`window.__viewerPerf.close('source')`)
    const starts = lateGopStarts(spec.frames, probed.asset.gopFrames, opts.gops)
    for (const gop of starts) {
      for (const pos of LATE_GOP_POSITIONS) {
        const frame = Math.min(spec.frames - 1, gop + pos)
        try {
          const s = await app.cdp.eval(`window.__viewerPerf.openTimed('source', ${JSON.stringify(spec)}, ${frame})`)
          await app.cdp.eval(`window.__viewerPerf.close('source')`)
          samples.push({ gop, pos, ...s })
        } catch (err) {
          errors.push({ gop, pos, error: String(err?.message ?? err) })
          await app.cdp.eval(`window.__viewerPerf.close('source')`).catch(() => {})
        }
      }
    }
    await sleep(300)
  } finally {
    const reports = workerCloseReports(app.logPath)
    for (const s of samples) Object.assign(s, reports.get(s.generation) ?? {})
    stderr = (await app.quit()).stderr
  }
  const after = loadNow()
  const values = samples.map((s) => s.firstFrameMs)
  const over = samples.filter((s) => s.firstFrameMs > OPEN_LIMIT_MS)
  return {
    sample: 'viewers.open("source") then seek to the frame; time to that frame arriving in viewers.subscribe; the viewer is closed after each sample',
    condition,
    positions: LATE_GOP_POSITIONS,
    loadBefore: before,
    loadAfter: after,
    busiestBefore: busiest,
    warmup: warmup && { firstFrameMs: round1(warmup.firstFrameMs), engineOpenMs: warmup.engineOpenMs },
    samples: samples.map((s) => ({
      gop: s.gop,
      pos: s.pos,
      frame: s.frame,
      t0: Math.round(s.t0 * 1000) / 1000,
      firstFrameMs: round1(s.firstFrameMs),
      engineOpenMs: s.engineOpenMs,
      openResolvedMs: round1(s.openResolvedMs),
      workerOpenMs: s.workerOpenMs ?? null,
      workerFirstFrameMs: s.workerFirstFrameMs ?? null,
    })),
    errors,
    engineDiag: engineDiag(stderr),
    stderr,
    summary: {
      ...stats(values),
      overLimit: over.length,
      limitMs: OPEN_LIMIT_MS,
      byPosition: Object.fromEntries(LATE_GOP_POSITIONS.map((p) => [p, stats(samples.filter((s) => s.pos === p).map((s) => s.firstFrameMs))])),
    },
    verdict: errors.length > 0 ? 'ERROR' : over.length > 0 ? 'FAIL' : 'PASS',
  }
}

/** A program playback of the clip next to the viewers, as in the app with a project open. */
async function openProgram(cdp, probed) {
  const { spec } = probed
  const fps = spec.rate.num / spec.rate.den
  const project = {
    schemaVersion: '2.1',
    id: 'perf-program',
    name: 'perf-program',
    metadata: { width: spec.width, height: spec.height, fps, backgroundColor: '#000000' },
    timeline: {
      tracks: [{ id: 'v', kind: 'video', visible: true, solo: false, order: 0, items: [] }],
      items: [
        {
          id: 'clip',
          trackId: 'v',
          from: 0,
          durationInFrames: 600,
          type: 'video',
          mediaId: 'program',
          sourceWidth: spec.width,
          sourceHeight: spec.height,
          sourceFps: fps,
          sourceStart: 0,
          sourceDuration: 600,
          speed: 1,
          transform: { x: 0, y: 0, width: spec.width, height: spec.height, rotation: 0, opacity: 1 },
        },
      ],
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }
  const info = await cdp.eval(
    `window.editorHost.engine.open(${JSON.stringify(JSON.stringify(project))}, 1, 960, 720, 1, 1, ${JSON.stringify({ program: spec.path })})`,
  )
  // Draw the program's frame 0, as the program viewer does once a project is open.
  const drawnMs = await cdp.eval(`new Promise((resolve, reject) => {
    const t0 = performance.now()
    const timer = setTimeout(() => (off(), reject(new Error('no program frame within 15000 ms'))), 15000)
    const off = window.editorHost.frames.subscribe((f) => {
      f.open().close()
      clearTimeout(timer)
      off()
      resolve(performance.now() - t0)
    })
    window.editorHost.playback.seek(0)
  })`)
  return { programFrames: info.frames, programSize: [info.width, info.height], programFrame0Ms: round1(drawnMs) }
}

const TWO_UP_PROJECT = 'perf-two-up'
const TWO_UP_ITEM_FRAMES = 600
const TWO_UP_SOURCE_STARTS = [1800, 7200]

/** A workspace holding one 3840x2160 project with two adjacent items of the clip on V1. */
function seedTwoUpWorkspace(workspace, clip, asset) {
  const now = Date.now()
  const [num, den] = asset.rate.split('/').map(Number)
  const fps = num / den
  const mediaDir = path.join(workspace, 'media', 'bench')
  fs.mkdirSync(mediaDir, { recursive: true })
  fs.writeFileSync(
    path.join(mediaDir, 'metadata.json'),
    JSON.stringify({
      id: 'bench',
      storageType: 'path',
      filePath: clip,
      fileName: 'bench.mp4',
      fileSize: fs.statSync(clip).size,
      mimeType: 'video/mp4',
      duration: asset.duration,
      width: asset.width,
      height: asset.height,
      fps,
      frameRateIsConstant: true,
      codec: asset.codec,
      createdAt: now,
      updatedAt: now,
    }),
  )
  fs.writeFileSync(
    path.join(workspace, 'index.json'),
    JSON.stringify({ version: '1.0', updatedAt: now, projects: [{ id: TWO_UP_PROJECT, name: 'Two-up perf', updatedAt: now }] }),
  )
  const projectDir = path.join(workspace, 'projects', TWO_UP_PROJECT)
  fs.mkdirSync(projectDir, { recursive: true })
  fs.writeFileSync(path.join(projectDir, 'media-links.json'), JSON.stringify({ version: '1.0', mediaIds: [{ id: 'bench', addedAt: now }] }))
  const item = (id, from, sourceStart, label) => ({
    id,
    type: 'video',
    trackId: 'v1',
    from,
    durationInFrames: TWO_UP_ITEM_FRAMES,
    label,
    mediaId: 'bench',
    sourceWidth: asset.width,
    sourceHeight: asset.height,
    sourceFps: fps,
    sourceStart,
    sourceEnd: sourceStart + TWO_UP_ITEM_FRAMES,
    sourceDuration: asset.frames,
    transform: { x: 0, y: 0, width: 3840, height: 2160, rotation: 0, opacity: 1, aspectRatioLocked: true },
  })
  fs.writeFileSync(
    path.join(projectDir, 'project.json'),
    JSON.stringify({
      schemaVersion: '2.1',
      id: TWO_UP_PROJECT,
      name: 'Two-up perf',
      createdAt: now,
      updatedAt: now,
      duration: (2 * TWO_UP_ITEM_FRAMES) / fps,
      metadata: { width: 3840, height: 2160, fps, backgroundColor: '#000000' },
      media: { bench: clip },
      timeline: {
        tracks: [{ id: 'v1', name: 'V1', kind: 'video', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0 }],
        items: [item('roll-a', 0, TWO_UP_SOURCE_STARTS[0], 'Roll A'), item('roll-b', TWO_UP_ITEM_FRAMES, TWO_UP_SOURCE_STARTS[1], 'Roll B')],
        transitions: [],
        keyframes: [],
        compositions: [],
      },
    }),
  )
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

/** Counts the page's animation frames, so a hidden or throttled window (seeks follow rAF) shows as a void run. */
const RAF_COUNTER = `(() => {
  const counter = { frames: 0, start: performance.now(), visibility: document.visibilityState, hidden: false, on: true }
  const tick = () => {
    if (!counter.on) return
    counter.frames += 1
    if (document.visibilityState !== 'visible') counter.hidden = true
    requestAnimationFrame(tick)
  }
  requestAnimationFrame(tick)
  window.__twoUpRaf = counter
  return counter.visibility
})()`
const RAF_READ = `(() => {
  const c = window.__twoUpRaf
  c.on = false
  return { visibility: c.visibility, hidden: c.hidden, fps: c.frames / ((performance.now() - c.start) / 1000) }
})()`
/** A drag whose page rendered under this many animation frames per second, or was hidden, is void. */
const MIN_RAF_FPS = 55

/** The 2-up halves: open state and frames presented so far per viewer key, at renderer time `t`. */
const TWO_UP_STATE = `(() => {
  const sides = [...document.querySelectorAll('[data-trim-preview-side]')];
  return { t: performance.now(), open: sides.length === 2 && sides.every((el) => el.dataset.viewerState === 'open'),
    presented: Object.fromEntries(sides.map((el) => [el.dataset.viewerKey, Number(el.dataset.presentedCount ?? 0)])) };
})()`

async function twoUpSeries(ctx) {
  const { opts, clip } = ctx
  const before = loadNow()
  const busiest = busiestProcesses()
  const asset = ctx.asset
  const app = await launchApp({
    ...ctx.launch,
    label: 'twoup',
    helpers: false,
    seed: (dirs) => seedTwoUpWorkspace(dirs.EDITOR_WORKSPACE, clip, asset),
  })
  const drags = []
  const errors = []
  let geometry = null
  let stderr = []
  try {
    const { cdp } = app
    const card = await waitFor('project card', () => rectOf(cdp, `[data-project-card][data-project-id="${TWO_UP_PROJECT}"]`), 30000)
    await cdp.click(card.x, card.y)
    await sleep(70)
    await cdp.click(card.x, card.y, 2)
    await waitFor(
      'editor ready',
      () => cdp.eval(`Boolean(document.querySelector('[data-engine-preview]') && document.querySelector('[data-item-id="roll-a"]'))`),
      60000,
    )
    await sleep(1500)
    // Zoom the timeline in until a frame is at least 2 px wide, so one pointer step is one frame.
    let left = await rectOf(cdp, '[data-item-id="roll-a"]')
    for (let i = 0; i < 12 && left.width / TWO_UP_ITEM_FRAMES < 2; i++) {
      await cdp.mouse('mouseMoved', left.x, left.bottom + 20)
      await cdp.key('=', 'Equal', 187, MOD_META)
      await sleep(250)
      left = await rectOf(cdp, '[data-item-id="roll-a"]')
    }
    // Scroll the timeline so the edit point sits in the middle of its visible width.
    await cdp.eval(`(() => {
      const el = document.querySelector('[data-item-id="roll-a"]');
      let sc = el.parentElement;
      while (sc && !(sc.scrollWidth > sc.clientWidth + 1 && /(auto|scroll)/.test(getComputedStyle(sc).overflowX))) sc = sc.parentElement;
      if (!sc) return false;
      const r = el.getBoundingClientRect();
      const box = sc.getBoundingClientRect();
      sc.scrollLeft += r.right - (box.left + box.width / 2);
      return true;
    })()`)
    await sleep(300)
    left = await cdp.eval(`(() => {
      const r = document.querySelector('[data-item-id="roll-a"]').getBoundingClientRect();
      return { left: r.left, right: r.right, bottom: r.bottom, width: r.width };
    })()`)
    const pxPerFrame = left.width / TWO_UP_ITEM_FRAMES
    const stepPx = Math.max(1, pxPerFrame)
    const readEdge = `(() => {
      const r = document.querySelector('[data-item-id="roll-a"]').getBoundingClientRect();
      return { right: r.right, bottom: r.bottom };
    })()`
    for (let d = 0; d < opts.drags; d++) {
      // Each drag ends where it started, so the edit point should not move; it is read again before each press.
      const edge = await cdp.eval(readEdge)
      const edgeX = edge.right - Math.min(2, pxPerFrame / 2)
      const y = edge.bottom - 4
      await cdp.mouse('mouseMoved', edgeX, y)
      await sleep(150)
      await cdp.mouse('mousePressed', edgeX, y, { button: 'left', buttons: 1, clickCount: 1, modifiers: MOD_ALT })
      for (let i = 1; i <= 4; i++) {
        await cdp.mouse('mouseMoved', edgeX - i * stepPx, y, { button: 'left', buttons: 1, modifiers: MOD_ALT })
        await sleep(16)
      }
      const opened = await waitFor('2-up open', async () => ((await cdp.eval(TWO_UP_STATE)).open ? true : null), 10000).catch(() => false)
      if (!opened) {
        const seen = await cdp.eval(`(() => {
          const hit = document.elementFromPoint(${edgeX}, ${y});
          return { viewportWidth: innerWidth, overlay: document.querySelector('[data-trim-preview]')?.outerHTML.slice(0, 300) ?? null,
            pressTarget: hit ? { tag: hit.tagName, cls: String(hit.className).slice(0, 120), item: hit.closest('[data-item-id]')?.getAttribute('data-item-id') ?? null } : null };
        })()`)
        errors.push({ drag: d + 1, error: 'the 2-up did not open both viewers', edge: { x: edgeX, y, pxPerFrame }, left, ...seen })
        await cdp.mouse('mouseReleased', edgeX, y, { button: 'left', buttons: 0, clickCount: 1, modifiers: MOD_ALT })
        continue
      }
      const infos = await cdp.eval(`Promise.all(['trim-in', 'trim-out'].map((k) => window.editorHost.viewers.info(k)))`)
      const radius = Math.max(
        ...infos.filter(Boolean).map((info) => Math.min(120, Math.max(4, Math.floor(WARM_CACHE_BYTES / (info.width * info.height * 4) / 2)))),
      )
      const half = Math.max(60, 3 * radius)
      geometry = {
        pxPerFrame: round1(pxPerFrame),
        viewers: infos.map((info) => info && { key: info.viewportKey, width: info.width, height: info.height }),
        warmRadius: radius,
        sweepHalfWidth: half,
        pointerHz: POINTER_HZ,
      }
      await cdp.eval(RAF_COUNTER)
      const t0 = Date.now()
      // Pointer moves are sent without waiting for the previous one; the presented counts are read once a second.
      const sent = []
      const reads = [cdp.eval(TWO_UP_STATE)]
      let nextRead = t0 + 1000
      let offset = -4
      let direction = -1
      for (let tick = 1; Date.now() - t0 < opts.dragSeconds * 1000; tick++) {
        offset += direction
        if (offset <= -half || offset >= half) direction = -direction
        sent.push(cdp.mouse('mouseMoved', edgeX + offset * stepPx, y, { button: 'left', buttons: 1, modifiers: MOD_ALT }))
        if (Date.now() >= nextRead) {
          reads.push(cdp.eval(TWO_UP_STATE))
          nextRead += 1000
        }
        await sleep(Math.max(0, t0 + (tick * 1000) / POINTER_HZ - Date.now()))
      }
      await Promise.all(sent)
      reads.push(cdp.eval(TWO_UP_STATE))
      const states = await Promise.all(reads)
      const tEnd = Date.now()
      const elapsed = (tEnd - t0) / 1000
      const raf = await cdp.eval(RAF_READ)
      await cdp.mouse('mouseMoved', edgeX, y, { button: 'left', buttons: 1, modifiers: MOD_ALT })
      await sleep(100)
      await cdp.mouse('mouseReleased', edgeX, y, { button: 'left', buttons: 0, clickCount: 1, modifiers: MOD_ALT })
      const intervals = []
      for (let i = 1; i < states.length; i++) {
        const [a, b] = [states[i - 1], states[i]]
        const seconds = (b.t - a.t) / 1000
        if (seconds <= 0) continue
        for (const key of ['trim-in', 'trim-out']) {
          const frames = (b.presented[key] ?? 0) - (a.presented[key] ?? 0)
          intervals.push({ key, seconds: Math.round(seconds * 1000) / 1000, frames, fps: round1(frames / seconds) })
        }
      }
      if (states.some((st) => !st.open)) errors.push({ drag: d + 1, error: 'the 2-up closed during the drag' })
      const [first, last] = [states[0], states.at(-1)]
      drags.push({
        drag: d + 1,
        editPointX: round1(edge.right),
        seconds: round1(elapsed),
        pointerMoves: sent.length,
        page: { visibility: raf.visibility, hiddenDuringDrag: raf.hidden, rafFps: round1(raf.fps) },
        void: raf.hidden || raf.visibility !== 'visible' || raf.fps < MIN_RAF_FPS,
        presentedFps: Object.fromEntries(
          ['trim-in', 'trim-out'].map((k) => [k, round1(((last.presented[k] ?? 0) - (first.presented[k] ?? 0)) / ((last.t - first.t) / 1000))]),
        ),
        intervals,
        reads: states.map((st) => ({ t: round1(st.t - first.t), open: st.open, presented: st.presented })),
      })
      console.log(`2-up drag ${d + 1}: presented ${JSON.stringify(drags.at(-1).presentedFps)}`)
      await sleep(2500)
    }
  } finally {
    stderr = (await app.quit()).stderr
  }
  // Cross-check per 2-up session (one generation per key per drag), from the viewer.close events: frames main
  // forwarded to the renderer, and frames the worker got from the engine (it also counts frames dropped as stale
  // before they reach the renderer, so it reads higher than what was presented).
  const sessions = liveEvents(app.logPath)
    .filter((e) => e.ev === 'viewer.close' && ['trim-in', 'trim-out'].includes(e.d?.viewportKey))
    .map((e) => ({
      key: e.d.viewportKey,
      generation: e.d.generation,
      mainForwarded: e.d.framesDelivered ?? null,
      workerDelivered: e.d.closedReport?.framesDelivered ?? null,
    }))
  const counted = drags.filter((dr) => !dr.void).flatMap((dr) => dr.intervals)
  const voidDrags = drags.filter((dr) => dr.void).length
  const after = loadNow()
  const perKey = Object.fromEntries(['trim-in', 'trim-out'].map((k) => [k, stats(counted.filter((it) => it.key === k).map((it) => it.fps))]))
  const below = counted.filter((it) => it.fps < TWO_UP_MIN_FPS)
  return {
    sample: 'one second of a drag: frames each 2-up half presented (data-presented-count) over the renderer-clock interval',
    loadBefore: before,
    loadAfter: after,
    busiestBefore: busiest,
    geometry,
    drags,
    countedIntervals: counted.length,
    sessions,
    voidDrags,
    errors,
    engineDiag: engineDiag(stderr),
    summary: { perKey, belowLimit: below.length, limitFps: TWO_UP_MIN_FPS, minRafFps: MIN_RAF_FPS },
    verdict: voidDrags > 0 ? 'VOID' : errors.length > 0 || counted.length === 0 ? 'ERROR' : below.length > 0 ? 'FAIL' : 'PASS',
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2))
  const clip = process.env.BENCH_CLIP
  if (!clip || !fs.existsSync(clip)) throw new Error('BENCH_CLIP must name the bench clip')
  if (!fs.existsSync(STANDALONE_MAIN)) throw new Error(`missing ${STANDALONE_MAIN}; build apps/standalone first`)
  const scrubbed = [clip, path.dirname(clip)].sort((a, b) => b.length - a.length)
  const scrub = (text) => scrubbed.reduce((acc, s, i) => acc.split(s).join(i === 0 && s === clip ? '<BENCH_CLIP>' : '<BENCH_DIR>'), text)
  const runDir = fs.mkdtempSync(path.join(os.tmpdir(), 'media-viewer-perf-'))
  const result = {
    tool: 'media-viewer-perf',
    kind: opts.quick ? 'quick smoke run: not gate samples' : 'full series',
    startedAt: new Date().toISOString(),
    head: gitHead(),
    addonBuiltAt: fs.existsSync(STANDALONE_ADDON) ? fs.statSync(STANDALONE_ADDON).mtime.toISOString() : null,
    machine: { platform: process.platform, arch: process.arch, cpus: os.cpus().length, cpuModel: os.cpus()[0]?.model, memoryGb: Math.round(os.totalmem() / 2 ** 30) },
    options: { ...opts, out: undefined },
    limits: { openMs: OPEN_LIMIT_MS, twoUpFps: TWO_UP_MIN_FPS },
    loadAtStart: loadNow(),
    busiestAtStart: busiestProcesses(),
  }
  const ctx = { opts, clip, launch: { runDir, isolatePrefixes: opts.isolatePrefixes, scrub } }
  const write = () => {
    fs.mkdirSync(path.dirname(opts.out), { recursive: true })
    const { stderr, ...midgop } = result.midgop ?? {}
    fs.writeFileSync(opts.out, `${JSON.stringify({ ...result, midgop: result.midgop ? midgop : undefined }, null, 1)}\n`)
    if (stderr) fs.writeFileSync(opts.out.replace(/\.json$/, '') + '.midgop-stderr.log', `${stderr.join('\n')}\n`)
  }
  try {
    const probeApp = await launchApp({ ...ctx.launch, label: 'probe' })
    try {
      const probed = await probeClip(probeApp.cdp, clip)
      result.asset = probed.asset
      ctx.asset = probed.asset
      ctx.spec = probed.spec
    } finally {
      await probeApp.quit()
    }
    console.log(`asset: ${JSON.stringify(result.asset)}`)
    if (opts.series.includes('cold')) {
      ctx.busiest = busiestProcesses()
      result.cold = await coldSeries(ctx)
      write()
    }
    if (opts.series.includes('midgop')) {
      result.midgop = await midGopSeries(ctx)
      write()
    }
    if (opts.series.includes('twoup')) {
      result.twoup = await twoUpSeries(ctx)
      write()
    }
  } catch (err) {
    result.fatal = String(err?.stack ?? err)
  }
  result.loadAtEnd = loadNow()
  result.finishedAt = new Date().toISOString()
  result.verdicts = Object.fromEntries(['cold', 'midgop', 'twoup'].filter((s) => result[s]).map((s) => [s, result[s].verdict]))
  write()
  fs.rmSync(runDir, { recursive: true, force: true })
  console.log(`verdicts ${JSON.stringify(result.verdicts)}${result.fatal ? ` fatal: ${result.fatal}` : ''}; wrote ${opts.out}`)
  if (result.fatal || Object.values(result.verdicts).some((v) => v !== 'PASS')) process.exitCode = 1
}

main().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
