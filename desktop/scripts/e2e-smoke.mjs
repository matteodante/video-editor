#!/usr/bin/env node
import { execFileSync, spawn } from 'node:child_process'
import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'

const SCRIPT_DIR = import.meta.dirname
const DESKTOP_ROOT = path.resolve(SCRIPT_DIR, '..')
const VIDEO_EDITOR_ROOT = path.resolve(DESKTOP_ROOT, '..')
const MONOREPO_ROOT = path.resolve(VIDEO_EDITOR_ROOT, '..')
const STANDALONE_DIR = path.join(DESKTOP_ROOT, 'apps/standalone')
const STANDALONE_MAIN = path.join(STANDALONE_DIR, 'dist/main.cjs')
const STANDALONE_ADDON = path.join(STANDALONE_DIR, 'dist/editor_bridge.node')
const FIXTURE = path.join(
  VIDEO_EDITOR_ROOT,
  'crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4',
)

function parseArgs(argv) {
  let outDir = path.join(os.tmpdir(), `editor-e2e-smoke-${Date.now()}`)
  let skipPerf = false
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]
    if (arg === '--skip-perf') {
      skipPerf = true
    } else if (arg.startsWith('--out-dir=')) {
      outDir = path.resolve(arg.slice('--out-dir='.length))
    } else if (arg === '--out-dir' && argv[i + 1]) {
      outDir = path.resolve(argv[++i])
    }
  }
  return { outDir, skipPerf }
}

function findFirstExisting(relPath) {
  for (const base of [VIDEO_EDITOR_ROOT, MONOREPO_ROOT]) {
    const candidate = path.join(base, relPath)
    if (fs.existsSync(candidate)) return candidate
  }
  return null
}

export function findEditorCli() {
  const exe = process.platform === 'win32' ? 'editor.exe' : 'editor'
  const candidates = []
  if (process.env.CARGO_TARGET_DIR) {
    for (const profile of ['debug', 'release']) {
      candidates.push(path.join(process.env.CARGO_TARGET_DIR, profile, exe))
    }
  }
  for (const base of [MONOREPO_ROOT, VIDEO_EDITOR_ROOT]) {
    for (const profile of ['debug', 'release']) {
      candidates.push(path.join(base, 'target', profile, exe))
    }
  }
  const existing = candidates
    .filter((c) => fs.existsSync(c))
    .map((c) => ({ path: c, mtimeMs: fs.statSync(c).mtimeMs }))
  existing.sort((a, b) => b.mtimeMs - a.mtimeMs)
  return existing[0]?.path ?? null
}

function resolveElectronExe() {
  const rel =
    process.platform === 'win32'
      ? 'node_modules/electron/dist/electron.exe'
      : process.platform === 'darwin'
        ? 'node_modules/electron/dist/Electron.app/Contents/MacOS/Electron'
        : 'node_modules/electron/dist/electron'
  const candidate = path.join(DESKTOP_ROOT, rel)
  if (!fs.existsSync(candidate)) {
    throw new Error(`Electron binary not found at ${candidate}; run \`npm ci\` in desktop/ first`)
  }
  return candidate
}

export function assertBuiltArtifacts() {
  if (!fs.existsSync(STANDALONE_MAIN) || !fs.existsSync(STANDALONE_ADDON)) {
    throw new Error(
      `Missing standalone build artifacts (${STANDALONE_MAIN} / ${STANDALONE_ADDON}). Run \`npm --prefix desktop/apps/standalone run build\` first.`,
    )
  }
  if (!fs.existsSync(FIXTURE)) {
    throw new Error(`Missing fixture clip at ${FIXTURE}`)
  }
}

/** The suites drive a hidden window; `EDITOR_E2E_VISIBLE=1` shows it. */
export function hiddenWindowArgs() {
  return process.env.EDITOR_E2E_VISIBLE === '1' ? [] : ['-r', path.join(SCRIPT_DIR, 'hidden-window.cjs')]
}

export function runtimeEnv(baseEnv) {
  const env = { ...baseEnv }
  delete env.ELECTRON_RUN_AS_NODE
  if (process.platform === 'win32') {
    const ffmpegBin = findFirstExisting('vendor/ffmpeg/windows-x86_64/bin')
    const dxcDir = findFirstExisting('vendor/dxc/windows-x86_64')
    const prefix = [ffmpegBin, dxcDir].filter(Boolean)
    if (prefix.length > 0) {
      env.PATH = `${prefix.join(path.delimiter)}${path.delimiter}${env.PATH ?? ''}`
    }
    if (ffmpegBin && !env.EDITOR_FFMPEG_LIBDIR) env.EDITOR_FFMPEG_LIBDIR = ffmpegBin
    if (dxcDir && !env.EDITOR_DXC_DLL) {
      const dll = path.join(dxcDir, 'dxcompiler.dll')
      if (fs.existsSync(dll)) env.EDITOR_DXC_DLL = dll
    }
  } else if (process.platform === 'darwin') {
    const ffmpegLib = findFirstExisting('vendor/ffmpeg/macos-arm64/lib')
    if (ffmpegLib) {
      env.DYLD_LIBRARY_PATH = env.DYLD_LIBRARY_PATH
        ? `${ffmpegLib}${path.delimiter}${env.DYLD_LIBRARY_PATH}`
        : ffmpegLib
      if (!env.EDITOR_FFMPEG_LIBDIR) env.EDITOR_FFMPEG_LIBDIR = ffmpegLib
    }
  } else {
    const ffmpegLib = findFirstExisting('vendor/ffmpeg/linux-x86_64/lib')
    if (ffmpegLib) {
      env.LD_LIBRARY_PATH = env.LD_LIBRARY_PATH
        ? `${ffmpegLib}${path.delimiter}${env.LD_LIBRARY_PATH}`
        : ffmpegLib
      if (!env.EDITOR_FFMPEG_LIBDIR) env.EDITOR_FFMPEG_LIBDIR = ffmpegLib
    }
  }
  return env
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer()
    srv.unref()
    srv.on('error', reject)
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address()
      const port = typeof addr === 'object' && addr ? addr.port : 0
      srv.close(() => resolve(port))
    })
  })
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

export async function waitFor(label, fn, timeoutMs = 30000, intervalMs = 100) {
  const deadline = Date.now() + timeoutMs
  let lastErr = null
  while (Date.now() < deadline) {
    try {
      const val = await fn()
      if (val) return val
    } catch (err) {
      lastErr = err
    }
    await sleep(intervalMs)
  }
  const extra = lastErr ? ` (${lastErr.message ?? String(lastErr)})` : ''
  throw new Error(`Timed out waiting for ${label}${extra}`)
}

class CDP {
  constructor(wsUrl, outDir) {
    this.outDir = outDir
    this.ws = new WebSocket(wsUrl)
    this.nextId = 1
    this.pending = new Map()
    this.consoleErrors = []
    this.exceptions = []
    this.ready = new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true })
      this.ws.addEventListener('error', reject, { once: true })
    })
    this.ws.addEventListener('message', (ev) => {
      let msg
      try {
        msg = JSON.parse(String(ev.data))
      } catch {
        return
      }
      if (typeof msg.id === 'number' && this.pending.has(msg.id)) {
        const entry = this.pending.get(msg.id)
        this.pending.delete(msg.id)
        if (msg.error) {
          entry.reject(new Error(`${entry.method}: ${msg.error.message ?? JSON.stringify(msg.error)}`))
        } else {
          entry.resolve(msg.result ?? {})
        }
      } else if (msg.method === 'Runtime.exceptionThrown') {
        const txt =
          msg.params?.exceptionDetails?.exception?.description ||
          msg.params?.exceptionDetails?.text ||
          'exception'
        this.exceptions.push(txt)
      } else if (msg.method === 'Console.messageAdded' && msg.params?.message?.level === 'error') {
        this.consoleErrors.push(msg.params.message.text)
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
        resolve: (v) => {
          clearTimeout(timer)
          resolve(v)
        },
        reject: (e) => {
          clearTimeout(timer)
          reject(e)
        },
      })
      this.ws.send(JSON.stringify({ id, method, params }))
    })
  }

  async evalValue(expression) {
    const res = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    })
    if (res.exceptionDetails) {
      throw new Error(
        res.exceptionDetails.exception?.description || res.exceptionDetails.text || 'eval exception',
      )
    }
    return res.result?.value
  }

  async click(x, y, clickCount = 1) {
    await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, buttons: 0 })
    await this.send('Input.dispatchMouseEvent', {
      type: 'mousePressed',
      x,
      y,
      button: 'left',
      clickCount,
      buttons: 1,
    })
    await sleep(40)
    await this.send('Input.dispatchMouseEvent', {
      type: 'mouseReleased',
      x,
      y,
      button: 'left',
      clickCount,
      buttons: 0,
    })
  }

  async drag(x1, y1, x2, y2, steps = 8) {
    await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x1, y: y1, buttons: 0 })
    await sleep(40)
    await this.send('Input.dispatchMouseEvent', {
      type: 'mousePressed',
      x: x1,
      y: y1,
      button: 'left',
      clickCount: 1,
      buttons: 1,
    })
    for (let i = 1; i <= steps; i++) {
      const x = x1 + ((x2 - x1) * i) / steps
      const y = y1 + ((y2 - y1) * i) / steps
      await this.send('Input.dispatchMouseEvent', {
        type: 'mouseMoved',
        x,
        y,
        button: 'left',
        buttons: 1,
      })
      await sleep(16)
    }
    await this.send('Input.dispatchMouseEvent', {
      type: 'mouseReleased',
      x: x2,
      y: y2,
      button: 'left',
      clickCount: 1,
      buttons: 0,
    })
  }

  async keyChord({ key, code, keyCode, modifiers = 0 }) {
    await this.send('Input.dispatchKeyEvent', {
      type: 'rawKeyDown',
      key,
      code,
      windowsVirtualKeyCode: keyCode,
      nativeVirtualKeyCode: keyCode,
      modifiers,
    })
    await sleep(25)
    await this.send('Input.dispatchKeyEvent', {
      type: 'keyUp',
      key,
      code,
      windowsVirtualKeyCode: keyCode,
      nativeVirtualKeyCode: keyCode,
      modifiers,
    })
  }

  async capturePng(fileName) {
    await sleep(180)
    const shot = await this.send('Page.captureScreenshot', { format: 'png' })
    fs.writeFileSync(path.join(this.outDir, fileName), Buffer.from(shot.data, 'base64'))
  }

  close() {
    try {
      this.ws.close()
    } catch {}
  }
}

function getProcessTreeMemoryMb(rootPid) {
  try {
    if (process.platform === 'win32') {
      const psScript = `
        $root = ${rootPid}
        $procs = Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,WorkingSetSize,PrivatePageCount
        $seen = [System.Collections.Generic.HashSet[int]]::new()
        $q = [System.Collections.Generic.Queue[int]]::new()
        [void]$seen.Add($root)
        $q.Enqueue($root)
        while ($q.Count -gt 0) {
          $p = $q.Dequeue()
          foreach ($c in $procs | Where-Object { $_.ParentProcessId -eq $p }) {
            if ($seen.Add([int]$c.ProcessId)) { $q.Enqueue([int]$c.ProcessId) }
          }
        }
        $tree = $procs | Where-Object { $seen.Contains([int]$_.ProcessId) }
        $privBytes = ($tree | Measure-Object -Property PrivatePageCount -Sum).Sum
        $wsBytes = ($tree | Measure-Object -Property WorkingSetSize -Sum).Sum
        [pscustomobject]@{
          count = $tree.Count
          privateMb = [math]::Round($privBytes / 1MB, 2)
          workingSetMb = [math]::Round($wsBytes / 1MB, 2)
        } | ConvertTo-Json -Compress
      `
      const raw = execFileSync('powershell.exe', ['-NoProfile', '-Command', psScript], {
        encoding: 'utf8',
      }).trim()
      return JSON.parse(raw)
    }
    const raw = execFileSync('ps', ['-eo', 'pid=,ppid=,rss='], { encoding: 'utf8' })
    const rows = raw
      .split('\n')
      .map((line) => line.trim().split(/\s+/))
      .filter((parts) => parts.length >= 3)
      .map(([pid, ppid, rss]) => ({
        pid: Number(pid),
        ppid: Number(ppid),
        rssKb: Number(rss),
      }))
    const seen = new Set([rootPid])
    const queue = [rootPid]
    while (queue.length > 0) {
      const parent = queue.shift()
      for (const row of rows) {
        if (row.ppid === parent && !seen.has(row.pid)) {
          seen.add(row.pid)
          queue.push(row.pid)
        }
      }
    }
    const tree = rows.filter((r) => seen.has(r.pid))
    const totalMb = Number(
      (tree.reduce((acc, r) => acc + r.rssKb, 0) / 1024).toFixed(2),
    )
    return { count: tree.length, privateMb: totalMb, workingSetMb: totalMb }
  } catch {
    return null
  }
}

function makeVideoItem({ id, trackId, from, durationInFrames, label, withVignette = false }) {
  return {
    id,
    type: 'video',
    trackId,
    from,
    durationInFrames,
    label,
    mediaId: 'clip0',
    sourceWidth: 256,
    sourceHeight: 144,
    sourceFps: 30,
    sourceStart: 0,
    sourceEnd: Math.min(90, durationInFrames),
    sourceDuration: 90,
    embeddedAudioMuted: true,
    volume: -60,
    effects: withVignette
      ? [
          {
            id: `${id}-fx0`,
            enabled: true,
            effect: {
              type: 'gpu-effect',
              gpuEffectType: 'gpu-vignette',
              params: { intensity: 0.45, radius: 0.65, softness: 0.35 },
            },
          },
        ]
      : [],
    transform: { x: 0, y: 0, width: 640, height: 360, rotation: 0, opacity: 1, aspectRatioLocked: true },
  }
}

function seedWorkspace(workspaceDir, fixtureCopy) {
  const now = Date.now()
  const mediaMetaDir = path.join(workspaceDir, 'media', 'clip0')
  fs.mkdirSync(mediaMetaDir, { recursive: true })
  const stat = fs.statSync(fixtureCopy)
  fs.writeFileSync(
    path.join(mediaMetaDir, 'metadata.json'),
    JSON.stringify(
      {
        id: 'clip0',
        storageType: 'path',
        filePath: fixtureCopy,
        fileName: path.basename(fixtureCopy),
        fileSize: stat.size,
        mimeType: 'video/mp4',
        duration: 3,
        width: 256,
        height: 144,
        fps: 30,
        frameRateIsConstant: true,
        createdAt: now,
        updatedAt: now,
      },
      null,
      2,
    ),
  )

  const projectsSpec = [
    {
      id: 'smoke-main',
      name: 'E2E Smoke MultiClip',
      duration: 6,
      items: [
        makeVideoItem({ id: 'v0', trackId: 't-video', from: 0, durationInFrames: 60, label: 'Clip A', withVignette: true }),
        makeVideoItem({ id: 'v1', trackId: 't-video', from: 60, durationInFrames: 60, label: 'Clip B', withVignette: false }),
      ],
    },
    {
      id: 'smoke-cycle-b',
      name: 'E2E Smoke Cycle B',
      duration: 3,
      items: [
        makeVideoItem({ id: 'cb0', trackId: 't-video', from: 0, durationInFrames: 45, label: 'Cycle B Clip', withVignette: true }),
      ],
    },
  ]

  fs.writeFileSync(
    path.join(workspaceDir, 'index.json'),
    JSON.stringify(
      {
        version: '1.0',
        updatedAt: now,
        projects: projectsSpec.map((p) => ({ id: p.id, name: p.name, updatedAt: now })),
      },
      null,
      2,
    ),
  )

  for (const p of projectsSpec) {
    const projDir = path.join(workspaceDir, 'projects', p.id)
    fs.mkdirSync(projDir, { recursive: true })
    fs.writeFileSync(
      path.join(projDir, 'media-links.json'),
      JSON.stringify({ version: '1.0', mediaIds: [{ id: 'clip0', addedAt: now }] }, null, 2),
    )
    fs.writeFileSync(
      path.join(projDir, 'project.json'),
      JSON.stringify(
        {
          schemaVersion: '2.1',
          id: p.id,
          name: p.name,
          createdAt: now,
          updatedAt: now,
          duration: p.duration,
          metadata: { width: 640, height: 360, fps: 30, backgroundColor: '#101820' },
          media: { clip0: fixtureCopy },
          timeline: {
            tracks: [
              { id: 't-video', name: 'V1', kind: 'video', height: 60, locked: false, visible: true, muted: false, solo: false, order: 0 },
            ],
            items: p.items,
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
}

export function readLiveLogEvents(logPath) {
  if (!fs.existsSync(logPath)) return []
  return fs
    .readFileSync(logPath, 'utf8')
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
    .flatMap((l) => {
      try {
        return [JSON.parse(l)]
      } catch {
        return []
      }
    })
}

export async function openProjectFromDashboard(cdp, projectId) {
  const cardRect = await waitFor(`${projectId} project card`, () =>
    cdp.evalValue(`(() => {
      const el = document.querySelector('[data-project-card][data-project-id="${projectId}"]');
      if (!el) return null;
      el.scrollIntoView({ block: 'center' });
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
    })()`),
  )
  await cdp.click(cardRect.x, cardRect.y, 1)
  await sleep(70)
  await cdp.click(cardRect.x, cardRect.y, 2)
  await cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 4, y: 4, buttons: 0 })
}

export async function withElectronSession({ userDataDir, workspaceDir, cacheDir, outDir, run }) {
  const port = await getFreePort()
  const electronExe = resolveElectronExe()
  const liveLogPath = path.join(userDataDir, 'logs', 'live.jsonl')

  const child = spawn(
    electronExe,
    [...hiddenWindowArgs(), STANDALONE_MAIN, '--lang=en-US', `--remote-debugging-port=${port}`, '--disable-gpu-sandbox'],
    {
      env: runtimeEnv({
        ...process.env,
        LC_ALL: 'en_US.UTF-8',
        LANG: 'en_US.UTF-8',
        LANGUAGE: 'en_US:en',
        EDITOR_USER_DATA: userDataDir,
        EDITOR_WORKSPACE: workspaceDir,
        EDITOR_CACHE_DIR: cacheDir,
      }),
      // Diagnostics are read from live.jsonl. Unread pipes can block Electron on long runs.
      stdio: 'ignore',
    },
  )

  let cdp = null
  try {
    const target = await waitFor('CDP target', async () => {
      const res = await fetch(`http://127.0.0.1:${port}/json/list`)
      if (!res.ok) return null
      const list = await res.json()
      return list.find(
        (t) =>
          t.type === 'page' &&
          t.webSocketDebuggerUrl &&
          !String(t.url || '').startsWith('devtools://'),
      )
    })

    cdp = new CDP(target.webSocketDebuggerUrl, outDir)
    await cdp.ready
    await cdp.send('Runtime.enable')
    await cdp.send('Console.enable')
    await cdp.send('Page.enable')
    await cdp.send('HeapProfiler.enable')

    let result
    try {
      result = await run(cdp, liveLogPath, child.pid)
    } catch (error) {
      // Capture the actual selection and viewport before tearing down a failed session.
      if (outDir) await cdp.capturePng('session-failure.png').catch(() => {})
      throw error
    }
    const consoleErrors = [...cdp.consoleErrors]
    const exceptions = [...cdp.exceptions]

    // Let Runtime.evaluate reply before the window tears down its CDP connection.
    await cdp.evalValue('void setTimeout(() => window.close(), 100)')
    cdp.close()
    cdp = null

    await waitFor('electron exit', () => child.exitCode !== null || child.killed, 20000, 100)
    await sleep(250)

    const events = readLiveLogEvents(liveLogPath)
    const closedReports = events.filter((e) => e.ev === 'playback.closed_report').map((e) => e.d)
    const windowErrors = events.filter(
      (e) => e.ev === 'window.error' || e.ev === 'window.unhandledrejection' || e.ev === 'crash',
    )
    const leaked = closedReports.some(
      (r) => (r.gpuErrors ?? 0) > 0 || (r.releaseErrors ?? 0) > 0 || (r.held ?? 0) > 0,
    )

    return {
      result,
      closedReports,
      windowErrorsCount: windowErrors.length,
      consoleErrors,
      exceptions,
      leaked,
      exitCode: child.exitCode,
    }
  } finally {
    if (cdp) cdp.close()
    if (child.exitCode === null) {
      try {
        process.kill(child.pid)
      } catch {}
    }
  }
}

async function getSessionSnapshot(cdp) {
  return cdp.evalValue(`(async () => {
    const rev = await window.editorHost.session.revision();
    const raw = await window.editorHost.session.projectJson();
    const doc = JSON.parse(raw);
    const items = doc.timeline?.items ?? [];
    const keyframes = doc.timeline?.keyframes ?? [];
    return { rev, itemCount: items.length, keyframesCount: keyframes.length };
  })()`)
}

export async function waitForEditorReady(cdp, liveLogPath, minRev = 1) {
  await waitFor('editor preview & open.ok', async () => {
    const events = readLiveLogEvents(liveLogPath)
    if (!events.some((e) => e.ev === 'open.ok')) return false
    const ready = await cdp.evalValue(
      `Boolean(document.querySelector('[data-engine-preview]') && document.querySelector('[data-item-id]'))`,
    )
    if (!ready) return false
    const rev = await cdp.evalValue(`window.editorHost?.session ? window.editorHost.session.revision() : 0`)
    return rev >= minRev
  })
}

export async function measurePreviewViewport(cdp) {
  const rect = await waitFor('non-empty preview rect', () =>
    cdp.evalValue(`(() => {
      const host = document.querySelector('[data-engine-preview]');
      if (!host) return null;
      const target = host.querySelector('canvas') || host;
      const r = target.getBoundingClientRect();
      return r.width >= 32 && r.height >= 32
        ? { x: Math.max(0, r.left), y: Math.max(0, r.top), width: r.width, height: r.height }
        : null;
    })()`),
  )
  const deadline = Date.now() + 4000
  let lastStats = { width: Math.round(rect.width), height: Math.round(rect.height), meanLuma: 0, lumaStdDev: 0, nonBlackPct: 0, maxLuma: 0 }
  while (Date.now() < deadline) {
    await sleep(250)
    // Capture the whole page and crop in the page: on macOS a capture with `clip` returns the engine surface all
    // black while the same frame in a full-page capture is correct.
    const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
    lastStats = await cdp.evalValue(`(async () => {
    const bin = atob(${JSON.stringify(shot.data)});
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const scaleX = bmp.width / window.innerWidth;
    const scaleY = bmp.height / window.innerHeight;
    const sx = ${rect.x} * scaleX;
    const sy = ${rect.y} * scaleY;
    const sw = ${rect.width} * scaleX;
    const sh = ${rect.height} * scaleY;
    const w = Math.min(Math.round(sw), 160);
    const h = Math.min(Math.round(sh), 90);
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(bmp, sx, sy, sw, sh, 0, 0, w, h);
    bmp.close();
    const data = ctx.getImageData(0, 0, w, h).data;
    const count = w * h;
    let sum = 0;
    let sumSq = 0;
    let nonBlack = 0;
    let maxLuma = 0;
    for (let i = 0; i < data.length; i += 4) {
      const luma = 0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2];
      sum += luma;
      sumSq += luma * luma;
      if (data[i] + data[i + 1] + data[i + 2] > 24) nonBlack++;
      if (luma > maxLuma) maxLuma = luma;
    }
    const mean = sum / count;
    const variance = Math.max(0, sumSq / count - mean * mean);
    return {
      width: ${Math.round(rect.width)},
      height: ${Math.round(rect.height)},
      meanLuma: Number(mean.toFixed(2)),
      lumaStdDev: Number(Math.sqrt(variance).toFixed(2)),
      nonBlackPct: Number(((nonBlack * 100) / count).toFixed(2)),
      maxLuma: Number(maxLuma.toFixed(2)),
    };
  })()`)
    if (lastStats.nonBlackPct >= 5 && lastStats.lumaStdDev > 1.0) {
      return lastStats
    }
  }
  return lastStats
}

function verifyExportedMp4(exportMp4) {
  try {
    const ffprobeRaw = execFileSync(
      'ffprobe',
      [
        '-v',
        'error',
        '-show_entries',
        'stream=codec_name,codec_type,width,height,nb_frames',
        '-of',
        'json',
        exportMp4,
      ],
      { encoding: 'utf8' },
    )
    const ffprobe = JSON.parse(ffprobeRaw)
    const stream = (ffprobe.streams ?? []).find((s) => s.codec_type === 'video')
    return {
      tool: 'ffprobe',
      codec: stream?.codec_name ?? null,
      width: stream?.width ?? null,
      height: stream?.height ?? null,
      hasFrames: Number(stream?.nb_frames ?? 0) > 0,
    }
  } catch {
    const cli = findEditorCli()
    if (!cli) return { tool: 'none', codec: null, width: null, height: null, hasFrames: false }
    const probeRaw = execFileSync(cli, ['probe', exportMp4], {
      env: runtimeEnv(process.env),
      encoding: 'utf8',
    })
    const probe = JSON.parse(probeRaw)
    const v = probe.video ?? probe
    return {
      tool: 'editor-cli',
      codec: v.codec ?? 'h264',
      width: v.width ?? null,
      height: v.height ?? null,
      hasFrames: (v.duration ?? 0) > 0,
    }
  }
}

async function main() {
  const { outDir, skipPerf } = parseArgs(process.argv.slice(2))
  assertBuiltArtifacts()

  const scratchDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-e2e-smoke-'))
  try {
    fs.mkdirSync(outDir, { recursive: true })
    const userDataDir = path.join(scratchDir, 'user-data')
    const workspaceDir = path.join(scratchDir, 'workspace')
    const cacheDir = path.join(scratchDir, 'cache')
    fs.mkdirSync(userDataDir, { recursive: true })
    fs.mkdirSync(workspaceDir, { recursive: true })
    fs.mkdirSync(cacheDir, { recursive: true })

    const fixtureCopy = path.join(scratchDir, 'fixture.mp4')
    fs.copyFileSync(FIXTURE, fixtureCopy)
    seedWorkspace(workspaceDir, fixtureCopy)

    const exportMp4 = path.join(scratchDir, 'smoke-export.mp4')
    const journalPathMain = path.join(workspaceDir, 'projects', 'smoke-main', 'session.journal.ndjson')
    const projectSaveMain = path.join(workspaceDir, 'projects', 'smoke-main', 'project.json')
    const legacySidecarMain = path.join(workspaceDir, 'projects', 'smoke-main', 'session.2.1.json')

    console.log('[1/3] Electron E2E: viewport, split/trim/keyframe, undo/redo, H.264 export...')
    const launch1 = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, 'smoke-main')
        await waitForEditorReady(cdp, liveLogPath, 1)
        const viewportCheck = await measurePreviewViewport(cdp)
        const initialSnap = await getSessionSnapshot(cdp)
        await cdp.capturePng('01-initial-timeline.png')

        const v0Rect = await waitFor('clip v0 rect', () =>
          cdp.evalValue(`(() => {
            const el = document.querySelector('[data-item-id="v0"]');
            if (!el) return null;
            const r = el.getBoundingClientRect();
            return r.width > 10 ? { x: r.left + r.width * 0.4, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(v0Rect.x, v0Rect.y, 1)
        await waitFor('clip properties inspector visible', () =>
          cdp.evalValue(`Boolean(document.querySelector('[data-testid="properties-clip-panel-host"]'))`),
        )

        // Split clip v0 at frame 24 (Alt+C)
        await cdp.evalValue(`window.__m3Seek?.(24)`)
        await sleep(80)
        await cdp.keyChord({ key: 'c', code: 'KeyC', keyCode: 67, modifiers: 1 })
        const afterSplit = await waitFor('split item count == 3', async () => {
          const s = await getSessionSnapshot(cdp)
          return s.itemCount === 3 && s.rev > initialSnap.rev ? s : null
        })
        await waitFor('post-split keyframe toggle enabled', () =>
          cdp.evalValue(`Boolean((document.querySelector('[data-testid="properties-clip-panel-host"]') || document).querySelector('button[data-testid="keyframe-toggle"]:not([disabled])'))`),
        )

        // Trim clip v1 right edge
        const v1Edge = await waitFor('clip v1 right edge', () =>
          cdp.evalValue(`(() => {
            const el = document.querySelector('[data-item-id="v1"]');
            if (!el) return null;
            const r = el.getBoundingClientRect();
            return { x: r.right - 3, y: r.top + r.height / 2 };
          })()`),
        )
        await cdp.drag(v1Edge.x, v1Edge.y, v1Edge.x - 24, v1Edge.y, 8)
        const afterTrim = await waitFor('trim revision increment', async () => {
          const s = await getSessionSnapshot(cdp)
          return s.rev > afterSplit.rev ? s : null
        })

        // Add keyframe in inspector
        await cdp.evalValue(`window.__m3Select?.(['v0']); window.__m3Seek?.(5)`)
        await sleep(220)
        const addKfBtn = await waitFor('Add keyframe button in inspector', () =>
          cdp.evalValue(`(() => {
            const host = document.querySelector('[data-testid="properties-clip-panel-host"]');
            const root = host || document;
            const btn =
              root.querySelector('button[data-testid="keyframe-toggle"]:not([disabled])') ||
              root.querySelector('button[aria-label*="Add keyframe"]:not([disabled]), button[title*="Add keyframe"]:not([disabled])');
            if (!btn) return null;
            btn.scrollIntoView({ block: 'center', inline: 'center' });
            const r = btn.getBoundingClientRect();
            const cx = r.left + r.width / 2;
            const cy = r.top + r.height / 2;
            const hit = document.elementFromPoint(cx, cy);
            return r.width > 0 ? { x: cx, y: cy, hitSelf: hit === btn || btn.contains(hit) } : null;
          })()`),
        )
        await cdp.click(addKfBtn.x, addKfBtn.y, 1)
        await sleep(220)
        if (!addKfBtn.hitSelf) {
          await cdp.evalValue(`(() => {
            const host = document.querySelector('[data-testid="properties-clip-panel-host"]');
            const root = host || document;
            const btn =
              root.querySelector('button[data-testid="keyframe-toggle"]:not([disabled])') ||
              root.querySelector('button[aria-label*="Add keyframe"]:not([disabled]), button[title*="Add keyframe"]:not([disabled])');
            btn && btn.click();
          })()`)
        }
        const afterKf = await waitFor('keyframe added in Rust session', async () => {
          const s = await getSessionSnapshot(cdp)
          return s.rev > afterTrim.rev ? s : null
        })

        const undoBtn = await waitFor('enabled Undo button', () =>
          cdp.evalValue(`(() => {
            const direct = document.querySelector('button[data-testid="timeline-undo-btn"]:not([disabled])');
            const btns = Array.from(document.querySelectorAll('button[aria-label]'));
            const btn =
              direct ||
              btns.find((b) => !b.disabled && /^(Undo|Annulla)(\\s|$)/i.test(b.getAttribute('aria-label') || ''));
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(undoBtn.x, undoBtn.y, 1)
        const afterUndo = await waitFor('undo revision increment', async () => {
          const s = await getSessionSnapshot(cdp)
          return s.rev > afterKf.rev ? s : null
        })

        const redoBtn = await waitFor('enabled Redo button', () =>
          cdp.evalValue(`(() => {
            const direct = document.querySelector('button[data-testid="timeline-redo-btn"]:not([disabled])');
            const btns = Array.from(document.querySelectorAll('button[aria-label]'));
            const btn =
              direct ||
              btns.find((b) => !b.disabled && /^(Redo|Ripristina)(\\s|$)/i.test(b.getAttribute('aria-label') || ''));
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(redoBtn.x, redoBtn.y, 1)
        const afterRedo = await waitFor('redo revision increment', async () => {
          const s = await getSessionSnapshot(cdp)
          return s.rev > afterUndo.rev ? s : null
        })
        await cdp.capturePng('02-after-edits-undo-redo.png')

        // Native export via EngineHost
        const exportResult = await cdp.evalValue(`(async () => {
          const projectJson = await window.editorHost.session.projectJson();
          const jobId = await window.editorHost.export.start({
            projectJson,
            mediaFiles: { clip0: ${JSON.stringify(fixtureCopy)} },
            outPath: ${JSON.stringify(exportMp4)},
            codec: 'h264',
            audioCodec: 'aac',
            width: 640,
            height: 360,
            overwrite: true,
          });
          for (let i = 0; i < 300; i++) {
            const p = await window.editorHost.export.progress(jobId);
            if (p.status === 'done' || p.status === 'error' || p.status === 'cancelled') return p;
            await new Promise(r => setTimeout(r, 100));
          }
          throw new Error('export timed out');
        })()`)

        const journalBytesBeforeCrashExit = fs.existsSync(journalPathMain)
          ? fs.statSync(journalPathMain).size
          : 0

        return {
          viewportCheck,
          initialRev: initialSnap.rev,
          afterSplitRev: afterSplit.rev,
          afterSplitItems: afterSplit.itemCount,
          afterTrimRev: afterTrim.rev,
          afterKfRev: afterKf.rev,
          afterUndoRev: afterUndo.rev,
          afterRedoRev: afterRedo.rev,
          exportResult,
          journalBytesBeforeCrashExit,
        }
      },
    })

    const videoStream = verifyExportedMp4(exportMp4)

    console.log('[2/3] Electron E2E: crash-recovery journal & save...')
    const launch2 = await withElectronSession({
      userDataDir,
      workspaceDir,
      cacheDir,
      outDir,
      run: async (cdp, liveLogPath) => {
        await openProjectFromDashboard(cdp, 'smoke-main')
        const recoverBtn = await waitFor('crash-recovery-dialog visible', () =>
          cdp.evalValue(`(() => {
            const dlg = document.querySelector('[data-testid="crash-recovery-dialog"]');
            const btn = document.querySelector('[data-testid="crash-recovery-recover"]');
            if (!dlg || !btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(recoverBtn.x, recoverBtn.y, 1)
        await waitFor('crash-recovery-dialog dismissed & recovered items', async () => {
          const stillOpen = await cdp.evalValue(`Boolean(document.querySelector('[data-testid="crash-recovery-dialog"]'))`)
          if (stillOpen) return false
          const s = await getSessionSnapshot(cdp)
          return s.itemCount === 3 ? s : false
        })
        await waitForEditorReady(cdp, liveLogPath, 1)
        const recoveredSnap = await getSessionSnapshot(cdp)
        await cdp.capturePng('03-after-recovery.png')

        const saveBtn = await waitFor('toolbar Save button', () =>
          cdp.evalValue(`(() => {
            const direct = document.querySelector('button[data-testid="toolbar-save-btn"]');
            const bar = document.querySelector('[role="toolbar"]');
            const btns = bar ? Array.from(bar.querySelectorAll('button')) : [];
            const btn =
              direct ||
              btns.find((b) => /(Save|Salva)/i.test((b.innerText || '') + ' ' + (b.getAttribute('aria-label') || '') + ' ' + (b.getAttribute('data-tooltip') || '')));
            if (!btn) return null;
            const r = btn.getBoundingClientRect();
            return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
          })()`),
        )
        await cdp.click(saveBtn.x, saveBtn.y, 1)
        await waitFor('unified schema 2.1 project.json saved and journal reset', async () => {
          if (fs.existsSync(legacySidecarMain)) return false
          if (!fs.existsSync(projectSaveMain)) return false
          const savedDoc = JSON.parse(fs.readFileSync(projectSaveMain, 'utf8'))
          if (savedDoc.schemaVersion !== '2.1' || typeof savedDoc.revision !== 'number') return false
          const status = await cdp.evalValue(`window.editorHost.session.checkJournal(${JSON.stringify(journalPathMain)})`)
          return status && status.entryCount === 0 && !status.recoverable
        })
        const savedAfterLaunch2 = JSON.parse(fs.readFileSync(projectSaveMain, 'utf8'))

        return {
          dialogSeen: true,
          recoveredItemCount: recoveredSnap.itemCount,
          unifiedProjectSaved: savedAfterLaunch2.schemaVersion === '2.1',
          legacySidecarRemoved: !fs.existsSync(legacySidecarMain),
          savedRevision: savedAfterLaunch2.revision,
          journalEntryCountAfterSave: await cdp.evalValue(
            `window.editorHost.session.checkJournal(${JSON.stringify(journalPathMain)}).then(s => s.entryCount)`,
          ),
        }
      },
    })

    // Roundtrip proof: CLI `apply --in-place` on desktop-saved project.json preserves UI metadata
    // before launch3 reopens the project in Electron.
    const editorCli = findEditorCli()
    let cliRoundtrip = { ran: false, revisionAfterCli: launch2.result.savedRevision, preservedUiMeta: false }
    if (editorCli) {
      execFileSync(
        editorCli,
        [
          'apply',
          projectSaveMain,
          '--command',
          JSON.stringify({
            op: 'setMarkers',
            markers: [{ id: 'cli-mk-1', frame: 12, label: 'CLI Marker', color: '#00ff88' }],
          }),
          '--base-revision',
          String(launch2.result.savedRevision),
          '--in-place',
        ],
        { env: runtimeEnv(process.env), encoding: 'utf8' },
      )
      const afterCliDoc = JSON.parse(fs.readFileSync(projectSaveMain, 'utf8'))
      cliRoundtrip = {
        ran: true,
        revisionAfterCli: afterCliDoc.revision,
        preservedUiMeta:
          afterCliDoc.schemaVersion === '2.1' &&
          afterCliDoc.name === 'E2E Smoke MultiClip' &&
          afterCliDoc.timeline?.tracks?.[0]?.name === 'V1' &&
          afterCliDoc.timeline?.markers?.[0]?.label === 'CLI Marker',
      }
    }

    let launch3 = null
    if (!skipPerf) {
      console.log('[3/3] Electron E2E: scrub & project reopen cycle...')
      launch3 = await withElectronSession({
        userDataDir,
        workspaceDir,
        cacheDir,
        outDir,
        run: async (cdp, liveLogPath, pid) => {
          await openProjectFromDashboard(cdp, 'smoke-main')
          await waitForEditorReady(cdp, liveLogPath, 1)
          await sleep(150)
          const scrub = await cdp.evalValue(`(async () => {
            let delivered = 0;
            const unsub = window.editorHost.frames.subscribe((f) => {
              delivered++;
              try { f.open().close(); } catch {}
            });
            for (let i = 0; i < 60; i++) {
              window.__m3Seek?.((i * 2) % 120);
              await new Promise(r => requestAnimationFrame(r));
            }
            await new Promise(r => setTimeout(r, 120));
            unsub();
            return { delivered };
          })()`)
          const backBtn = await waitFor('toolbar back button', () =>
            cdp.evalValue(`(() => {
              const btn = document.querySelector('[role="toolbar"] button');
              if (!btn) return null;
              const r = btn.getBoundingClientRect();
              return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
            })()`),
          )
          await cdp.click(backBtn.x, backBtn.y, 1)
          await waitFor('dashboard ready', () =>
            cdp.evalValue(`Boolean(document.querySelector('[data-project-card]'))`),
          )
          await openProjectFromDashboard(cdp, 'smoke-cycle-b')
          await waitForEditorReady(cdp, liveLogPath, 1)
          const mem = getProcessTreeMemoryMb(pid)
          return { scrub, mem }
        },
      })
    }

    const launches = [launch1, launch2, ...(launch3 ? [launch3] : [])]
    const cleanHost = launches.every(
      (l) =>
        !l.leaked &&
        l.windowErrorsCount === 0 &&
        l.consoleErrors.length === 0 &&
        l.exceptions.length === 0 &&
        l.exitCode === 0,
    )

    const vp = launch1.result.viewportCheck
    const viewportNonBlack = Boolean(vp && vp.nonBlackPct >= 5 && vp.lumaStdDev > 1.0)
    const passed =
      cleanHost &&
      viewportNonBlack &&
      launch1.result.afterSplitItems === 3 &&
      launch1.result.afterUndoRev > launch1.result.afterKfRev &&
      launch1.result.afterRedoRev > launch1.result.afterUndoRev &&
      launch1.result.exportResult?.status === 'done' &&
      videoStream.width === 640 &&
      videoStream.height === 360 &&
      videoStream.hasFrames &&
      launch1.result.journalBytesBeforeCrashExit > 0 &&
      launch2.result.dialogSeen &&
      launch2.result.recoveredItemCount === 3 &&
      launch2.result.unifiedProjectSaved &&
      launch2.result.legacySidecarRemoved &&
      launch2.result.journalEntryCountAfterSave === 0 &&
      (!cliRoundtrip.ran ||
        (cliRoundtrip.revisionAfterCli === launch2.result.savedRevision + 1 &&
          cliRoundtrip.preservedUiMeta)) &&
      (!launch3 || launch3.result.scrub.delivered >= 15)

    const report = {
      timestamp: new Date().toISOString(),
      platform: process.platform,
      passed,
      viewportNonBlack,
      launch1,
      videoStream,
      launch2,
      cliRoundtrip,
      launch3,
    }
    fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(report, null, 2))
    console.log(
      JSON.stringify(
        {
          passed,
          outDir,
          viewportCheck: vp,
          afterSplitItems: launch1.result.afterSplitItems,
          exportStatus: launch1.result.exportResult?.status,
          videoStream,
          recoveredItemCount: launch2.result.recoveredItemCount,
          scrubDelivered: launch3?.result?.scrub?.delivered ?? null,
        },
        null,
        2,
      ),
    )
    if (!passed) process.exitCode = 1
  } finally {
    fs.rmSync(scratchDir, { recursive: true, force: true })
  }
}

// Other live scripts import the harness above; only running this file runs the smoke test.
if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(import.meta.filename)) {
  main().catch((err) => {
    console.error(err)
    process.exit(1)
  })
}
