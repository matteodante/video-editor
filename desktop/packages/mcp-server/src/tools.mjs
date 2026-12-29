import { execFile, spawn } from 'node:child_process'
import crypto from 'node:crypto'
import { existsSync, readFileSync, statSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import readline from 'node:readline'
import { fileURLToPath } from 'node:url'
import { findBeatModel } from './beat-model.mjs'
import { LIBRARY_TOOLS, handleLibraryCall, readOpenProjectPid } from './library.mjs'

const require = createRequire(import.meta.url)
const here = path.dirname(fileURLToPath(import.meta.url))
const PACKAGED_SDK_REF = path.resolve(here, '../sdk-reference.json')
const WORKSPACE_SDK_REF = path.resolve(here, '../../editor-ui/src/studio/sdk/reference/sdk-reference.json')
const DEFAULT_SDK_REF = existsSync(PACKAGED_SDK_REF) ? PACKAGED_SDK_REF : WORKSPACE_SDK_REF
const PACKAGED_EXPORT_PROFILES = path.resolve(here, '../export-profiles.json')
const WORKSPACE_EXPORT_PROFILES = path.resolve(here, '../../editor-ui/src/studio/export/export-profiles.json')
const DEFAULT_EXPORT_PROFILES = existsSync(PACKAGED_EXPORT_PROFILES)
  ? PACKAGED_EXPORT_PROFILES
  : WORKSPACE_EXPORT_PROFILES
const EXPORT_PROFILES = JSON.parse(readFileSync(DEFAULT_EXPORT_PROFILES, 'utf8'))
const EXPORT_PROFILE_IDS = EXPORT_PROFILES.profiles.map((p) => p.id)
// The colours the app marks beats with (`editor-ui/src/studio/beats/mark.ts`).
const BEAT_COLOR = '#3B82F6'
const BAR_COLOR = '#F59E0B'
const STRONG_BEAT_THRESHOLD = 0.65
const DEFAULT_FPS = 30
const MAX_BACKUPS = 5
let cachedAddon = undefined
let cachedSdkRef = { path: null, entries: null, methods: null }
let cachedCommandCatalog = {
  cli: null,
  commands: null,
  cliOnlyCommands: null,
  cliSubcommands: null,
  effects: null,
  layerStyles: null,
  transitions: null,
}

async function checkOpenProjectWarning(projectPath) {
  const pid = await readOpenProjectPid(projectPath, { removeStale: true })
  if (pid !== null) {
    return `Project is currently open in the desktop app (PID ${pid}). The app will reload external changes or prompt on conflict if you have unsaved edits.`
  }
  return null
}

async function resolveProjectPath(explicitPath, env = process.env) {
  const candidate = explicitPath ?? env.EDITOR_PROJECT
  if (!candidate) {
    throw new Error('No project path provided: pass projectPath or set EDITOR_PROJECT.')
  }
  const abs = path.resolve(candidate)
  let stat = null
  try {
    stat = await fs.stat(abs)
  } catch (err) {
    if (err?.code === 'ENOENT') {
      throw new Error(`Project file does not exist: ${abs}`)
    }
    throw err
  }
  if (stat.isDirectory()) {
    const inside = path.join(abs, 'project.json')
    let insideStat = null
    try {
      insideStat = await fs.stat(inside)
    } catch (err) {
      if (err?.code !== 'ENOENT') throw err
    }
    if (insideStat?.isFile()) {
      return inside
    }
    throw new Error(`${abs} is a folder, not a project.json`)
  }
  if (!stat.isFile()) {
    throw new Error(`Project path is not a file: ${abs}`)
  }
  return abs
}

async function pruneOldBackups(backupDir) {
  try {
    const entries = await fs.readdir(backupDir)
    const jsons = entries.filter((name) => name.endsWith('.json')).sort()
    const excess = jsons.length - MAX_BACKUPS
    for (let i = 0; i < excess; i += 1) {
      await fs.rm(path.join(backupDir, jsons[i]), { force: true })
    }
  } catch {
    // Ignore cleanup errors if backups directory is absent.
  }
}

async function writeBackupSnapshot(filePath, content) {
  const dir = path.dirname(filePath)
  const backupDir = path.join(dir, 'backups')
  await fs.mkdir(backupDir, { recursive: true })
  const stamp = new Date().toISOString().replace(/[:.]/g, '-')
  const rand = crypto.randomBytes(3).toString('hex')
  const backupPath = path.join(backupDir, `${path.basename(filePath, '.json')}.${stamp}.${rand}.json`)
  await fs.writeFile(backupPath, content, 'utf8')
  await pruneOldBackups(backupDir)
  return backupPath
}

function parseCliStructuredError(err) {
  const rawStderr = typeof err?.stderr === 'string' ? err.stderr.trim() : ''
  const rawStdout = typeof err?.stdout === 'string' ? err.stdout.trim() : ''
  const candidate = rawStderr || rawStdout
  if (candidate) {
    try {
      const parsed = JSON.parse(candidate)
      if (parsed && typeof parsed === 'object' && typeof parsed.error === 'string') {
        if (parsed.error === 'revisionConflict') {
          const msg =
            parsed.message ||
            `Revision conflict: expected ${parsed.expected}, actual ${parsed.actual}`
          const error = new Error(msg)
          error.code = 'REVISION_CONFLICT'
          error.details = { expected: parsed.expected, actual: parsed.actual }
          return error
        }
        const msg = parsed.message || parsed.reason || parsed.what || parsed.error
        const error = new Error(String(msg))
        error.code = String(parsed.error).toUpperCase()
        error.details = parsed
        return error
      }
    } catch {
      // Fall through to plain message when stderr is not structured JSON.
    }
  }
  return new Error(rawStderr || (err instanceof Error ? err.message : String(err)))
}

const WORKER_IDLE_TIMEOUT_MS = 15_000
const WORKER_READY_TIMEOUT_MS = 5_000
const applyWorkers = new Map()
const unsupportedWorkerBins = new Set()
let workerExitHookRegistered = false

class ApplyWorkerClient {
  constructor(cli) {
    this.cli = cli
    this.child = null
    this.rl = null
    this.nextId = 1
    this.pending = null
    this.queue = Promise.resolve()
    this.idleTimer = null
    this.readyPromise = null
    this.closed = false
    this.everReady = false
  }

  _clearIdle() {
    if (this.idleTimer) {
      clearTimeout(this.idleTimer)
      this.idleTimer = null
    }
  }

  _scheduleIdle() {
    this._clearIdle()
    if (!this.child || this.pending) return
    this.child.unref?.()
    this.child.stdout?.unref?.()
    this.idleTimer = setTimeout(() => {
      this.close()
    }, WORKER_IDLE_TIMEOUT_MS)
    this.idleTimer.unref?.()
  }

  _ensureStarted() {
    if (this.child && !this.closed && this.readyPromise) return this.readyPromise
    this.closed = false
    const { file, finalArgs, env } = resolveCliSpawnConfig(this.cli, ['apply-worker'])
    const child = spawn(file, finalArgs, {
      env,
      stdio: ['pipe', 'pipe', 'ignore'],
      windowsHide: true,
    })
    this.child = child
    this.everReady = false
    const rl = readline.createInterface({ input: child.stdout, crlfDelay: Infinity })
    this.rl = rl

    let readySettled = false
    let resolveReady
    let rejectReady
    this.readyPromise = new Promise((resolve, reject) => {
      resolveReady = resolve
      rejectReady = reject
    })

    const readyTimer = setTimeout(() => {
      if (!readySettled) {
        readySettled = true
        this.close()
        rejectReady(new Error('WORKER_UNSUPPORTED'))
      }
    }, WORKER_READY_TIMEOUT_MS)
    readyTimer.unref?.()

    rl.on('line', (line) => {
      const trimmed = line.trim()
      if (!trimmed) return
      let parsed
      try {
        parsed = JSON.parse(trimmed)
      } catch {
        return
      }
      if (!this.everReady) {
        if (parsed && parsed.ready === true) {
          this.everReady = true
          clearTimeout(readyTimer)
          if (!readySettled) {
            readySettled = true
            resolveReady()
          }
          return
        }
        clearTimeout(readyTimer)
        if (!readySettled) {
          readySettled = true
          this.close()
          rejectReady(new Error('WORKER_UNSUPPORTED'))
        }
        return
      }
      if (this.pending && parsed.id === this.pending.id) {
        const current = this.pending
        this.pending = null
        current.resolve(parsed)
      }
    })

    const handleDisconnect = (reason) => {
      clearTimeout(readyTimer)
      this._clearIdle()
      this.closed = true
      if (this.child === child) {
        this.child = null
        this.rl = null
        this.readyPromise = null
      }
      if (!readySettled) {
        readySettled = true
        rejectReady(new Error(this.everReady ? reason : 'WORKER_UNSUPPORTED'))
      }
      if (this.pending) {
        const current = this.pending
        this.pending = null
        current.reject(new Error(reason))
      }
    }

    child.once('error', (err) => handleDisconnect(err.message || 'apply-worker spawn error'))
    child.once('exit', (code, signal) =>
      handleDisconnect(`apply-worker exited unexpectedly (${code ?? signal ?? 'closed'})`),
    )
    return this.readyPromise
  }

  request(payload) {
    const task = async () => {
      this._clearIdle()
      try {
        await this._ensureStarted()
      } catch (err) {
        if (err instanceof Error && err.message === 'WORKER_UNSUPPORTED') {
          return { unsupported: true }
        }
        throw err
      }
      if (!this.child || !this.child.stdin || this.child.stdin.destroyed) {
        return { unsupported: true }
      }
      this.child.ref?.()
      this.child.stdout?.ref?.()
      const id = this.nextId++
      const reply = await new Promise((resolve, reject) => {
        this.pending = { id, resolve, reject }
        this.child.stdin.write(`${JSON.stringify({ id, ...payload })}\n`, (err) => {
          if (err && this.pending?.id === id) {
            this.pending = null
            reject(err)
          }
        })
      })
      return reply
    }
    const next = this.queue.then(task, task)
    this.queue = next.then(
      () => {
        this._scheduleIdle()
      },
      () => {
        this._scheduleIdle()
      },
    )
    return next
  }

  close() {
    this._clearIdle()
    this.closed = true
    const child = this.child
    this.child = null
    this.readyPromise = null
    if (this.rl) {
      this.rl.close()
      this.rl = null
    }
    if (child) {
      try {
        child.stdin?.end()
      } catch {}
      if (!child.killed && child.exitCode === null) {
        try {
          child.kill()
        } catch {}
      }
    }
  }
}

export function closeMcpWorkers() {
  for (const worker of applyWorkers.values()) {
    worker.close()
  }
  applyWorkers.clear()
}

function getApplyWorker(cli) {
  if (unsupportedWorkerBins.has(cli)) return null
  if (!workerExitHookRegistered) {
    workerExitHookRegistered = true
    process.once('exit', closeMcpWorkers)
  }
  let worker = applyWorkers.get(cli)
  if (!worker) {
    worker = new ApplyWorkerClient(cli)
    applyWorkers.set(cli, worker)
  }
  return worker
}

async function applyRustCommands(projectPath, commandPayload, options = {}) {
  const started = performance.now()
  const isBatch = Array.isArray(commandPayload)
  const isObj = typeof commandPayload === 'object' && commandPayload !== null && !isBatch
  if (!isObj && !(isBatch && commandPayload.length > 0 && commandPayload.every((c) => typeof c === 'object' && c !== null && !Array.isArray(c)))) {
    throw new Error('`command` must be a Command object or `commands` must be a non-empty array of Command objects.')
  }
  if (
    options.baseRevision !== undefined &&
    (typeof options.baseRevision !== 'number' || !Number.isInteger(options.baseRevision) || options.baseRevision < 0)
  ) {
    throw new Error('`baseRevision` must be a non-negative integer.')
  }

  const cli = resolveEditorCliBin()
  const dryRun = Boolean(options.dryRun)
  const summary = Boolean(options.summary)
  const beforeText = dryRun ? null : await fs.readFile(projectPath, 'utf8')

  const formatResult = async (parsed) => {
    if (!dryRun && beforeText !== null) {
      await writeBackupSnapshot(projectPath, beforeText)
    }
    if (summary) {
      return {
        saved: Boolean(parsed.written),
        revision: parsed.revision,
        commandsApplied: parsed.commandsApplied,
        changedItemIds: parsed.changedItemIds,
        changedItemCount: parsed.changedItemCount,
        changedItemIdsTruncated: Boolean(parsed.changedItemIdsTruncated),
        warnings: parsed.warnings ?? [],
        ...(parsed.warningsTruncated ? { warningsTruncated: true } : {}),
        ...(options.label ? { label: options.label } : {}),
        durationMs: Math.round(performance.now() - started),
      }
    }
    return {
      saved: Boolean(parsed.written),
      revision: parsed.revision,
      delta: parsed.delta,
      ...(parsed.deltas !== undefined && { deltas: parsed.deltas }),
      ...(Array.isArray(parsed.warnings) && parsed.warnings.length > 0 && { warnings: parsed.warnings }),
      ...(options.label ? { label: options.label } : {}),
      durationMs: Math.round(performance.now() - started),
    }
  }

  const worker = getApplyWorker(cli)
  if (worker) {
    const reply = await worker.request({
      projectPath,
      command: commandPayload,
      ...(options.baseRevision !== undefined ? { baseRevision: options.baseRevision } : {}),
      dryRun,
      summary,
    })
    if (reply?.unsupported) {
      unsupportedWorkerBins.add(cli)
      applyWorkers.delete(cli)
    } else if (reply?.ok) {
      return formatResult(reply.result)
    } else {
      const errText = typeof reply?.error === 'string' ? reply.error : JSON.stringify(reply?.error ?? {})
      throw parseCliStructuredError({ stderr: errText })
    }
  }

  const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-cmd-'))
  const cmdFile = path.join(tmpDir, 'command.json')
  try {
    await fs.writeFile(cmdFile, JSON.stringify(commandPayload), 'utf8')
    const cliArgs = ['apply', projectPath, '--command', `@${cmdFile}`]
    if (options.baseRevision !== undefined) {
      cliArgs.push('--base-revision', String(options.baseRevision))
    }
    if (!dryRun) {
      cliArgs.push('--in-place')
    }
    if (summary) {
      cliArgs.push('--summary')
    }
    let stdout
    try {
      const res = await execEditorCli(cli, cliArgs, { maxBuffer: 10 * 1024 * 1024 })
      stdout = res.stdout
    } catch (err) {
      throw parseCliStructuredError(err)
    }
    return formatResult(JSON.parse(stdout))
  } finally {
    await fs.rm(tmpDir, { recursive: true, force: true })
  }
}

function loadNativeAddon(absPath) {
  if (absPath.endsWith('.node')) return require(absPath)
  const mod = { exports: {} }
  process.dlopen(mod, absPath)
  return mod.exports
}

let cachedAddonError = null
let cachedAddonPath = undefined

const BUILTIN_INPUT_COLOR_SPACES = new Set(['none', 'rec709', 'srgb', 'rec2020-hlg', 'rec2020-pq'])

function tryLoadAddon() {
  const addonPath = process.env.EDITOR_ADDON_PATH || ''
  if (cachedAddon !== undefined && cachedAddonPath === addonPath) return cachedAddon
  cachedAddonPath = addonPath
  if (!addonPath) {
    cachedAddonError = 'EDITOR_ADDON_PATH is not set'
    cachedAddon = null
    return null
  }
  if (!existsSync(addonPath)) {
    cachedAddonError = `native addon file does not exist at ${addonPath}`
    cachedAddon = null
    return null
  }
  try {
    cachedAddon = loadNativeAddon(path.resolve(addonPath))
    cachedAddonError = null
  } catch (err) {
    cachedAddonError = err instanceof Error ? err.message : String(err)
    cachedAddon = null
  }
  return cachedAddon
}

export function inspectHostProviderRequirements(projectJson) {
  let doc
  if (typeof projectJson === 'string') {
    try {
      doc = JSON.parse(projectJson)
    } catch {
      return { stabilizationClipIds: [], customInputColors: [] }
    }
  } else if (projectJson && typeof projectJson === 'object') {
    doc = projectJson
  } else {
    return { stabilizationClipIds: [], customInputColors: [] }
  }
  const stabilizationClipIds = []
  const customInputColors = new Set()
  const inspectScope = (tracks, items) => {
    const hiddenTracks = new Set(
      (Array.isArray(tracks) ? tracks : [])
        .filter((t) => t && t.visible === false && typeof t.id === 'string')
        .map((t) => t.id),
    )
    for (const item of Array.isArray(items) ? items : []) {
      if (!item || item.type !== 'video') continue
      if (typeof item.trackId === 'string' && hiddenTracks.has(item.trackId)) continue
      if (item.stabilization && item.stabilization.enabled === true) {
        stabilizationClipIds.push(typeof item.id === 'string' ? item.id : 'video')
      }
      if (typeof item.inputColor === 'string') {
        const trimmed = item.inputColor.trim()
        if (trimmed.length > 0 && !BUILTIN_INPUT_COLOR_SPACES.has(trimmed.toLowerCase())) {
          customInputColors.add(trimmed)
        }
      }
    }
  }
  inspectScope(doc?.timeline?.tracks, doc?.timeline?.items)
  if (Array.isArray(doc?.timeline?.compositions)) {
    for (const comp of doc.timeline.compositions) {
      inspectScope(comp?.tracks, comp?.items)
    }
  }
  return {
    stabilizationClipIds,
    customInputColors: [...customInputColors].sort(),
  }
}

export function assertGenericCliFallbackAllowed(projectJson, toolName) {
  const { stabilizationClipIds, customInputColors } = inspectHostProviderRequirements(projectJson)
  if (stabilizationClipIds.length === 0 && customInputColors.length === 0) return
  const reasons = []
  if (stabilizationClipIds.length > 0) {
    reasons.push(`stabilization enabled on clip(s): ${stabilizationClipIds.join(', ')}`)
  }
  if (customInputColors.length > 0) {
    reasons.push(`custom inputColor space(s): ${customInputColors.join(', ')}`)
  }
  const addonStatus = cachedAddonError ?? 'host addon is not loaded'
  const hint = process.env.EDITOR_HOST_ADDON_HINT
    ? ` ${process.env.EDITOR_HOST_ADDON_HINT}`
    : ' Configure EDITOR_ADDON_PATH to point to the host native addon providing these stages/color spaces.'
  const err = new Error(
    `Refusing generic editor-cli fallback for \`${toolName}\`: this project requires host addon providers (${reasons.join('; ')}), but ${addonStatus}.${hint}`,
  )
  err.code = 'HOST_ADDON_REQUIRED'
  throw err
}

function resolveProjectMediaMap(projectJson, projectDir) {
  const doc = JSON.parse(projectJson)
  const resolved = {}
  if (doc && typeof doc.media === 'object' && doc.media !== null) {
    for (const [id, raw] of Object.entries(doc.media)) {
      if (typeof raw === 'string' && raw.length > 0) {
        resolved[id] = path.isAbsolute(raw) ? raw : path.resolve(projectDir, raw)
      }
    }
  }
  const mutedTracks = new Set(
    Array.isArray(doc?.timeline?.tracks)
      ? doc.timeline.tracks.filter((t) => t?.muted === true && typeof t?.id === 'string').map((t) => t.id)
      : [],
  )
  const itemHasAudio = (item, compMutedTracks) =>
    !compMutedTracks.has(item?.trackId) &&
    (item?.type === 'audio' ||
      (item?.type === 'video' &&
        item?.muted !== true &&
        item?.embeddedAudioMuted !== true &&
        (typeof item?.volume !== 'number' || item.volume > -59.9)))
  const topHasAudio = Array.isArray(doc?.timeline?.items) && doc.timeline.items.some((item) => itemHasAudio(item, mutedTracks))
  const compHasAudio =
    Array.isArray(doc?.timeline?.compositions) &&
    doc.timeline.compositions.some((comp) => {
      const compMuted = new Set(
        Array.isArray(comp?.tracks)
          ? comp.tracks.filter((t) => t?.muted === true && typeof t?.id === 'string').map((t) => t.id)
          : [],
      )
      return Array.isArray(comp?.items) && comp.items.some((item) => itemHasAudio(item, compMuted))
    })
  const hasAudio = topHasAudio || compHasAudio
  return { resolvedMedia: resolved, hasAudio }
}

function parseEnvJsonArray(raw) {
  if (!raw) return []
  try {
    const parsed = JSON.parse(raw)
    return Array.isArray(parsed) ? parsed : []
  } catch {
    return []
  }
}

function builtinGuideEntries() {
  const entries = [
    {
      title: 'Twixtor & Optical Flow Slow Motion + Speed Ramps',
      source: 'guide',
      location: 'guide://retime/optical-flow',
      aliases: [
        'twixtor',
        'optical flow',
        'optical-flow',
        'slow motion',
        'slowmo',
        'speed ramp',
        'speed curve',
        'frame interpolation',
      ],
      text: 'Enable Twixtor-style optical flow frame interpolation and speed ramps via `run` with `commands: [{ op: "setSpeedCurve", itemId: "<clipId>", keys: [{ frame: 0, speed: 4, ease: "smooth" }, { frame: 30, speed: 0.45 }, { frame: 60, speed: 4 }] }, { op: "setMotionBlur", itemId: "<clipId>", motionBlur: { shutterDegrees: 180, smoothSlowMotion: "optical-flow", flowDetail: "high", flowEdges: "nearest" } }]`. Non-constant `setSpeedCurve` ramps auto-mute embedded video audio and recalculate clip duration.',
    },
    {
      title: 'RSMB & Vector Motion Blur (Shutter Angle 0..360)',
      source: 'guide',
      location: 'guide://retime/rsmb-vector-blur',
      aliases: [
        'rsmb',
        'reelsmart',
        'reelsmart motion blur',
        'vector motion blur',
        'vector blur',
        'motion blur',
        'shutter angle',
        'shutterDegrees',
      ],
      text: 'Apply ReelSmart Motion Blur (RSMB) style pixel-velocity vector motion blur via `run` with `{ op: "setMotionBlur", itemId: "<clipId>", motionBlur: { shutterDegrees: 180 } }` or `{ op: "patchItems", patchesJson: JSON.stringify([{ id: "<clipId>", motionBlur: { shutterDegrees: 180 } }]) }` (180 degrees equals RSMB 0.5 shutter, range 0..360). Combine with `smoothSlowMotion: "optical-flow"` for both motion blur and slow-motion frame synthesis.',
    },
    {
      title: 'Music Beat Detection & Rhythm Markers (Native BPM)',
      source: 'guide',
      location: 'guide://audio/beats',
      aliases: [
        'beats',
        'beat',
        'beat detection',
        'bpm',
        'rhythm',
        'tempo',
        'onset',
        'kick',
        'librosa',
        'markers',
        'setMarkers',
      ],
      text: 'Use the native `beats` MCP tool (pass `mediaPath`, or `clipId` + `projectPath`) to find the tempo, the beats and the bars of a song as timeline frames; `writeMarkers: true` also marks them in `project.timeline.markers`. To cut on the music, cut at `barFrames`, where the bars start. You can also replace markers directly via `run` with `{ op: "setMarkers", markers: [{ id, frame, label?, color? }] }`. Never shell out to librosa or python.',
    },
    {
      title: 'Dead Time, Scene Cuts & Best Stretches of a Take',
      source: 'guide',
      location: 'guide://editorial/scenes',
      aliases: [
        'scenes',
        'scene detection',
        'cut detection',
        'dead time',
        'still',
        'highlights',
        'best moments',
        'pyscenedetect',
      ],
      text: 'Before cutting a long take, call `cli` with `{ subcommand: "scenes", args: ["<file>"] }` (in a terminal, `scenes <file>`). `segments` covers the whole file: `still` is dead time and `dark` is near black, so keep the `moving` ones. `cuts` are the hard cuts already in the file. `best` ranks windows of `--clip` seconds (default 6, up to `--count` 10) by how smooth and sharp their movement is: it does not know what the shot is of, so look at a `frame` of each before you keep it. Times are seconds of the file: a clip that starts there has `sourceStart` = seconds x the fps of the file.',
    },
    {
      title: 'Editorial 3/4-Point Editing & Ripple/Roll/Slip/Slide Trims',
      source: 'guide',
      location: 'guide://editorial/nle-trim',
      aliases: [
        'editorial',
        'nle',
        'insert',
        'overwrite',
        'insertEdit',
        'overwriteEdit',
        'ripple',
        'rippleTrim',
        'roll',
        'rollTrim',
        'slip',
        'slipTrim',
        'slide',
        'slideTrim',
        'splitItems',
        'edgeTrim',
        'three-point',
        'four-point',
        'fitToFill',
      ],
      text: 'Execute classic NLE editorial moves atomically via `run`: `insertEdit` and `overwriteEdit` (3/4-point edits with `fit: "trim" | "fitToFill"`, sync-locked tracks, and linked audio/video pairs), `splitItems`, `edgeTrim`, `rippleTrim`, `rollTrim`, `slipTrim`, and `slideTrim`. Keyframes, speed curves, composition offsets, subtitles, and transitions adapt automatically; removed transitions are reported in `delta.transitionBreakages`.',
    },
    {
      title: 'GPU Effects, Secondary Color, Keyers, Transitions & LUTs',
      source: 'guide',
      location: 'guide://effects/gpu-and-color',
      aliases: [
        'gpu effects',
        'effects',
        'transitions',
        'lut',
        'cube',
        'color grading',
        'secondary color',
        'hue curves',
        'gpu-hue-curves',
        'color match',
        'gpu-color-match',
        'qualifier',
        'power window',
        'adjustment layer',
        'glow',
        'blur',
        'vignette',
        'crt',
        'vhs',
        'chroma key',
        'luma key',
        'green screen',
      ],
      text: 'Apply native GPU & warp effects via `run` using `addEffect` (`{ op: "addEffect", itemId, effectId, kind, params }`), `updateEffectParam` (`number | boolean | string`), `setEffectEnabled`, `reorderEffects`, and `removeEffect`. Call `catalog({ category: "effects" })` to list every built-in `gpu-*` effect ID, parameter key/type, and every transition presentation (`addTransition`). Includes secondary grading (`gpu-hue-curves`, `gpu-color-match`, `gpu-secondary-qualifier`, `gpu-power-window`, `gpu-curves`, `gpu-color-wheels`, `gpu-lut`), upgraded keyers (`gpu-chroma-key`, `gpu-luma-key`), and cross-layer effects (`gpu-displacement-map`, `gpu-set-matte`, `gpu-compound-blur`, `gpu-calculations`). Adjustment layers (`addLayer` with `payload: { kind: "adjustment" }`) grade tracks below them.',
    },
    {
      title: 'Color Management (OpenColorIO / ACEScg), Float32 Working Space & HDR PQ/HLG',
      source: 'guide',
      location: 'guide://color/ocio-float32-hdr',
      aliases: [
        'ocio',
        'opencolorio',
        'colorManagement',
        'color management',
        'aces',
        'acescg',
        'rec2020',
        'float32',
        'float16',
        'workingFormat',
        'scene-linear',
        'hdr',
        'pq',
        'hlg',
        'bt2390',
      ],
      text: 'Switch project compositing between default display-referred `float16` (`Rgba16Float`) and unclamped `float32` (`Rgba32Float`), and enable OpenColorIO scene-linear color management (built-in pinned `ocio://` ACES 2.0 configs or local `.ocio` files) via `run`: `{ op: "setProjectMetadata", workingFormat: "float32", colorManagement: { config: "...", workingSpace: "ACEScg", display: "...", view: "...", hdrView: "..." } }` (`hdrView` is required; pass `colorManagement: null` to disable). Export 10-bit HDR10/HLG via `export({ codec: "hevc_main10", hdr: "pq" | "hlg" })`.',
    },
    {
      title: 'Keyframes, Easy Ease, Masks, Track Mattes, Layer Styles, Shapes & Lottie',
      source: 'guide',
      location: 'guide://animation/keyframes-and-layers',
      aliases: [
        'keyframe',
        'keyframes',
        'easy ease',
        'cubic-bezier',
        'spring',
        'easing',
        'mask',
        'track matte',
        'trackMatte',
        'mask expansion',
        'layer style',
        'layerStyle',
        'dropShadow',
        'innerShadow',
        'outerGlow',
        'innerGlow',
        'bevel',
        'stroke',
        'time remap',
        'setTimeRemap',
        'shape',
        'repeater',
        'wiggle paths',
        'merge paths',
        'auto-orient',
        'title',
        'lottie',
        'corner pin',
        'fit',
        'setFit',
        'contain',
        'cover',
        'stretch',
        'letterbox',
      ],
      text: 'Animate any transform, crop, mask, layer style, 3D, or effect parameter via `run` with `setKeyframe` (`easing`: `"linear"`, `"ease-in"`, `"ease-out"`, `"ease-in-out"`, `"hold"`, `"cubic-bezier"`, `"spring"`), `removeKeyframe`, `clearKeyframeLane`, and `setPropertyLink`. Crop keyframes (`cropLeft`, `cropRight`, `cropTop`, `cropBottom`) are in pixels of the source, or of the layer box for text and shapes, while the static `crop` of a layer holds 0-1 fractions. Give a design composition `"editorKind": "composite-2d"` so a person can open it in the Motion workspace; without it the app shows it as a cut of clips. Control how video and image layers fit their transform box in 2D and 3D via `setFit` (`fit`: `"contain"` default letterboxed in 2D and on 3D videos, `"cover"` center-cropped to fill, `"stretch"` fill without preserving aspect ratio, or `null` to clear; plain 3D images without an explicit `fit` keep filling their box as `"stretch"` unless `fit` is set). Configure boolean masks (`setMaskBooleanMode`: `add`/`subtract`/`intersect`/`difference`, `setMaskExpansion`), Track Mattes (alpha/luma matte fields on layers), 6 GPU Layer Styles (`addLayerStyle` with `kind`: `"dropShadow"` | `"innerShadow"` | `"outerGlow"` | `"innerGlow"` | `"bevel"` | `"stroke"`), precomp Time Remapping (`setTimeRemap`), procedural shape operators (Repeater, Wiggle Paths, Zig-Zag, Round Corners, Offset Paths, Merge Paths booleans), Auto-Orient Along Path, and Lottie vector layers.',
    },
    {
      title: 'Text Animators, Text-on-Path & Unicode/BiDi Typography',
      source: 'guide',
      location: 'guide://text/animators-and-paths',
      aliases: [
        'text animator',
        'addTextAnimator',
        'setTextAnimators',
        'setTextPath',
        'text on path',
        'bezier text',
        'textPadding',
        'text padding',
        'fontWeight',
        'font weight',
        'bidi',
        'rtl',
        'cjk',
        'arabic',
        'emoji',
        'variable font',
        'typography',
      ],
      text: 'Text and subtitle layers default to `textPadding: 16` (16 px inner box padding on all sides; set `textPadding: 0` via `insertItems` or `patchItems` for flush edges). `fontWeight` accepts `normal`, `medium`, `semibold`, `bold`, or CSS numeric weights `100`–`900` (number or string): `400`→`normal`, `500`→`medium`, `600`→`semibold`, `700`→`bold`; `100`–`300` map to `normal` (400) and `800`–`900` map to `bold` (700) with a project warning, and saving normalizes to the canonical weight name. Build After Effects-style per-character/word/line text animations via `run` using `addTextAnimator`, `removeTextAnimator`, `setTextAnimators` (range selectors + per-character transform/tracking/fill/opacity), and `setTextPath` (Bézier path text layout). The native `editor-text` engine supports Unicode BiDi/RTL, Arabic/CJK shaping, per-glyph font fallback, color emoji, and variable fonts.',
    },
    {
      title: 'After Effects Expressions, Expression Controls & Motion Graphics Templates',
      source: 'guide',
      location: 'guide://compositing/expressions-and-templates',
      aliases: [
        'expression',
        'expressions',
        'wiggle',
        'loopOut',
        'sourceRectAtTime',
        'expression control',
        'setPropertyExpression',
        'setExpressionControl',
        'setCompositionControls',
        'setCompositionControlOverride',
        'importTemplatePackage',
        'mogrt',
        'template',
        'lower third',
      ],
      text: 'Attach AE-compatible expressions to any property via `run` with `setPropertyExpression` (`wiggle`, `loopOut`, `valueAtTime`, `sourceRectAtTime`, `linear`, `ease`, `toComp`, `comp().layer().effect()`). Define layer controls (`setExpressionControl`: `slider`, `point`, `point3d`, `angle`, `checkbox`, `color`, `layer`), promote template controls on a composition (`setCompositionControls`), override per instance (`setCompositionControlOverride`), and package/import templates (`editor template ...` CLI + `importTemplatePackage`).',
    },
    {
      title: 'Audio Mixer, WSOLA Time-Stretch, DSP Suite, Loudness & CLAP/VST3/AU Plugins',
      source: 'guide',
      location: 'guide://audio/wsola-fades-ducking',
      aliases: [
        'audio',
        'wsola',
        'audio fade',
        'ducking',
        'audioDucking',
        'volume',
        'pitch',
        'audioPitchSemitones',
        'audioPitchCents',
        'eq',
        'compressor',
        'limiter',
        'gate',
        'de-esser',
        'loudness',
        'lufs',
        'voice isolation',
        'mixer',
        'submix bus',
        'send',
        'automation',
        'channel mapping',
        'clap',
        'vst3',
        'audiounit',
      ],
      text: 'Constant clip speed changes preserve pitch with native WSOLA audio stretching; edit clip `speed`, `volume` (dB), `audioFadeIn`/`audioFadeOut` (seconds), `audioPitchSemitones`, `audioPitchCents`, and `audioDucking` via `patchItems` (`{ op: "patchItems", patchesJson: JSON.stringify([{ id: "<clipId>", ... }]) }`). Build multi-bus mixes via `run`: `addAudioBus`, `removeAudioBus`, `updateMixerStrip`, `setAudioSend`, `removeAudioSend`, `setAutomation`, `recordAutomation`, and `mapClipChannels`. Configure the 7-stage channel-strip DSP suite & voice isolation (`setStripDsp`, `updateStripDsp`, `bypassStripDsp`, `reorderStripDsp`, `normalizeStripLoudness`) and out-of-process CLAP/VST3/AU plugins with automatic PDC (`addAudioPlugin`, `setAudioPluginParam`, `bypassAudioPlugin`, `reorderAudioPlugins`, `removeAudioPlugin`). Measure file ITU-R BS.1770 LUFS/True Peak with `editor loudness <file> [--from <seconds>] [--to <seconds>]`.',
    },
    {
      title: 'Text-Based Editing, Local Whisper Transcription & SRT/WebVTT/ASS Captions',
      source: 'guide',
      location: 'guide://audio/transcript-and-captions',
      aliases: [
        'transcript',
        'text-based editing',
        'deleteSourceRanges',
        'cut words',
        'remove pauses',
        'filler words',
        'captions',
        'subtitles',
        'srt',
        'vtt',
        'webvtt',
        'ass',
        'whisper',
      ],
      text: 'Cut spoken words, sentences, or silences directly from source media times via `run` with `{ op: "deleteSourceRanges", itemId, ranges: [{ start, end }], rippleTrackIds?, lockedTrackIds? }` (or multi-clip `cuts: [{ itemId, ranges }]`). Local CLI helpers (zero unrequested downloads): `editor transcribe <media> --out <transcript.json> [--models <root>] [--runtime <onnxruntime>]`, `editor captions <project.json> --media-id <id> --transcript <transcript.json> --out <file.srt|.vtt|.ass>`, and `editor subtitles <in> --out <out>`.',
    },
    {
      title: 'Vertical Presets › TikTok & YouTube Shorts (1080x1920)',
      source: 'guide',
      location: 'guide://presets/vertical',
      aliases: ['tiktok', 'youtube shorts', 'reels', 'vertical', '9:16', '1080x1920'],
      text: 'Set canvas size to 1080x1920 (9:16) via `run` with `{ op: "setProjectMetadata", width: 1080, height: 1920 }` for vertical exports like TikTok, Instagram Reels, and YouTube Shorts.',
    },
    {
      title: 'Export Codecs & Persistent Render Queue › Hardware, Alpha, DNxHR, AV1 & Image Sequences',
      source: 'guide',
      location: 'guide://export/codecs',
      aliases: [
        'export',
        'codec',
        'hevc',
        'h264',
        'prores',
        'prores 4444',
        'alpha',
        'transparent',
        'webm',
        'vp9',
        'exr',
        'openexr',
        'png sequence',
        'dnxhr',
        'av1',
        '10-bit',
        'p010',
        'aac',
        'pcm',
        'opus',
        'render queue',
        'render-queue',
      ],
      text: 'Export codecs supported natively via the `export` tool: `hevc` / `hevc_main10` (HEVC Main 10 P010 + optional HDR `pq`/`hlg`), `h264` (NV12), `prores422` / `prores_422` / `prores422hq` / `prores_422_hq` (macOS), `prores_4444` / `prores4444` (alpha-preserving 10-bit 4:4:4:4), `webm_vp9_alpha` / `vp9_alpha` (WebM VP9 with alpha + Opus), `exr_16f` / `exr_32f` (OpenEXR RGBA sequence + optional WAV sidecar), `png_8` / `png_16` (PNG RGBA sequence), `dnxhr_hq` / `dnxhr_hqx` / `dnxhr_444` (Avid DNxHR mastering), and `av1` (NVENC on Windows with SVT-AV1 fallback, SVT-AV1 on macOS). Alpha modes: `none`, `straight`, `premultiplied`. Audio codecs: `aac`, `pcm_s16le`, `pcm_s24le`, `opus`, `none`. Manage batch export jobs via `editor render-queue <list|enqueue|run|cancel|retry|remove|clear-completed> --store <render-queue.json>`.',
    },
    {
      title: '3D Compositor, Lights, glTF, GPU Particles, Warps & 3D Camera Tracker',
      source: 'guide',
      location: 'guide://scene3d/particles-and-camera-tracker',
      aliases: [
        '3d',
        'scene3d',
        'camera',
        'light',
        'shadow',
        'extrusion',
        'gltf',
        'glb',
        'particles',
        'camera tracker',
        'sfm',
        'planar track',
        'point track',
        'mask track',
        'puppet',
        'warp',
        'liquify',
      ],
      text: 'Promote layers to 3D via `run` commands `setLayer3d` and `setTransform3d`; add 1/2-node cameras (`addCamera`, `updateCamera`, `removeCamera`) and move them with `steerCamera` (orbit, pan, dolly, look, or aim, frame and focus on a layer) instead of computing angles; add lights with 2x2 PCF shadows (`addLight3d`, `updateLight3d`, `removeLight3d`), 3D nulls (`addNull3d`), watertight extrusion (`setExtrusion`), and PBR glTF 2.0 models (`addGltfModel`). Configure deterministic 3D GPU particles on a layer via `patchItems` (`{ op: "patchItems", patchesJson: JSON.stringify([{ id: "<layerId>", metadataPatch: { particleSystem: { ... } } }]) }`); add ARAP/Mesh/Bezier/Liquify warps (`gpu-puppet`, `gpu-puppet-pin`, `gpu-mesh-warp`, `gpu-bezier-warp`, `gpu-liquify`) via `addEffect` + `updateEffectParam`. Apply 2D, planar, mask, and pure-Rust SfM 3D camera solves via `applyPointTrack`, `applyPlanarTrack`, `applyMaskTrack`, and `applyCameraSolve`.',
    },
    {
      title: 'Multicam Editing › Audio/Timecode Sync, Live Grid & Flatten',
      source: 'guide',
      location: 'guide://editorial/multicam',
      aliases: ['multicam', 'multi-cam', 'angle', 'camera angle', 'sync', 'flatten'],
      text: 'Create synchronized multi-angle sequences via `run` with `createMulticamSequence`, record or roll angle switches and audio routing with `switchMulticamAngle`, and commit the edit to standard tracks losslessly (undoable) via `flattenMulticam`.',
    },
    {
      title: 'Editorial Interchange & Project Collect › OTIO, FCPXML, EDL, AAF & AE Bridge',
      source: 'guide',
      location: 'guide://interchange/otio-fcpxml-edl-aaf',
      aliases: [
        'interchange',
        'otio',
        'opentimelineio',
        'fcpxml',
        'edl',
        'aaf',
        'after effects',
        'ae bridge',
        'collect',
        'archive',
      ],
      text: 'Exchange projects with other NLEs natively via `editor interchange export <project.json> --out <file.otio|.fcpxml|.edl|.aaf>` and `editor interchange import <file.otio|.fcpxml|.edl|.aaf|.json> --out <project.json>` (including After Effects ExtendScript JSON bridge exports). Package self-contained project archives with Collect Project Files in the desktop app.',
    },
    {
      title: 'Runtime Plugins › OpenFX 1.5, Sandboxed WASM Effects & CLAP/VST3/AU Audio',
      source: 'guide',
      location: 'guide://plugins/ofx-wasm-audio',
      aliases: [
        'plugin',
        'plugins',
        'openfx',
        'ofx',
        'wasm',
        'wasmtime',
        'clap',
        'vst3',
        'audiounit',
        'au',
        'dsp',
        'voice isolation',
        'pdc',
      ],
      text: 'Host crash-isolated OpenFX 1.5 and sandboxed `wasmtime` WASM video effects via `addEffect` and `updateEffectParam` (`number | boolean | string` values). Configure 7-stage mixer strip DSP and voice isolation via `setStripDsp`, `updateStripDsp`, `bypassStripDsp`, `reorderStripDsp`, and `normalizeStripLoudness`, and manage out-of-process CLAP/VST3/AU audio inserts with automatic PDC via `addAudioPlugin`, `setAudioPluginParam`, `bypassAudioPlugin`, `reorderAudioPlugins`, and `removeAudioPlugin`.',
    },
  ]

  for (const item of parseEnvJsonArray(process.env.EDITOR_MCP_EXTRA_GUIDES)) {
    if (item && typeof item.title === 'string' && typeof item.text === 'string') {
      entries.push({
        title: item.title,
        source: typeof item.source === 'string' ? item.source : 'guide',
        location: typeof item.location === 'string' ? item.location : 'guide://extra',
        ...(Array.isArray(item.aliases) && { aliases: item.aliases }),
        ...(Array.isArray(item.replaces) && { replaces: item.replaces }),
        text: item.text,
      })
    }
  }
  return entries
}

function builtinCapabilities() {
  const base = [
    {
      id: 'optical-flow-twixtor',
      category: 'retime',
      title: 'Twixtor-style Optical Flow Slow Motion',
      tool: 'run',
      aliases: ['twixtor', 'optical flow', 'slow motion', 'frame interpolation'],
      replaces: ['twixtor', 'ffmpeg minterpolate', 'rife', 'topaz video ai'],
      howTo: 'Call `run` with `{ command: { op: "setMotionBlur", itemId: "<clipId>", motionBlur: { shutterDegrees: 180, smoothSlowMotion: "optical-flow", flowDetail: "high", flowEdges: "nearest" } } }` or `{ command: { op: "patchItems", patchesJson: JSON.stringify([{ id: "<clipId>", motionBlur: { shutterDegrees: 180, smoothSlowMotion: "optical-flow", flowDetail: "high", flowEdges: "nearest" } }]) } }`.',
    },
    {
      id: 'rsmb-vector-motion-blur',
      category: 'retime',
      title: 'RSMB-style Vector Motion Blur',
      tool: 'run',
      aliases: ['rsmb', 'reelsmart motion blur', 'vector motion blur', 'shutter angle'],
      replaces: ['rsmb', 'reelsmart motion blur', 'after effects pixel motion blur'],
      howTo: 'Call `run` with `{ command: { op: "setMotionBlur", itemId: "<clipId>", motionBlur: { shutterDegrees: 180 } } }` or `{ command: { op: "patchItems", patchesJson: JSON.stringify([{ id: "<clipId>", motionBlur: { shutterDegrees: 180 } }]) } }` (0..360 degrees; 180 = RSMB 0.5).',
    },
    {
      id: 'speed-ramps-retime',
      category: 'retime',
      title: 'Speed Ramps & Constant Retiming',
      tool: 'run',
      aliases: ['speed ramp', 'speed curve', 'retime', 'time remapping'],
      replaces: ['ffmpeg setpts', 'premiere time remapping'],
      howTo: 'Call `run` with `{ command: { op: "setSpeedCurve", itemId: "<clipId>", keys: [{ frame: 0, speed: 4, ease: "smooth" }, { frame: 30, speed: 0.45 }, { frame: 60, speed: 4 }] } }` for variable speed ramps (auto-mutes embedded audio and recalculates duration), `patchItems` setting `speed` for constant retiming, or `setTimeRemap` on composition layers.',
    },
    {
      id: 'editorial-nle-trim',
      category: 'timeline',
      title: 'Editorial 3/4-Point Editing & Ripple/Roll/Slip/Slide Trims',
      tool: 'run',
      aliases: ['editorial', 'nle', 'insert', 'overwrite', 'ripple', 'roll', 'slip', 'slide', 'trim', 'fitToFill'],
      replaces: ['premiere pro trim', 'ffmpeg concat'],
      howTo: 'Call `run` with `insertEdit`, `overwriteEdit`, `rippleTrim`, `rollTrim`, `slipTrim`, or `slideTrim` (see `commands` for exact parameters).',
    },
    {
      id: 'music-beat-detection',
      category: 'audio',
      title: 'Native Music Beat Detection & Timeline Markers',
      tool: 'beats',
      aliases: ['beats', 'beat detection', 'bpm', 'rhythm', 'tempo', 'markers', 'setMarkers'],
      replaces: ['librosa', 'aubio', 'madmom', 'essentia', 'python beat detection script'],
      howTo: 'Call `beats` with `{ mediaPath }` or `{ clipId, projectPath, writeMarkers: true }`; cut at `barFrames` to land on the bar; inspect markers via `run({ inspect: true })` or replace them via `run({ command: { op: "setMarkers", markers: [...] } })`.',
    },
    {
      id: 'audio-wsola-fades-ducking',
      category: 'audio',
      title: 'Audio WSOLA Time-Stretch, Fades & Ducking',
      tool: 'run',
      aliases: ['wsola', 'audio fade', 'ducking', 'volume', 'pitch'],
      replaces: ['ffmpeg atempo', 'sox', 'pydub'],
      howTo: 'Call `run` with `{ command: { op: "patchItems", patchesJson: JSON.stringify([{ id: "<clipId>", ... }]) } }` setting `speed` (pitch-preserving WSOLA), `volume` (dB), `audioFadeIn`/`audioFadeOut` (seconds), `audioPitchSemitones`, `audioPitchCents`, or `audioDucking`.',
    },
    {
      id: 'audio-mixer-buses-automation',
      category: 'audio',
      title: 'Track Mixer: Submix Buses, Sends, Automation Lanes & Multichannel Routing',
      tool: 'run',
      aliases: ['mixer', 'submix', 'bus', 'send', 'automation', 'pan', 'channel map', 'multichannel', 'stems'],
      replaces: ['ffmpeg pan', 'ffmpeg amerge', 'ffmpeg channelsplit', 'sox remix'],
      howTo: 'Call `run` with `addAudioBus`, `removeAudioBus`, `updateMixerStrip`, `setAudioSend`, `removeAudioSend`, `setAutomation`, `recordAutomation`, or `mapClipChannels`.',
    },
    {
      id: 'audio-dsp-loudness-plugins',
      category: 'audio',
      title: '8-Stage Audio DSP Rack, LUFS Loudness, Voice Isolation & CLAP/VST3/AU Plugins',
      tool: 'run',
      aliases: ['dsp', 'eq', 'compressor', 'limiter', 'gate', 'de-esser', 'lufs', 'loudness', 'voice isolation', 'clap', 'vst3', 'audiounit', 'au', 'pdc'],
      replaces: ['ffmpeg loudnorm', 'ffmpeg afftdn', 'rnnoise', 'audacity'],
      howTo: 'Call `run` with `setStripDsp`, `updateStripDsp`, `bypassStripDsp`, `reorderStripDsp`, `normalizeStripLoudness`, `addAudioPlugin`, `setAudioPluginParam`, `bypassAudioPlugin`, `reorderAudioPlugins`, or `removeAudioPlugin`. Measure file LUFS via `editor loudness <file> [--from <seconds>] [--to <seconds>]`.',
    },
    {
      id: 'transcript-text-cuts-captions',
      category: 'audio',
      title: 'Text-Based Editing: Cut Words, Sentences & Pauses by Transcript Times; SRT/WebVTT/ASS Captions',
      tool: 'run',
      aliases: ['transcript', 'text-based editing', 'cut words', 'remove pauses', 'filler words', 'captions', 'subtitles', 'srt', 'vtt', 'webvtt', 'ass', 'whisper'],
      replaces: ['descript', 'ffmpeg silenceremove', 'auto-editor', 'whisper.cpp', 'ffmpeg subtitles'],
      howTo: 'Call `run` with `{ command: { op: "deleteSourceRanges", itemId: "cam", ranges: [{ start: 3.5, end: 5.0 }], rippleTrackIds: ["titles"] } }`. Local CLI helpers: `editor transcribe`, `editor captions`, and `editor subtitles`.',
    },
    {
      id: 'gpu-color-grading',
      category: 'color',
      title: 'Native 16-bit/32-bit GPU Color Grading, Secondary Curves, Shot Match, Keyers & LUTs',
      tool: 'run',
      aliases: ['color grading', 'lut', 'cube', 'curves', 'hue curves', 'color match', 'color wheels', 'qualifier', 'power window', 'chroma key', 'luma key', 'adjustment layer'],
      replaces: ['ffmpeg lut3d', 'ffmpeg eq', 'davinci resolve'],
      howTo: 'Call `run` with `addEffect` (`gpu-lut`, `gpu-curves`, `gpu-hue-curves`, `gpu-color-match`, `gpu-color-wheels`, `gpu-secondary-qualifier`, `gpu-power-window`, `gpu-levels`, `gpu-temperature`, `gpu-chroma-key`, `gpu-luma-key`) and `updateEffectParam`.',
    },
    {
      id: 'color-management-ocio-hdr',
      category: 'color',
      title: 'OpenColorIO Scene-Linear Color Management (ACEScg), Float32 Pipeline & HDR PQ/HLG',
      tool: 'run',
      aliases: ['ocio', 'opencolorio', 'aces', 'acescg', 'float32', 'workingFormat', 'colorManagement', 'hdr', 'pq', 'hlg'],
      replaces: ['ocio cli', 'ffmpeg zscale', 'ffmpeg tonemap'],
      howTo: 'Call `run` with `{ command: { op: "setProjectMetadata", workingFormat: "float32", colorManagement: { config, workingSpace, display, view, hdrView } } }` (or `colorManagement: null` to disable), and export HDR with `export({ codec: "hevc_main10", hdr: "pq" | "hlg" })`.',
    },
    {
      id: 'gpu-effects-transitions',
      category: 'effects',
      title: 'Native WGSL GPU & Warp Effects + Cut Transitions',
      tool: 'run',
      aliases: ['gpu effects', 'effects', 'transitions', 'glow', 'blur', 'crt', 'vhs', 'chroma key', 'displacement map', 'set matte', 'compound blur', 'calculations'],
      replaces: ['ffmpeg vf', 'ffmpeg xfade', 'imagemagick'],
      howTo: 'Call `run` with `addEffect` / `updateEffectParam` / `setEffectEnabled` / `reorderEffects` or `addTransition` (`catalog({ category: "effects" })` lists every effect kind + params and every transition).',
    },
    {
      id: 'warp-puppet-liquify',
      category: 'effects',
      title: 'ARAP Puppet Pin, Mesh Warp, Bezier Warp & Liquify Distortions',
      tool: 'run',
      aliases: ['puppet', 'puppet pin', 'arap', 'mesh warp', 'bezier warp', 'liquify', 'warp', 'distortion'],
      replaces: ['after effects puppet pin', 'after effects liquify', 'after effects mesh warp'],
      howTo: 'Call `run` with `{ command: { op: "addEffect", itemId, effectId, kind: "gpu-puppet" | "gpu-mesh-warp" | "gpu-bezier-warp" | "gpu-liquify", params } }` and `updateEffectParam`.',
    },
    {
      id: 'runtime-video-plugins-ofx-wasm',
      category: 'effects',
      title: 'Crash-Isolated OpenFX 1.5 & Sandboxed WASM Video Effect Plugins',
      tool: 'run',
      aliases: ['plugin', 'plugins', 'openfx', 'ofx', 'wasm', 'wasmtime'],
      replaces: ['natron', 'nuke ofx'],
      howTo: 'Call `run` with `addEffect` using the installed OFX/WASM effect kind and `updateEffectParam` (`number | boolean | string` values).',
    },
    {
      id: 'compositing-masks-titles',
      category: 'compositing',
      title: 'Masks, Track Mattes, Layer Styles, Procedural Shapes, Precomp Time Remap & Lottie',
      tool: 'run',
      aliases: ['mask', 'track matte', 'mask expansion', 'layer style', 'dropShadow', 'bevel', 'stroke', 'shape', 'repeater', 'merge paths', 'auto-orient', 'time remap', 'title', 'text', 'lottie', 'blend mode', 'corner pin'],
      replaces: ['ffmpeg drawtext', 'ffmpeg overlay', 'after effects'],
      howTo: 'Call `run` with `addLayer`, `setTransform`, `setCrop`, `setBlendMode`, `setMotionBlur`, `setMaskExpansion`, `setMaskBooleanMode`, `addLayerStyle` (`dropShadow`|`innerShadow`|`outerGlow`|`innerGlow`|`bevel`|`stroke`), `setTimeRemap`, `patchItems` (shape `metadataPatch.shapeModifiers`, `trackMatte`, or Lottie timing fields), or `insertItems` to insert new shape/mask/Lottie items.',
    },
    {
      id: 'text-animators-and-paths',
      category: 'text',
      title: 'Stackable Text Animators, Text-on-Path & Unicode/BiDi Typography',
      tool: 'run',
      aliases: ['text animator', 'text on path', 'bezier text', 'range selector', 'textPadding', 'text padding', 'bidi', 'cjk', 'arabic', 'emoji', 'variable font'],
      replaces: ['after effects text animators', 'ffmpeg drawtext'],
      howTo: 'Call `run` with `addTextAnimator`, `removeTextAnimator`, `setTextAnimators`, and `setTextPath`. Text layers default to `textPadding: 16` (16 px inner padding on each side; pass `textPadding: 0` via `insertItems` or `patchItems` for flush edges).',
    },
    {
      id: 'expressions-templates',
      category: 'compositing',
      title: 'After Effects Expressions, Expression Controls & Motion Graphics Templates',
      tool: 'run',
      aliases: ['expression', 'wiggle', 'loopOut', 'sourceRectAtTime', 'expression control', 'slider control', 'color control', 'mogrt', 'motion graphics template', 'lower third'],
      replaces: ['after effects expressions', 'after effects essential graphics'],
      howTo: 'Call `run` with `setPropertyExpression`, `setExpressionControl`, `setCompositionControls`, `setCompositionControlOverride`, and `importTemplatePackage` (`editor template` CLI packages a composition).',
    },
    {
      id: 'scene3d-lights-gltf-particles',
      category: 'scene3d',
      title: 'Native 2.5D/3D Compositor, Cameras, Shadow Lights, Extrusion, glTF PBR & GPU Particles',
      tool: 'run',
      aliases: ['3d', 'scene3d', 'camera', 'orbit', 'dolly', 'camera move', 'dof', 'light', 'shadow map', 'extrusion', 'gltf', 'glb', 'pbr', 'particles', 'null 3d'],
      replaces: ['after effects 3d', 'element 3d', 'trapcode particular'],
      howTo: 'Call `run` with `setLayer3d`, `setTransform3d`, `addCamera`, `updateCamera`, `steerCamera` (orbit, pan, dolly, look, or aim, frame and focus on a layer), `removeCamera`, `addNull3d`, `addLight3d`, `updateLight3d`, `removeLight3d`, `setExtrusion`, `addGltfModel`, or `patchItems` with `metadataPatch: { particleSystem: ... }`.',
    },
    {
      id: 'tracking-2d-planar-mask-3d',
      category: 'tracking',
      title: '2D Point Tracking, 4-Corner Planar/Mask Tracking & Bundle-Adjusted 3D Camera Solve',
      tool: 'run',
      aliases: ['track', 'tracking', 'point track', 'planar track', 'mask track', 'camera track', 'camera solve', 'sfm', 'corner pin', 'mocha'],
      replaces: ['mocha', 'after effects camera tracker', 'blender camera track'],
      howTo: 'Call `run` with `applyPointTrack`, `applyPlanarTrack`, `applyMaskTrack`, or `applyCameraSolve`.',
    },
    {
      id: 'multicam-sync-and-edit',
      category: 'multicam',
      title: 'Multicam Editing: Audio/Timecode Sync, Live Angle Switching & Lossless Flatten',
      tool: 'run',
      aliases: ['multicam', 'multi-cam', 'angle', 'camera angle', 'sync', 'flatten'],
      replaces: ['premiere multicam', 'pluraleyes'],
      howTo: 'Call `run` with `createMulticamSequence`, `switchMulticamAngle`, and `flattenMulticam`.',
    },
    {
      id: 'keyframes-easing',
      category: 'keyframes',
      title: 'Keyframe Animation, Cubic-Bezier / Spring Easing, Property Links & Expressions',
      tool: 'run',
      aliases: ['keyframe', 'keyframes', 'easy ease', 'cubic-bezier', 'spring', 'property link', 'expression'],
      replaces: ['after effects keyframes', 'ffmpeg zoompan'],
      howTo: 'Call `run` with `setKeyframe`, `removeKeyframe`, `clearKeyframeLane`, `setPropertyLink`, `setPropertyExpression`.',
    },
    {
      id: 'native-media-probe',
      category: 'media',
      title: 'Native Media Probe (Resolution, FPS, Codecs, Color, Audio)',
      tool: 'probe',
      aliases: ['probe', 'inspect media', 'metadata', 'codec', 'fps', 'resolution'],
      replaces: ['ffprobe', 'mediainfo'],
      howTo: 'Call `probe` with `{ mediaPath }` instead of running `ffprobe`.',
    },
    {
      id: 'native-frame-render',
      category: 'media',
      title: 'Native GPU Single-Frame PNG Render',
      tool: 'frame',
      aliases: ['frame', 'preview', 'screenshot', 'png', 'render frame'],
      replaces: ['ffmpeg -ss -vframes 1'],
      howTo: 'Call `frame` with `{ frame, projectPath, full }` to inspect any timeline frame natively.',
    },
    {
      id: 'native-hardware-export',
      category: 'export',
      title: 'Native Hardware, Alpha Delivery, DNxHR, AV1 & OpenEXR/PNG Sequence Export',
      tool: 'export',
      aliases: [
        'export',
        'render',
        'hevc',
        'h264',
        'prores',
        'prores 4444',
        'alpha',
        'vp9',
        'webm',
        'openexr',
        'exr',
        'png sequence',
        'dnxhr',
        'av1',
        'opus',
        '10-bit',
        'p010',
      ],
      replaces: ['ffmpeg', 'handbrake'],
      howTo: 'Call `export` with `{ codec: "hevc" | "hevc_main10" | "h264" | "prores422" | "prores_422" | "prores422hq" | "prores_422_hq" | "prores_4444" | "webm_vp9_alpha" | "exr_16f" | "exr_32f" | "png_8" | "png_16" | "dnxhr_hq" | "dnxhr_hqx" | "dnxhr_444" | "av1", alphaMode: "none" | "straight" | "premultiplied", audioCodec: "aac" | "pcm_s16le" | "pcm_s24le" | "opus" | "none", hdr: "pq" | "hlg", from, to, width, height }`.',
    },
    {
      id: 'interchange-and-render-queue',
      category: 'export',
      title: 'Editorial Interchange (OTIO, FCPXML, EDL, AAF, AE Bridge) & Persistent Render Queue',
      tool: 'cli',
      aliases: ['interchange', 'otio', 'fcpxml', 'edl', 'aaf', 'after effects', 'ae bridge', 'render queue', 'render-queue', 'batch export', 'collect', 'cli'],
      replaces: ['opentimelineio cli', 'resolve xml export'],
      howTo: 'Call `cli` with `{ subcommand: "interchange", args: ["export", "<project.json>", "--out", "<file.otio|.fcpxml|.edl|.aaf>"] }` (or `"import"`) and `{ subcommand: "render-queue", args: ["list"|"enqueue"|"run"|"cancel"|"retry"|"remove"|"clear-completed", "--store", "<render-queue.json>", ...] }`.',
    },
    {
      id: 'dead-time-and-scene-cuts',
      category: 'media',
      title: 'Dead Time, Hard Cuts & Best Stretches of a Video',
      tool: 'cli',
      aliases: ['scenes', 'scene detection', 'cut detection', 'dead time', 'highlights', 'best moments'],
      replaces: ['pyscenedetect', 'ffmpeg scene filter', 'ffmpeg freezedetect', 'ffmpeg blackdetect'],
      howTo: 'Call `cli` with `{ subcommand: "scenes", args: ["<file>", "--min-still", "2", "--clip", "6", "--count", "10"] }`; only the file is required.',
    },
    {
      id: 'cli-media-utilities',
      category: 'media',
      title: 'Native CLI Media Utilities (Proxy, Thumbnail, Filmstrip, Waveform, Source Frame)',
      tool: 'cli',
      aliases: ['proxy', 'thumbnail', 'filmstrip', 'waveform', 'source frame', 'cli'],
      replaces: ['ffmpeg proxy', 'ffmpeg thumbnail', 'audiowaveform'],
      howTo: 'Call `cli` with `{ subcommand: "proxy" | "thumbnail" | "filmstrip" | "waveform" | "frame", args: [...] }` (see `catalog` `cliSubcommands` for exact flags).',
    },
  ]

  for (const cap of parseEnvJsonArray(process.env.EDITOR_MCP_EXTRA_CAPABILITIES)) {
    if (cap && typeof cap.id === 'string' && typeof cap.title === 'string') {
      base.push({
        id: cap.id,
        category: typeof cap.category === 'string' ? cap.category : 'effects',
        title: cap.title,
        tool: typeof cap.tool === 'string' ? cap.tool : 'run',
        aliases: Array.isArray(cap.aliases) ? cap.aliases : [],
        replaces: Array.isArray(cap.replaces) ? cap.replaces : [],
        howTo: typeof cap.howTo === 'string' ? cap.howTo : '',
      })
    }
  }
  return base
}

async function loadSdkReferenceData() {
  const refPath = process.env.EDITOR_SDK_REFERENCE_PATH || DEFAULT_SDK_REF
  if (cachedSdkRef.path === refPath && cachedSdkRef.entries && cachedSdkRef.methods) {
    return cachedSdkRef
  }
  const entries = []
  const methods = []
  if (existsSync(refPath)) {
    try {
      const ref = JSON.parse(await fs.readFile(refPath, 'utf8'))
      for (const ns of ref.namespaces ?? []) {
        entries.push({
          title: `studio.${ns.name}`,
          source: 'sdk',
          location: `sdk://${ns.name}`,
          text: String(ns.summary ?? ''),
        })
        for (const method of ns.methods ?? []) {
          const fullName = `studio.${ns.name}.${method.name}`
          entries.push({
            title: fullName,
            source: 'sdk',
            location: `sdk://${ns.name}/${method.name}`,
            text: `${method.signature ?? ''} — ${method.summary ?? ''} Example: ${method.example ?? ''}`,
          })
          methods.push({
            namespace: ns.name,
            name: method.name,
            fullName,
            signature: String(method.signature ?? ''),
            summary: String(method.summary ?? ''),
            example: String(method.example ?? ''),
          })
        }
      }
    } catch {
      // Fallback to empty SDK lists if sdk-reference JSON is unreadable.
    }
  }
  cachedSdkRef = { path: refPath, entries, methods }
  return cachedSdkRef
}

async function loadSearchCorpus() {
  const guides = builtinGuideEntries()
  const capabilities = builtinCapabilities().map((cap) => ({
    title: cap.title,
    source: 'capability',
    location: `capability://${cap.id}`,
    aliases: cap.aliases,
    replaces: cap.replaces,
    text: `[tool: ${cap.tool}] ${cap.howTo}`,
  }))
  const rustCatalog = await loadRustCatalog()
  const commandEntries = [...rustCatalog.commands, ...rustCatalog.cliOnlyCommands].map((cmd) => ({
    title: `${cmd.name} (${cmd.domain})`,
    source: 'command',
    location: `command://${cmd.name}`,
    aliases: [cmd.name, cmd.domain, ...(cmd.name === 'setMediaPath' ? ['relink', 'missing media', 'moved files'] : [])],
    text: `${cmd.description}${cmd.params ? ` — Params: ${cmd.params}` : ''}`,
  }))
  const cliSubcommandEntries = rustCatalog.cliSubcommands.map((sub) => ({
    title: `cli:${sub.name} (${sub.domain})`,
    source: 'cli',
    location: `cli://${sub.name}`,
    aliases: [sub.name, sub.domain, 'cli'],
    text: `${sub.description} — Call MCP tool \`cli\` with { subcommand: "${sub.name}", args: [...] } (usage: ${sub.usage}).`,
  }))
  const effectEntries = rustCatalog.effects.map((fx) => {
    const paramList = Array.isArray(fx.params)
      ? fx.params.map((p) => `${p.key}:${p.type}${p.animatable ? '*' : ''}`).join(', ')
      : ''
    return {
      title: fx.kind,
      source: 'effect',
      location: `effect://${fx.kind}`,
      aliases: [fx.kind, fx.kind.replace(/^gpu-/, ''), fx.kind.replace(/^gpu-/, '').replace(/-/g, ' ')],
      text: `Native GPU effect via addEffect({ kind: "${fx.kind}" }). Params: ${paramList || 'none'}.`,
    }
  })
  const styleAndTransitionEntries = []
  if (rustCatalog.layerStyles.length > 0) {
    styleAndTransitionEntries.push({
      title: 'Layer Styles (addLayerStyle)',
      source: 'effect',
      location: 'effect://layer-styles',
      aliases: ['layerStyle', 'layer style', ...rustCatalog.layerStyles],
      text: `Supported layer style kinds for addLayerStyle: ${rustCatalog.layerStyles.join(', ')}.`,
    })
  }
  const allTransitions = [
    ...(rustCatalog.transitions?.gpu ?? []),
    ...(rustCatalog.transitions?.mask ?? []),
  ]
  if (allTransitions.length > 0) {
    styleAndTransitionEntries.push({
      title: 'Transitions (addTransition)',
      source: 'effect',
      location: 'effect://transitions',
      aliases: ['transition', 'transitions', ...allTransitions],
      text: `Supported transition presentations for addTransition: GPU (${(rustCatalog.transitions?.gpu ?? []).join(', ')}); Mask (${(rustCatalog.transitions?.mask ?? []).join(', ')}).`,
    })
  }
  const { entries: sdkEntries } = await loadSdkReferenceData()
  return [
    ...guides,
    ...capabilities,
    ...commandEntries,
    ...cliSubcommandEntries,
    ...effectEntries,
    ...styleAndTransitionEntries,
    ...sdkEntries,
  ]
}

function sdkMethodMatchesCategory(method, category) {
  const full = `${method.namespace}.${method.name} ${method.summary}`.toLowerCase()
  switch (category) {
    case 'retime':
      return /speed|motionblur|smoothedit/.test(full)
    case 'audio':
      return /beats|volume|audio|fade|pitch|ducking/.test(full)
    case 'color':
      return method.namespace === 'looks' || /colorprofile|look|dlog/.test(full)
    case 'stabilization':
      return /stabilization|framing|horizon/.test(full)
    case 'shadow':
      return /shadow/.test(full)
    case 'effects':
      return method.namespace === 'effects' || method.namespace === 'transitions'
    case 'compositing':
      return method.namespace === 'tracks' || method.namespace === 'titles' || (method.namespace === 'clips' && /add|move|update|split|trim|duplicate/.test(method.name.toLowerCase()))
    case 'keyframes':
      return method.namespace === 'keyframes'
    case 'media':
      return method.namespace === 'media' || method.namespace === 'subclips' || method.namespace === 'scenes'
    case 'export':
      return method.namespace === 'export'
    default:
      return true
  }
}

export function rustCommandMatchesCategory(cmd, category) {
  switch (category) {
    case 'commands':
      return true
    case 'compositing':
      return (
        cmd.domain === 'track' ||
        cmd.domain === 'timeline' ||
        cmd.domain === 'composition' ||
        cmd.domain === 'text' ||
        cmd.domain === 'scene3d' ||
        cmd.domain === 'multicam'
      )
    case 'keyframes':
      return cmd.domain === 'keyframes' || cmd.domain === 'tracking'
    case 'effects':
      return cmd.domain === 'effects' || cmd.domain === 'tracking' || cmd.name === 'setEffectEnabled'
    case 'audio':
      return (
        cmd.name === 'patchItems' ||
        cmd.domain === 'effects' ||
        cmd.domain === 'mixer' ||
        cmd.domain === 'multicam'
      )
    case 'color':
      return cmd.name === 'patchItems' || cmd.name === 'setProjectMetadata' || cmd.domain === 'effects'
    case 'retime':
      return (
        cmd.name === 'patchItems' ||
        cmd.name === 'setMotionBlur' ||
        cmd.name === 'setSpeedCurve' ||
        cmd.name === 'rateStretch' ||
        cmd.name === 'setTimeRemap' ||
        cmd.domain === 'effects'
      )
    case 'stabilization':
    case 'shadow':
      return cmd.name === 'patchItems' || cmd.domain === 'effects'
    case 'track':
    case 'timeline':
    case 'composition':
    case 'mixer':
    case 'tracking':
    case 'text':
    case 'scene3d':
    case 'multicam':
      return cmd.domain === category
    default:
      return false
  }
}

async function loadRustCatalog() {
  const empty = {
    commands: [],
    cliOnlyCommands: [],
    cliSubcommands: [],
    effects: [],
    layerStyles: [],
    transitions: { gpu: [], mask: [] },
  }
  let cli
  try {
    cli = resolveEditorCliBin()
  } catch {
    return empty
  }
  if (cachedCommandCatalog.cli === cli && Array.isArray(cachedCommandCatalog.commands)) {
    return {
      commands: cachedCommandCatalog.commands,
      cliOnlyCommands: cachedCommandCatalog.cliOnlyCommands ?? [],
      cliSubcommands: cachedCommandCatalog.cliSubcommands ?? [],
      effects: cachedCommandCatalog.effects ?? [],
      layerStyles: cachedCommandCatalog.layerStyles ?? [],
      transitions: cachedCommandCatalog.transitions ?? { gpu: [], mask: [] },
    }
  }
  try {
    const { stdout } = await execEditorCli(cli, ['catalog', '--json'], { maxBuffer: 4 * 1024 * 1024 })
    const parsed = JSON.parse(stdout)
    const commands = Array.isArray(parsed) ? parsed : Array.isArray(parsed?.commands) ? parsed.commands : []
    const cliOnlyCommands = Array.isArray(parsed?.cliOnlyCommands) ? parsed.cliOnlyCommands : []
    const cliSubcommands = Array.isArray(parsed?.cliSubcommands) ? parsed.cliSubcommands : []
    const effects = Array.isArray(parsed?.effects) ? parsed.effects : []
    const layerStyles = Array.isArray(parsed?.layerStyles) ? parsed.layerStyles : []
    const transitions =
      parsed?.transitions && typeof parsed.transitions === 'object'
        ? {
            gpu: Array.isArray(parsed.transitions.gpu) ? parsed.transitions.gpu : [],
            mask: Array.isArray(parsed.transitions.mask) ? parsed.transitions.mask : [],
          }
        : { gpu: [], mask: [] }
    cachedCommandCatalog = { cli, commands, cliOnlyCommands, cliSubcommands, effects, layerStyles, transitions }
    return { commands, cliOnlyCommands, cliSubcommands, effects, layerStyles, transitions }
  } catch {
    return empty
  }
}

/** The engine's `SongBeats` of a media file (`editor beats`, the analysis the app runs too); null when it has no beat. */
async function songBeats(mediaPath, known) {
  const model = findBeatModel()
  if (!model) {
    throw new Error(
      'The beat model is not installed. Reinstall the app, or in a checkout run `scripts/fetch-beat-model.sh` and `scripts/fetch-onnxruntime.sh`.',
    )
  }
  const cliArgs = ['beats', mediaPath, '--models', model.modelsDir, '--runtime', model.runtime]
  for (const [flag, value] of Object.entries(known)) {
    if (value !== undefined) cliArgs.push(flag, String(value))
  }
  const { stdout } = await execEditorCli(resolveEditorCliBin(), cliArgs, { maxBuffer: 10 * 1024 * 1024 })
  return JSON.parse(stdout)
}

export function resolveEditorCliBin() {
  const envBin = process.env.EDITOR_CLI_BIN
  if (envBin && existsSync(envBin)) return path.resolve(envBin)
  const exe = process.platform === 'win32' ? 'editor.exe' : 'editor'
  const roots = [
    ...(process.env.CARGO_TARGET_DIR ? [path.resolve(process.env.CARGO_TARGET_DIR)] : []),
    ...['../../../../target', '../../../../../target', '../../../../../../../target'].map((rel) =>
      path.resolve(here, rel),
    ),
  ]
  let best = null
  let bestMtime = -1
  for (const root of roots) {
    for (const profile of ['release', 'debug']) {
      const candidate = path.join(root, profile, exe)
      if (!existsSync(candidate)) continue
      const mtime = statSync(candidate).mtimeMs
      if (mtime > bestMtime) {
        best = candidate
        bestMtime = mtime
      }
    }
  }
  if (best) return best
  throw new Error('Could not find native `editor` CLI binary. Build `editor-cli` or set EDITOR_CLI_BIN.')
}

function resolveBundledFfmpegDir() {
  if (process.env.EDITOR_FFMPEG_LIBDIR) return process.env.EDITOR_FFMPEG_LIBDIR
  const marker =
    process.platform === 'win32'
      ? 'avcodec-63.dll'
      : process.platform === 'darwin'
        ? 'libavcodec.63.dylib'
        : 'libavcodec.so.63'
  const platformSubdir =
    process.platform === 'win32'
      ? path.join('vendor', 'ffmpeg', 'windows-x86_64', 'bin')
      : process.platform === 'darwin'
        ? path.join('vendor', 'ffmpeg', 'macos-arm64', 'lib')
        : path.join('vendor', 'ffmpeg', 'linux-x86_64', 'lib')
  for (const rel of ['../../../..', '../../../../..', '../../../../../..']) {
    const candidate = path.resolve(here, rel, platformSubdir)
    if (existsSync(path.join(candidate, marker))) return candidate
  }
  return null
}

export async function nativeVersion() {
  const { stdout } = await execEditorCli(resolveEditorCliBin(), ['--version'])
  return stdout.trim()
}

function resolveCliSpawnConfig(cli, args, options = {}) {
  let env = options?.env ? { ...process.env, ...options.env } : process.env
  if (!process.env.EDITOR_FFMPEG_LIBDIR && !options?.env?.EDITOR_FFMPEG_LIBDIR) {
    const ffmpegDir = resolveBundledFfmpegDir()
    if (ffmpegDir) {
      env = { ...process.env, ...(options?.env ?? {}), EDITOR_FFMPEG_LIBDIR: ffmpegDir }
      if (process.platform === 'win32') {
        env.PATH = env.PATH ? `${ffmpegDir}${path.delimiter}${env.PATH}` : ffmpegDir
      } else if (process.platform === 'darwin') {
        env.DYLD_LIBRARY_PATH = env.DYLD_LIBRARY_PATH
          ? `${ffmpegDir}${path.delimiter}${env.DYLD_LIBRARY_PATH}`
          : ffmpegDir
      } else {
        env.LD_LIBRARY_PATH = env.LD_LIBRARY_PATH
          ? `${ffmpegDir}${path.delimiter}${env.LD_LIBRARY_PATH}`
          : ffmpegDir
      }
    }
  }
  const file = process.platform === 'win32' && /\.(mjs|cjs|js)$/i.test(cli) ? process.execPath : cli
  const finalArgs = file === cli ? args : [cli, ...args]
  return { file, finalArgs, env }
}

function execEditorCli(cli, args, options = {}) {
  const { file, finalArgs, env } = resolveCliSpawnConfig(cli, args, options)
  const mergedOptions = env === process.env ? options : { ...options, env }
  return new Promise((resolve, reject) => {
    const child = execFile(file, finalArgs, mergedOptions, (err, stdout, stderr) => {
      if (err) {
        err.stdout = stdout
        err.stderr = stderr
        reject(err)
        return
      }
      resolve({ stdout, stderr })
    })
    child.stdin?.end()
  })
}

function readPngDimensions(buf) {
  if (buf.length < 24 || buf.toString('ascii', 1, 4) !== 'PNG') {
    throw new Error('Rendered output is not a valid PNG.')
  }
  return {
    width: buf.readUInt32BE(16),
    height: buf.readUInt32BE(20),
  }
}

function findClipInScope(doc, clipId, compositionId) {
  const comps = Array.isArray(doc?.timeline?.compositions) ? doc.timeline.compositions : []
  const topItems = Array.isArray(doc?.timeline?.items) ? doc.timeline.items : []
  if (compositionId) {
    const target = comps.find((c) => c?.id === compositionId)
    if (!target) throw new Error(`Composition not found in project: ${compositionId}`)
    const hit = target.items?.find((item) => item.id === clipId)
    if (hit) return { clip: hit, comp: target }
    if (topItems.some((item) => item.id === clipId)) {
      const err = new Error(
        `Clip not found in composition \`${compositionId}\`: ${clipId} (it is in the main timeline: omit \`compositionId\`)`,
      )
      err.code = 'NOTFOUND'
      err.details = { error: 'notFound', compositionId: null }
      throw err
    }
    for (const other of comps) {
      if (other?.id !== compositionId && other?.items?.some((item) => item.id === clipId)) {
        const err = new Error(
          `Clip not found in composition \`${compositionId}\`: ${clipId} (it is in composition \`${other.id}\`: pass \`compositionId\`)`,
        )
        err.code = 'NOTFOUND'
        err.details = { error: 'notFound', compositionId: other.id }
        throw err
      }
    }
    throw new Error(`Clip not found in composition \`${compositionId}\`: ${clipId}`)
  }
  const top = topItems.find((item) => item.id === clipId)
  if (top) return { clip: top, comp: null }
  for (const comp of comps) {
    if (comp?.items?.some((item) => item.id === clipId)) {
      const err = new Error(
        `Clip not found in project: ${clipId} (it is in composition \`${comp.id}\`: pass \`compositionId\`)`,
      )
      err.code = 'NOTFOUND'
      err.details = { error: 'notFound', compositionId: comp.id }
      throw err
    }
  }
  throw new Error(`Clip not found in project: ${clipId}`)
}

/** The frame rates the app and the engine know exactly (`studio/time/rate.ts`), and the decimals that name the NTSC ones. */
const EXACT_RATES = [
  ...[24000, 30000, 48000, 60000, 120000].map((num) => ({ num, den: 1001 })),
  ...[24, 25, 30, 50, 60, 120, 240].map((num) => ({ num, den: 1 })),
]
const NTSC_NAMES = { 23.976: 24000, 29.97: 30000, 47.952: 48000, 59.94: 60000, 119.88: 120000 }

/** The frame rate `fps` stands for, as a fraction, the way the app and the engine read it. */
function rateOf(fps) {
  const exact = EXACT_RATES.find(({ num, den }) => Math.abs(fps - num / den) <= (1e-12 * num) / den)
  if (exact) return exact
  if (NTSC_NAMES[fps]) return { num: NTSC_NAMES[fps], den: 1001 }
  const gcd = (a, b) => (b === 0 ? a : gcd(b, a % b))
  const num = Math.round(fps * 1e6)
  return { num: num / gcd(num, 1e6), den: 1e6 / gcd(num, 1e6) }
}

/** The timeline frames a clip plays `times` of its media at, or the whole media from frame 0 without a clip. */
function timelineFrames(times, timelineFps, clip) {
  return timelineFramesWithStrengths(times, null, timelineFps, clip).frames
}

/**
 * Maps media beat timestamps and parallel normalized onset strengths onto timeline frames,
 * keeping each strength paired with its frame across filtering, reversal, deduplication (keeping
 * the stronger onset when two beats land on one frame), and sorting.
 */
function timelineFramesWithStrengths(times, strengths, timelineFps, clip) {
  const { from = 0, durationInFrames = Infinity, speed = 1, sourceStart = 0 } = clip ?? {}
  const rate = rateOf(timelineFps)
  const sourceRate = rateOf(clip?.sourceFps ?? timelineFps)
  const fps = rate.num / rate.den
  const seconds = (frame) => (frame * sourceRate.den) / sourceRate.num
  // The source frames a clip without `sourceEnd` plays, counted as the app and the engine count them.
  const sourceFrames =
    speed === 1 && rate.num * sourceRate.den === sourceRate.num * rate.den
      ? durationInFrames
      : Math.floor((durationInFrames * speed * sourceRate.num * rate.den) / (sourceRate.den * rate.num))
  const sourceEnd = clip?.sourceEnd ?? sourceStart + sourceFrames
  const played = clip?.isReversed ? (time) => seconds(sourceEnd) - time : (time) => time - seconds(sourceStart)
  const hasStrengths = Array.isArray(strengths) && strengths.length > 0
  const byFrame = new Map()
  for (let i = 0; i < times.length; i += 1) {
    const frame = Math.round(from + (played(times[i]) * fps) / speed)
    if (frame < from || frame >= from + durationInFrames) continue
    const strength = hasStrengths && Number.isFinite(strengths[i]) ? Number(strengths[i]) : 0
    const prev = byFrame.get(frame)
    if (prev === undefined || strength > prev) {
      byFrame.set(frame, strength)
    }
  }
  const sorted = [...byFrame.entries()].sort((a, b) => a[0] - b[0])
  return {
    frames: sorted.map(([frame]) => frame),
    strengths: sorted.map(([, strength]) => strength),
  }
}

export function parseBitrateBps(value, name = 'bitRate') {
  if (typeof value === 'number') {
    if (!Number.isFinite(value) || value <= 0) {
      throw new Error(`\`${name}\` must be a positive number in bits per second, got ${value}.`)
    }
    return Math.round(value)
  }
  if (typeof value === 'string') {
    const match = /^\s*(\d+(?:\.\d+)?)\s*([km])?\s*$/i.exec(value)
    if (!match) {
      throw new Error(`\`${name}\` must be bits per second or a shorthand like "128k" or "20m", got ${JSON.stringify(value)}.`)
    }
    const base = Number(match[1])
    const unit = (match[2] ?? '').toLowerCase()
    const mul = unit === 'm' ? 1_000_000 : unit === 'k' ? 1_000 : 1
    const bps = Math.round(base * mul)
    if (!Number.isFinite(bps) || bps <= 0) {
      throw new Error(`\`${name}\` must be positive, got ${JSON.stringify(value)}.`)
    }
    return bps
  }
  throw new Error(`\`${name}\` must be a positive bitrate in bits per second.`)
}

function evenDimension(value) {
  const rounded = Math.max(2, Math.round(value))
  return rounded % 2 === 0 ? rounded : rounded + 1
}

function fitInBox(frame, box) {
  const frameAspect = frame.width / frame.height
  const boxAspect = box.width / box.height
  if (Math.abs(frameAspect / boxAspect - 1) <= 0.01) return { width: box.width, height: box.height }
  const scale = Math.min(box.width / frame.width, box.height / frame.height)
  return {
    width: evenDimension(frame.width * scale),
    height: evenDimension(frame.height * scale),
  }
}

function clampProfileBitrate(bitrate) {
  const rounded = Math.round(bitrate / 1000) * 1000
  return Math.min(EXPORT_PROFILES.maxVideoBitrate, Math.max(EXPORT_PROFILES.minVideoBitrate, rounded))
}

export async function resolveExportProfile(profileId, projectDoc, projectDir) {
  const profile = EXPORT_PROFILES.profiles.find((p) => p.id === profileId)
  if (!profile) {
    throw new Error(`Unknown export profile ${JSON.stringify(profileId)}. Available profiles: ${EXPORT_PROFILE_IDS.join(', ')}.`)
  }
  if (profile.macosOnly && process.platform !== 'darwin') {
    throw new Error(`Export profile "${profile.id}" (ProRes 422 HQ) is only available on macOS.`)
  }
  const projectWidth = Number(projectDoc?.metadata?.width) || 1920
  const projectHeight = Number(projectDoc?.metadata?.height) || 1080
  const projectFps = Number(projectDoc?.metadata?.fps) || DEFAULT_FPS

  let width = projectWidth
  let height = projectHeight
  let sourceBitrate = 0

  if (profile.sizing === 'same-as-source') {
    const firstVideo = (projectDoc?.timeline?.items ?? []).find(
      (item) =>
        item?.type === 'video' &&
        item.enabled !== false &&
        typeof item.mediaId === 'string' &&
        item.mediaId.length > 0,
    )
    const rawMedia = firstVideo ? projectDoc?.media?.[firstVideo.mediaId] : null
    const mediaPath =
      typeof rawMedia === 'string' && rawMedia.length > 0
        ? path.isAbsolute(rawMedia)
          ? rawMedia
          : path.resolve(projectDir, rawMedia)
        : null
    if (!mediaPath || !existsSync(mediaPath)) {
      throw new Error('Export profile "same-as-source" requires a video clip with a readable source file in the project.')
    }
    const { stdout } = await execEditorCli(resolveEditorCliBin(), ['probe', '--record', mediaPath], {
      maxBuffer: 10 * 1024 * 1024,
    })
    const probed = JSON.parse(stdout)
    const srcW = Number(probed.width) || 0
    const srcH = Number(probed.height) || 0
    if (srcW > 0 && srcH > 0) {
      const sameShape = Math.abs(srcW / srcH / (projectWidth / projectHeight) - 1) <= 0.01
      if (sameShape) {
        width = evenDimension(srcW)
        height = evenDimension(srcH)
      }
    }
    sourceBitrate = Number(probed.bitrate) || 0
  } else if (profile.sizing === 'fit' && profile.box) {
    const fitted = fitInBox({ width: projectWidth, height: projectHeight }, profile.box)
    width = fitted.width
    height = fitted.height
  } else if (profile.sizing === 'fit-vertical-box') {
    const box = projectHeight >= projectWidth ? { width: 1080, height: 1920 } : { width: 1920, height: 1080 }
    const fitted = fitInBox({ width: projectWidth, height: projectHeight }, box)
    width = fitted.width
    height = fitted.height
  }

  let bitRate
  if (!profile.useMaxBitrate) {
    const fallback = projectFps > 30 ? (profile.videoBitrateHighFps ?? 60_000_000) : (profile.videoBitrateLowFps ?? 40_000_000)
    const raw = profile.sizing === 'same-as-source' && sourceBitrate > 0 ? sourceBitrate : fallback
    bitRate = clampProfileBitrate(raw)
  }
  const audioBitRate = profile.audioBitrate ? parseBitrateBps(profile.audioBitrate, 'audioBitRate') : undefined
  return {
    id: profile.id,
    codec: profile.cliCodec,
    width,
    height,
    bitRate,
    audioBitRate,
    noEditList: Boolean(profile.noEditList),
  }
}

export function shouldUseMcpNoEditList({ resolvedProfile, normalizedCodec, isSequence = false, hdr, outPath }) {
  return (
    Boolean(resolvedProfile?.noEditList) &&
    !isSequence &&
    !hdr &&
    normalizedCodec === 'h264' &&
    !/\.(mkv|webm)$/i.test(String(outPath ?? ''))
  )
}

export const MCP_TOOLS = [
  {
    name: 'catalog',
    title: 'List every capability, project command, effect and transition',
    description:
      'List all native capabilities, typed Rust Session commands with parameter schemas (`editor catalog --json`), allow-listed `cli` subcommands (`cliSubcommands`), built-in GPU & warp effects with param keys, layer styles, transition presentations, and desktop SDK reference methods. Supports category, namespace, and substring filtering. Call this first instead of shelling out to external CLIs.',
    inputSchema: {
      type: 'object',
      properties: {
        category: {
          type: 'string',
          enum: [
            'all',
            'retime',
            'audio',
            'color',
            'stabilization',
            'shadow',
            'effects',
            'compositing',
            'keyframes',
            'media',
            'export',
            'sdk',
            'commands',
            'track',
            'timeline',
            'composition',
            'mixer',
            'tracking',
            'text',
            'scene3d',
            'multicam',
          ],
          description: 'Optional capability or Rust command domain filter (default "all")',
        },
        namespace: {
          type: 'string',
          description: 'Optional Rust command domain or studio SDK namespace filter (e.g. "scene3d", "mixer", "tracking", "multicam", "clips", "effects", "keyframes")',
        },
        filter: {
          type: 'string',
          description: 'Optional substring filter matching capability titles/aliases, Rust command names/descriptions/params, GPU effect IDs, and replaced external tools (e.g. "ffmpeg", "librosa", "twixtor", "rsmb", "addCamera", "gpu-hue-curves")',
        },
        includeSdkMethods: {
          type: 'boolean',
          description: 'Include in-app desktop UI studio.* SDK reference entries (default true; pass false for compact headless MCP output)',
        },
        includeCommands: {
          type: 'boolean',
          description: 'Include Rust Session command entries with parameter schemas from `editor catalog --json` (default true)',
        },
        includeEffects: {
          type: 'boolean',
          description: 'Include built-in GPU/warp effect definitions, layer styles, and transition presentations (default true)',
        },
      },
    },
  },
  {
    name: 'search',
    title: 'Find a guide, command or effect by words',
    description:
      'Search native guides, capabilities, typed Rust Session commands (with parameter schemas), `cli` subcommands (`interchange`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `render-queue`, `proxy`, `thumbnail`, `filmstrip`, `scenes`, `waveform`, `frame`), GPU & warp effects, transitions, layer styles, and SDK reference. Empty query returns top guides.',
    inputSchema: {
      type: 'object',
      properties: {
        query: {
          type: 'string',
          description: 'Free text query, synonym, Rust command op, or GPU effect ID (e.g., "twixtor", "rsmb", "beat", "rippleTrim", "addCamera", "gpu-hue-curves", "ocio", "multicam"); omit or "" for top guides',
        },
        limit: { type: 'number', description: 'Maximum hits to return (default 8, max 20)' },
      },
    },
  },
  {
    name: 'probe',
    title: 'Describe a video, audio or image file',
    description:
      'Inspect a video, audio, or image file natively using the Rust engine (resolution, exact fps, codecs, duration, audio sample rate/channels, decode path). Replaces ffprobe/mediainfo.',
    inputSchema: {
      type: 'object',
      properties: {
        mediaPath: { type: 'string', description: 'Path to the media file to inspect' },
      },
      required: ['mediaPath'],
    },
  },
  {
    name: 'beats',
    title: 'Find the beats and the tempo of a song',
    description:
      'Find the tempo, the beats and the bars of a song natively, zero Python/librosa needed, in an audio or video file or a timeline clip, and optionally mark them in project.timeline.markers. To cut on the music, cut at `barFrames`, the timeline frames where the bars start; `beatFrames` are all the beats. A steady song has beat n at `firstDownbeatSeconds + n * beatSeconds`; `steady: false` means it has no fixed tempo, and the frames are then the beats heard one by one unless you pass `bpm`, `firstDownbeat` or `beatsPerBar`. Which beat starts the bar is right for most songs when `downbeatConfidence` is over 0.9 and a guess under 0.7: listen, and pass `firstDownbeat` if it is another one. `bpm: null` means the sound has no beat.',
    inputSchema: {
      type: 'object',
      properties: {
        mediaPath: { type: 'string', description: 'Audio or video file path (optional when clipId is given)' },
        clipId: { type: 'string', description: 'Clip id in projectPath whose media should be analyzed' },
        compositionId: { type: 'string', description: 'Optional composition id when clipId or writeMarkers targets a nested composition instead of the main timeline' },
        projectPath: { type: 'string', description: 'Path to project.json (required if clipId is used or writeMarkers is true; optional if EDITOR_PROJECT is set)' },
        fps: { type: 'number', description: 'Timeline fps for frame mapping (defaults to project.metadata.fps or 30)' },
        bpm: { type: 'number', description: 'Known tempo, 40 to 220, refined by up to 1.5%. For a song heard at half or double speed' },
        firstDownbeat: { type: 'number', description: 'Known time in seconds of the first beat of any bar' },
        beatsPerBar: { type: 'number', description: 'Beats in a bar, 1 to 16 (default: 4 or 3, as heard)' },
        writeMarkers: { type: 'boolean', description: 'Atomically write markers into project.timeline.markers via Rust `editor apply` with rotating backup' },
        baseRevision: { type: 'number', description: 'Optional expected project revision for optimistic concurrency when writeMarkers is true' },
        markAt: {
          type: 'string',
          enum: ['beats', 'bars', 'strong'],
          description:
            'What writeMarkers marks: every beat, with the bars in another colour (default), only the bars, or only strong beats (normalized onset strength >= 0.65)',
        },
        labelPrefix: { type: 'string', description: 'Label the new markers with this text and their number, e.g. "Drop" for "Drop 1"' },
        color: { type: 'string', description: 'One color for all the new markers (#RGB, #RRGGBB, or oklch(...))' },
      },
    },
  },
  ...LIBRARY_TOOLS,
  {
    name: 'run',
    title: 'Read or change a project with typed commands',
    description:
      'Mutate or inspect a schema 2.1 project JSON file atomically with rotating backup via native Rust `editor apply` (`Session::apply`). Pass `inspect: true` to read the project, or pass a typed Rust `command` object or `commands` array (camelCase or snake_case fields both accepted; optional `baseRevision` optimistic lock, `dryRun: true`, and `summary: true` to return a short summary instead of full `deltas` on large batches). Covers every Session command: timeline/editorial NLE trims, structural track/item/transition/composition/bus/keyframe/effect/marker/in-out/ui-meta updates (`insertItems`, `patchItems`, `setItemEffects`, `setMarkers`, `setTimelineInOut`, `setUiMeta`), freeze-frame/join/rate-stretch/speed-curve/motion-blur/ripple-delete/close-gap/batch, effects/warps/OFX/WASM, masks/layer styles, keyframes/expressions/templates, text animators/paths, 3D cameras/lights/extrusion/glTF, 2D/planar/mask/3D tracking, multicam, audio mixer/buses/DSP/plugins, transcript cuts, and OCIO/float32 metadata.',
    inputSchema: {
      type: 'object',
      properties: {
        command: { type: 'object', description: 'Typed Rust Session Command object `{ op, ... }` (see `catalog` `commands` for all ops and `params`)' },
        commands: {
          type: 'array',
          items: { type: 'object' },
          description: 'Batch array of typed Rust Session Command objects executed atomically in one transaction',
        },
        baseRevision: {
          type: 'number',
          description: 'Optional expected project revision for optimistic locking (fails with REVISION_CONFLICT if stale)',
        },
        projectPath: { type: 'string', description: 'Path to schema 2.1 project.json (optional if EDITOR_PROJECT is set)' },
        label: { type: 'string', description: 'Short label for backup/audit trail' },
        dryRun: { type: 'boolean', description: 'Validate and compute delta without writing project.json or creating a backup' },
        summary: {
          type: 'boolean',
          description: 'Return a short summary (commandsApplied, capped changedItemIds, revision, warnings) instead of full delta/deltas payloads',
        },
        inspect: { type: 'boolean', description: 'Read-only inspection of schema 2.1 project metadata, revision, media, and timeline' },
      },
    },
  },
  {
    name: 'frame',
    title: 'Render one frame of a project to a PNG',
    description:
      'Render a single timeline frame natively via the Rust GPU engine (including 3D scenes, lights, particles, warps, optical flow, vector blur, masks, layer styles, color management/LUTs, GPU/plugin effects, keyframes, and host extensions) and return inline PNG image content.',
    inputSchema: {
      type: 'object',
      properties: {
        frame: { type: 'number', description: 'Timeline frame index (0-based integer)' },
        projectPath: { type: 'string', description: 'Path to project.json (optional if EDITOR_PROJECT is set)' },
        full: { type: 'boolean', description: 'Keep PNG under `<projectDir>/frames/` and return file path metadata as well' },
        outPath: { type: 'string', description: 'Keep the PNG at this path and return it as well' },
      },
      required: ['frame'],
    },
  },
  {
    name: 'export',
    title: 'Export a project to a video file or an image sequence',
    description:
      'Export a project or frame range natively via the Rust pipeline (HEVC Main 10 P010/HDR, H.264, ProRes 422/HQ/4444 alpha, WebM VP9 alpha + Opus, OpenEXR 16f/32f & PNG 8/16 sequences, DNxHR HQ/HQX/444, AV1 NVENC/SVT-AV1, AAC/PCM/Opus audio) with all retiming, optical flow, vector blur, 3D, effects, and keyframes.',
    inputSchema: {
      type: 'object',
      properties: {
        projectPath: { type: 'string', description: 'Path to project.json (optional if EDITOR_PROJECT is set)' },
        outPath: {
          type: 'string',
          description: 'Destination file path (.mp4, .mov, .webm, .mxf) or sequence folder/pattern (.exr, .png); defaults beside project',
        },
        profile: {
          type: 'string',
          enum: EXPORT_PROFILE_IDS,
          description:
            'Optional delivery profile from the shared app preset table (sets codec, resolution, bitRate, audioBitRate, and edit-list-free muxing for instagram-reel); explicit arguments override the profile',
        },
        codec: {
          type: 'string',
          description: 'Video/sequence codec (defaults to the profile codec, or "hevc" when no profile is given)',
          enum: [
            'hevc',
            'hevc_main10',
            'h264',
            'prores422',
            'prores_422',
            'prores422hq',
            'prores_422_hq',
            'prores_4444',
            'prores4444',
            'webm_vp9_alpha',
            'vp9_alpha',
            'exr_16f',
            'exr_32f',
            'png_8',
            'png_16',
            'dnxhr_hq',
            'dnxhr_hqx',
            'dnxhr_444',
            'av1',
          ],
        },
        audioCodec: {
          type: 'string',
          description: 'Audio codec (defaults per container: aac for mp4, pcm_s24le for mov/sequences, opus for webm, or none when silent)',
          enum: ['aac', 'pcm_s16le', 'pcm_s24le', 'opus', 'none'],
        },
        bitRate: {
          type: 'number',
          description: 'Optional target video bitrate in bits per second (e.g. 20000000 for 20 Mbps); overrides the profile bitrate',
        },
        audioBitRate: {
          type: 'number',
          description: 'Optional target audio bitrate in bits per second (e.g. 128000 for 128 kbps); overrides the profile audio bitrate',
        },
        alphaMode: {
          type: 'string',
          enum: ['none', 'straight', 'premultiplied'],
          description: 'Alpha mode for alpha-capable codecs (prores_4444, webm_vp9_alpha, exr_16f/32f, png_8/16)',
        },
        hdr: {
          type: 'string',
          enum: ['pq', 'hlg'],
          description: 'Optional HDR transfer for 10-bit HEVC exports',
        },
        from: { type: 'number', description: 'First frame (inclusive)' },
        to: { type: 'number', description: 'End frame (exclusive)' },
        width: { type: 'number', description: 'Optional even output width (must be paired with height)' },
        height: { type: 'number', description: 'Optional even output height (must be paired with width)' },
      },
    },
  },
  {
    name: 'cli',
    title: 'Run another native `editor` subcommand',
    description:
      'Invoke any allow-listed native `editor` CLI subcommand declared in `editor catalog --json` (`cliSubcommands`: `interchange`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `render-queue`, `proxy`, `thumbnail`, `filmstrip`, `scenes`, `waveform`, `frame`) without duplicating MCP wrappers or spawning external tools. Use `run` for project edits (atomic backups) and `frame`/`export` for timeline rendering/export (host addon support).',
    inputSchema: {
      type: 'object',
      properties: {
        subcommand: {
          type: 'string',
          description: 'Allow-listed native `editor` CLI subcommand name (see `catalog` `cliSubcommands` for exact usage and flags)',
          enum: [
            'interchange',
            'loudness',
            'transcribe',
            'captions',
            'subtitles',
            'template',
            'render-queue',
            'proxy',
            'thumbnail',
            'filmstrip',
            'scenes',
            'waveform',
            'frame',
          ],
        },
        args: {
          type: 'array',
          items: { type: 'string' },
          description: 'Positional and flag arguments passed directly to `editor <subcommand> ...args` (never shell-interpolated)',
        },
      },
      required: ['subcommand'],
    },
  },
]

const libraryHost = {
  editor: (args) =>
    execEditorCli(resolveEditorCliBin(), args, { maxBuffer: 10 * 1024 * 1024 }).catch((err) => {
      throw parseCliStructuredError(err)
    }),
  applyCommands: (projectPath, commands) => applyRustCommands(projectPath, commands, { label: 'import_media' }),
  resolveProjectPath,
  checkOpenProjectWarning,
}

/** `onProgress({ done, total })` hears about a long export; the result is the same without it. */
export async function handleToolCall(name, args = {}, { onProgress } = {}) {
  switch (name) {
    case 'projects':
    case 'create_project':
    case 'import_media':
    case 'trash_project':
    case 'restore_project':
      return handleLibraryCall(name, args, libraryHost)

    case 'catalog': {
      const category = args.category ? String(args.category).trim().toLowerCase() : 'all'
      const namespace = args.namespace ? String(args.namespace).trim().toLowerCase() : ''
      const filter = args.filter ? String(args.filter).trim().toLowerCase() : ''
      const includeSdkMethods = args.includeSdkMethods !== false
      const includeCommands = args.includeCommands !== false
      const includeEffects = args.includeEffects !== false

      const allCaps = builtinCapabilities()
      const { methods: allSdkMethods } = await loadSdkReferenceData()
      const rustCatalog = includeCommands || includeEffects ? await loadRustCatalog() : {
        commands: [],
        cliOnlyCommands: [],
        cliSubcommands: [],
        effects: [],
        layerStyles: [],
        transitions: { gpu: [], mask: [] },
      }
      const allCommands = includeCommands ? rustCatalog.commands : []
      const allCliOnlyCommands = includeCommands ? rustCatalog.cliOnlyCommands : []
      const allCliSubcommands = includeCommands ? rustCatalog.cliSubcommands : []
      const commandDomains = allCommands.map((c) => c.domain).filter(Boolean)
      const categories = [...new Set([...allCaps.map((c) => c.category), ...commandDomains, 'sdk', 'commands'])]

      let capabilities = category === 'sdk' || category === 'commands' ? [] : [...allCaps]
      if (category !== 'all' && category !== 'sdk' && category !== 'commands') {
        capabilities = capabilities.filter((c) => c.category === category)
      }
      if (namespace) {
        capabilities = capabilities.filter((c) => {
          const hay = `${c.howTo} ${c.title} ${c.tool} ${c.category}`.toLowerCase()
          return hay.includes(`studio.${namespace}`) || hay.includes(namespace)
        })
      }
      if (filter) {
        capabilities = capabilities.filter((c) => {
          const hay = [c.id, c.category, c.title, c.tool, c.howTo, ...(c.aliases ?? []), ...(c.replaces ?? [])]
            .join(' ')
            .toLowerCase()
          return hay.includes(filter)
        })
      }

      let sdkMethods = includeSdkMethods ? [...allSdkMethods] : []
      if (includeSdkMethods) {
        if (category !== 'all' && category !== 'sdk' && category !== 'commands') {
          sdkMethods = sdkMethods.filter((m) => sdkMethodMatchesCategory(m, category))
        } else if (category === 'commands') {
          sdkMethods = []
        }
        if (namespace) {
          sdkMethods = sdkMethods.filter((m) => m.namespace.toLowerCase() === namespace)
        }
        if (filter) {
          sdkMethods = sdkMethods.filter((m) => {
            const hay = `${m.namespace} ${m.name} ${m.fullName} ${m.signature} ${m.summary} ${m.example}`.toLowerCase()
            return hay.includes(filter)
          })
        }
      }

      const filterCommandList = (list) => {
        let out = [...list]
        if (category === 'sdk') {
          return []
        }
        if (category !== 'all' && category !== 'commands') {
          out = out.filter((cmd) => rustCommandMatchesCategory(cmd, category))
        }
        if (namespace) {
          out = out.filter((cmd) => String(cmd.domain ?? '').toLowerCase() === namespace)
        }
        if (filter) {
          out = out.filter((cmd) => {
            const hay = `${cmd.name} ${cmd.domain} ${cmd.description} ${cmd.params ?? ''}`.toLowerCase()
            return hay.includes(filter)
          })
        }
        return out
      }
      const commands = includeCommands ? filterCommandList(allCommands) : []
      const cliOnlyCommands = includeCommands ? filterCommandList(allCliOnlyCommands) : []
      let cliSubcommands = includeCommands ? [...allCliSubcommands] : []
      if (includeCommands) {
        if (category === 'sdk') {
          cliSubcommands = []
        } else if (category !== 'all' && category !== 'commands') {
          cliSubcommands = cliSubcommands.filter((sub) => {
            const domain = String(sub.domain ?? '').toLowerCase()
            return domain === category || (category === 'compositing' && domain === 'composition')
          })
        }
        if (namespace) {
          cliSubcommands = cliSubcommands.filter(
            (sub) => String(sub.domain ?? '').toLowerCase() === namespace || String(sub.name ?? '').toLowerCase() === namespace,
          )
        }
        if (filter) {
          cliSubcommands = cliSubcommands.filter((sub) => {
            const hay = `${sub.name} ${sub.domain} ${sub.description} ${sub.usage ?? ''}`.toLowerCase()
            return hay.includes(filter)
          })
        }
      }

      const COLOR_EFFECT_RE =
        /^gpu-(brightness|contrast|exposure|saturation|vibrance|hue-shift|hue-curves|curves|levels|temperature|color-wheels|color-match|lut|gradient-map|grayscale|sepia|invert|posterize|threshold|secondary-qualifier|power-window|chroma-key|luma-key|vignette)$/
      const namespaceAllowsEffects = !namespace || namespace === 'effects'
      const namespaceAllowsStyles = !namespace || namespace === 'effects' || namespace === 'compositing'
      const namespaceAllowsTransitions =
        !namespace || namespace === 'effects' || namespace === 'transitions' || namespace === 'timeline'

      let effects = includeEffects && namespaceAllowsEffects ? [...rustCatalog.effects] : []
      if (effects.length > 0) {
        if (category === 'color') {
          effects = effects.filter((fx) => COLOR_EFFECT_RE.test(fx.kind))
        } else if (category !== 'all' && category !== 'effects') {
          effects = []
        }
        if (filter) {
          effects = effects.filter((fx) => {
            const paramKeys = Array.isArray(fx.params) ? fx.params.map((p) => p.key).join(' ') : ''
            return `${fx.kind} ${paramKeys}`.toLowerCase().includes(filter)
          })
        }
      }

      const layerStyles =
        includeEffects && namespaceAllowsStyles && (category === 'all' || category === 'effects' || category === 'compositing')
          ? rustCatalog.layerStyles.filter((s) => !filter || s.toLowerCase().includes(filter))
          : []
      const transitions =
        includeEffects &&
        namespaceAllowsTransitions &&
        (category === 'all' || category === 'effects' || category === 'timeline' || category === 'compositing')
          ? {
              gpu: (rustCatalog.transitions?.gpu ?? []).filter((t) => !filter || t.toLowerCase().includes(filter)),
              mask: (rustCatalog.transitions?.mask ?? []).filter((t) => !filter || t.toLowerCase().includes(filter)),
            }
          : { gpu: [], mask: [] }

      return {
        content: [
          {
            type: 'text',
            text: JSON.stringify(
              {
                categories,
                capabilities,
                commands,
                cliOnlyCommands,
                cliSubcommands,
                effects,
                layerStyles,
                transitions,
                sdkMethods,
                ...(sdkMethods.length > 0 && {
                  sdkMethodsNote:
                    'sdkMethods document in-app desktop UI scripting helpers; headless MCP `run` executes typed Rust Session `commands` and `cliOnlyCommands` (never JS scripts), and `cli` invokes allow-listed `cliSubcommands`.',
                }),
                totalCapabilities: capabilities.length,
                totalCommands: commands.length,
                totalCliOnlyCommands: cliOnlyCommands.length,
                totalCliSubcommands: cliSubcommands.length,
                totalEffects: effects.length,
                totalSdkMethods: sdkMethods.length,
              },
              null,
              2,
            ),
          },
        ],
      }
    }

    case 'search': {
      const query = String(args.query ?? '').trim().toLowerCase()
      const rawLimit = args.limit === undefined || args.limit === null || args.limit === '' ? 8 : Number(args.limit)
      const limit = Number.isFinite(rawLimit) ? Math.min(20, Math.max(1, Math.trunc(rawLimit))) : 8
      const tokens = query.split(/\s+/).filter(Boolean)
      const corpus = await loadSearchCorpus()
      const sourceBonus = {
        guide: 5,
        command: 4,
        cli: 4,
        effect: 3.5,
        capability: 3,
        sdk: 0,
      }
      const scored = corpus
        .map((entry, idx) => {
          const hayTitle = entry.title.toLowerCase()
          const hayAliases = [...(entry.aliases ?? []), ...(entry.replaces ?? [])].join(' ').toLowerCase()
          const hayText = `${hayTitle} ${hayAliases} ${entry.text.toLowerCase()}`
          let score = 0
          if (tokens.length === 0) {
            score = (entry.source === 'guide' ? 1000 : 100) - idx * 0.01
          } else {
            if (hayTitle === query || (entry.aliases ?? []).some((a) => String(a).toLowerCase() === query)) score += 30
            if (hayTitle.includes(query)) score += 20
            if (hayAliases.includes(query)) score += 18
            if (hayText.includes(query)) score += 10
            for (const tok of tokens) {
              if (hayTitle.includes(tok)) score += 6
              if (hayAliases.includes(tok)) score += 6
              if (hayText.includes(tok)) score += 2
            }
            if (score > 0) score += sourceBonus[entry.source] ?? 0
          }
          return { ...entry, score }
        })
        .filter((e) => e.score > 0)
        .sort((a, b) => b.score - a.score)
        .slice(0, limit)
      return { content: [{ type: 'text', text: JSON.stringify({ results: scored }, null, 2) }] }
    }

    case 'probe': {
      if (typeof args.mediaPath !== 'string' || args.mediaPath.trim().length === 0) {
        throw new Error('`mediaPath` is required for `probe`.')
      }
      const absMediaPath = path.resolve(args.mediaPath)
      let mediaStat = null
      try {
        mediaStat = await fs.stat(absMediaPath)
      } catch (err) {
        if (err?.code === 'ENOENT') {
          throw new Error(`Media file does not exist: ${absMediaPath}`)
        }
        throw err
      }
      if (mediaStat.isDirectory()) {
        throw new Error(`${absMediaPath} is a folder, not a media file`)
      }
      const cli = resolveEditorCliBin()
      const { stdout } = await execEditorCli(cli, ['probe', absMediaPath], { maxBuffer: 10 * 1024 * 1024 })
      const parsed = JSON.parse(stdout)
      return { content: [{ type: 'text', text: JSON.stringify(parsed, null, 2) }] }
    }

    case 'beats': {
      const writeMarkers = Boolean(args.writeMarkers)
      const clipId = typeof args.clipId === 'string' && args.clipId.trim().length > 0 ? args.clipId.trim() : null
      const compositionId =
        typeof args.compositionId === 'string' && args.compositionId.trim().length > 0 ? args.compositionId.trim() : null
      const hasProjectArg = typeof args.projectPath === 'string' && args.projectPath.trim().length > 0
      const needProject = writeMarkers || clipId !== null || compositionId !== null || hasProjectArg

      let projectPath = null
      let projectDoc = null
      let clip = null
      let targetComp = null

      if (needProject) {
        projectPath = await resolveProjectPath(args.projectPath)
        projectDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
        if (clipId !== null) {
          const found = findClipInScope(projectDoc, clipId, compositionId)
          clip = found.clip
          targetComp = found.comp
        } else if (compositionId !== null) {
          targetComp = (projectDoc?.timeline?.compositions ?? []).find((c) => c?.id === compositionId) ?? null
          if (!targetComp) {
            throw new Error(`Composition not found in project: ${compositionId}`)
          }
        }
      } else if (process.env.EDITOR_PROJECT) {
        projectPath = await resolveProjectPath(undefined).catch(() => null)
        if (projectPath) {
          try {
            projectDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
          } catch {
            projectDoc = null
          }
        }
      }

      let mediaPath = typeof args.mediaPath === 'string' && args.mediaPath.trim().length > 0
        ? path.resolve(args.mediaPath)
        : null

      if (!mediaPath && clip && projectPath && projectDoc) {
        const rawMedia = (clip.mediaId && projectDoc.media?.[clip.mediaId]) || clip.src
        if (typeof rawMedia === 'string' && rawMedia.length > 0) {
          mediaPath = path.isAbsolute(rawMedia) ? rawMedia : path.resolve(path.dirname(projectPath), rawMedia)
        }
      }

      if (!mediaPath) {
        throw new Error('`beats` requires `mediaPath` or a `clipId` whose media path exists in `projectPath`.')
      }

      const scopeFps = targetComp?.fps ?? projectDoc?.metadata?.fps
      const fps =
        typeof args.fps === 'number' && Number.isFinite(args.fps) && args.fps > 0
          ? args.fps
          : typeof scopeFps === 'number' && Number.isFinite(scopeFps) && scopeFps > 0
            ? scopeFps
            : DEFAULT_FPS

      const markAt = args.markAt ?? 'beats'
      if (!['beats', 'bars', 'strong'].includes(markAt)) {
        throw new Error('`beats` `markAt` is "beats", "bars", or "strong".')
      }
      let mediaStat = null
      try {
        mediaStat = await fs.stat(mediaPath)
      } catch (err) {
        if (err?.code === 'ENOENT') {
          throw new Error(`Audio/media file does not exist: ${mediaPath}`)
        }
        throw err
      }
      if (mediaStat.isDirectory()) {
        throw new Error(`${mediaPath} is a folder, not a media file`)
      }
      const { beats, bars, strengths = [], ...song } = (await songBeats(mediaPath, {
        '--bpm': args.bpm,
        '--first-downbeat': args.firstDownbeat,
        '--beats-per-bar': args.beatsPerBar,
      })) ?? { bpm: null, beats: [], bars: [], strengths: [] }
      const mappedBeats = timelineFramesWithStrengths(beats, strengths, fps, clip)
      const beatFrames = mappedBeats.frames
      const beatStrengths = mappedBeats.strengths
      const barFrames = timelineFrames(bars, fps, clip)
      const strongBeatFrames = beatFrames.filter((_, i) => (beatStrengths[i] ?? 0) >= STRONG_BEAT_THRESHOLD)

      let markersWritten = 0
      let revision = typeof projectDoc?.revision === 'number' ? projectDoc.revision : undefined
      const warnings = []
      if (writeMarkers) {
        if (!projectPath || !projectDoc) {
          projectPath = await resolveProjectPath(args.projectPath)
          projectDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
        }
        if (projectDoc?.schemaVersion !== '2.1') {
          throw new Error(
            `Unsupported project schemaVersion ${JSON.stringify(projectDoc?.schemaVersion)}; schema "2.1" is required.`,
          )
        }
        const openWarning = await checkOpenProjectWarning(projectPath)
        if (openWarning) warnings.push(openWarning)
        const markerContainer = targetComp ?? projectDoc?.timeline
        const existingMarkers = Array.isArray(markerContainer?.markers) ? [...markerContainer.markers] : []
        const takenFrames = new Set(existingMarkers.map((m) => m.frame))
        const labelPrefix = typeof args.labelPrefix === 'string' ? args.labelPrefix.trim() : ''
        const color = typeof args.color === 'string' ? args.color.trim() : ''
        const barFrameSet = new Set(barFrames)
        const targetFrames = markAt === 'bars' ? barFrames : markAt === 'strong' ? strongBeatFrames : beatFrames

        for (const frame of targetFrames) {
          if (takenFrames.has(frame)) continue
          markersWritten += 1
          existingMarkers.push({
            id: crypto.randomUUID(),
            frame,
            ...(labelPrefix && { label: `${labelPrefix} ${markersWritten}` }),
            color: color || (barFrameSet.has(frame) ? BAR_COLOR : BEAT_COLOR),
          })
        }
        existingMarkers.sort((a, b) => a.frame - b.frame || String(a.id).localeCompare(String(b.id)))
        if (markersWritten > 0) {
          const applied = await applyRustCommands(
            projectPath,
            { op: 'setMarkers', ...(compositionId && { compositionId }), markers: existingMarkers },
            {
              baseRevision: args.baseRevision,
              label: 'beats',
            },
          )
          revision = applied.revision
        } else if (args.baseRevision !== undefined) {
          const actual = typeof projectDoc?.revision === 'number' ? projectDoc.revision : 1
          if (args.baseRevision !== actual) {
            const err = new Error(`revision conflict: expected ${args.baseRevision}, actual ${actual}`)
            err.code = 'REVISION_CONFLICT'
            err.details = { expected: args.baseRevision, actual }
            throw err
          }
          revision = actual
        }
      }

      return {
        content: [
          {
            type: 'text',
            text: JSON.stringify(
              {
                ...song,
                fps,
                beatFrames,
                beatStrengths,
                barFrames,
                markersWritten,
                ...(revision !== undefined && { revision }),
                ...(warnings.length > 0 && { warnings }),
              },
              null,
              2,
            ),
          },
        ],
      }
    }

    case 'run': {
      const projectPath = await resolveProjectPath(args.projectPath)
      const label = args.label ? String(args.label).slice(0, 120) : 'command'
      if (args.inspect === true && args.command === undefined && args.commands === undefined) {
        const doc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
        if (doc?.schemaVersion !== '2.1') {
          throw new Error(
            `Unsupported project schemaVersion ${JSON.stringify(doc?.schemaVersion)}; schema "2.1" is required.`,
          )
        }
        return {
          content: [
            {
              type: 'text',
              text: JSON.stringify(
                {
                  saved: false,
                  revision: typeof doc.revision === 'number' ? doc.revision : 1,
                  project: {
                    schemaVersion: doc.schemaVersion,
                    id: doc.id,
                    name: doc.name,
                    metadata: doc.metadata,
                    media: doc.media,
                    timeline: doc.timeline,
                  },
                },
                null,
                2,
              ),
            },
          ],
        }
      }
      if (args.script !== undefined && args.command === undefined && args.commands === undefined) {
        throw new Error(
          '`run` no longer executes JS `script` strings (`node:vm` removed in 2.1). Pass a typed Rust `command` object or `commands` array (see `catalog` `commands`).',
        )
      }
      const payload = args.commands !== undefined ? args.commands : args.command
      const openWarning = await checkOpenProjectWarning(projectPath)
      const result = await applyRustCommands(projectPath, payload, {
        baseRevision: args.baseRevision,
        dryRun: Boolean(args.dryRun),
        summary: Boolean(args.summary),
        label,
      })
      if (openWarning) {
        const existing = Array.isArray(result.warnings) ? result.warnings : []
        if (!existing.includes(openWarning)) {
          result.warnings = [...existing, openWarning]
        }
      }
      return { content: [{ type: 'text', text: JSON.stringify(result, null, 2) }] }
    }

    case 'frame': {
      const projectPath = await resolveProjectPath(args.projectPath)
      const frame = Math.max(0, Math.floor(Number(args.frame ?? 0)))
      const addon = tryLoadAddon()
      const named = typeof args.outPath === 'string' && args.outPath.trim().length > 0 ? path.resolve(args.outPath) : null
      const keep = named !== null || Boolean(args.full)
      const outDir = named
        ? path.dirname(named)
        : keep
          ? path.join(path.dirname(projectPath), 'frames')
          : await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-frame-'))
      if (keep) await fs.mkdir(outDir, { recursive: true })
      const outPath = named ?? path.join(outDir, `frame-${frame}-${Date.now()}.png`)
      try {
        const projectJson = await fs.readFile(projectPath, 'utf8')
        if (addon?.renderProjectFrame) {
          const { resolvedMedia } = resolveProjectMediaMap(projectJson, path.dirname(projectPath))
          await addon.renderProjectFrame(projectJson, frame, outPath, resolvedMedia, true)
        } else {
          assertGenericCliFallbackAllowed(projectJson, 'frame')
          const cli = resolveEditorCliBin()
          await execEditorCli(cli, ['render', projectPath, '--frame', String(frame), '--out', outPath, '--export'], {
            maxBuffer: 10 * 1024 * 1024,
          })
        }
        const bytes = await fs.readFile(outPath)
        const dim = readPngDimensions(bytes)
        const base64 = bytes.toString('base64')
        const meta = keep
          ? { path: outPath, bytes: bytes.length, width: dim.width, height: dim.height, frame }
          : { bytes: bytes.length, width: dim.width, height: dim.height, frame }
        return {
          content: [
            { type: 'image', data: base64, mimeType: 'image/png' },
            { type: 'text', text: JSON.stringify(meta) },
          ],
        }
      } finally {
        if (!keep) {
          await fs.rm(outDir, { recursive: true, force: true })
        }
      }
    }

    case 'export': {
      const projectPath = await resolveProjectPath(args.projectPath)
      const hasWidth = args.width !== undefined
      const hasHeight = args.height !== undefined
      if (hasWidth !== hasHeight) {
        throw new Error('`width` and `height` must be passed together.')
      }
      const addon = tryLoadAddon()
      const projectJson = await fs.readFile(projectPath, 'utf8')
      let projectDoc = null
      try {
        projectDoc = JSON.parse(projectJson)
      } catch {
        projectDoc = null
      }
      const resolvedProfile =
        typeof args.profile === 'string' && args.profile.trim().length > 0
          ? await resolveExportProfile(args.profile.trim(), projectDoc, path.dirname(projectPath))
          : null
      const codec = args.codec ? String(args.codec) : (resolvedProfile?.codec ?? 'hevc')
      const normalizedCodec = codec.toLowerCase()
      const isSequence =
        normalizedCodec.startsWith('exr') ||
        normalizedCodec.startsWith('openexr') ||
        normalizedCodec.startsWith('png')
      const outWidth = hasWidth ? Math.floor(args.width) : resolvedProfile?.width
      const outHeight = hasHeight ? Math.floor(args.height) : resolvedProfile?.height
      const bitRate =
        args.bitRate !== undefined ? parseBitrateBps(args.bitRate, 'bitRate') : resolvedProfile?.bitRate
      const audioBitRate =
        args.audioBitRate !== undefined
          ? parseBitrateBps(args.audioBitRate, 'audioBitRate')
          : resolvedProfile?.audioBitRate
      const ext =
        normalizedCodec.startsWith('prores') || normalizedCodec.startsWith('dnxhr')
          ? '.mov'
          : normalizedCodec.includes('vp9') || normalizedCodec.includes('webm')
            ? '.webm'
            : isSequence
              ? ''
              : '.mp4'
      const outPath = args.outPath
        ? path.resolve(String(args.outPath))
        : path.join(path.dirname(projectPath), 'exports', `export-${Date.now()}${ext}`)
      const noEditList = shouldUseMcpNoEditList({
        resolvedProfile,
        normalizedCodec,
        isSequence,
        hdr: args.hdr,
        outPath,
      })
      const hasAddonExport = Boolean(addon?.startExport && addon?.exportProgress)
      if (!hasAddonExport) {
        assertGenericCliFallbackAllowed(projectJson, 'export')
      }
      await fs.mkdir(isSequence && !/\.(exr|png)$/i.test(outPath) ? outPath : path.dirname(outPath), {
        recursive: true,
      })
      const defaultAudio =
        normalizedCodec.includes('vp9') || normalizedCodec.includes('webm')
          ? 'opus'
          : normalizedCodec.startsWith('prores') || normalizedCodec.startsWith('dnxhr') || isSequence
            ? 'pcm_s24le'
            : 'aac'
      const measureOutputBytes = async (targetPath) => {
        const st = await fs.stat(targetPath)
        if (!st.isDirectory()) return st.size
        const entries = await fs.readdir(targetPath, { withFileTypes: true })
        let total = 0
        for (const entry of entries) {
          if (entry.isFile()) {
            const fst = await fs.stat(path.join(targetPath, entry.name))
            total += fst.size
          }
        }
        return total
      }
      const started = performance.now()
      const resolvedMeta = {
        ...(resolvedProfile && { profile: resolvedProfile.id }),
        ...(outWidth !== undefined && outHeight !== undefined && { width: outWidth, height: outHeight }),
        ...(bitRate !== undefined && { bitRate }),
        ...(audioBitRate !== undefined && { audioBitRate }),
        ...(noEditList && { noEditList: true }),
      }
      if (hasAddonExport) {
        const { resolvedMedia, hasAudio } = resolveProjectMediaMap(projectJson, path.dirname(projectPath))
        const req = {
          projectJson,
          mediaFiles: resolvedMedia,
          outPath,
          codec,
          audioCodec: args.audioCodec ? String(args.audioCodec) : hasAudio ? defaultAudio : 'none',
          overwrite: true,
        }
        if (typeof args.alphaMode === 'string') req.alphaMode = args.alphaMode
        if (typeof args.hdr === 'string') req.hdr = args.hdr
        if (typeof args.from === 'number') req.fromFrame = Math.floor(args.from)
        if (typeof args.to === 'number') req.toFrame = Math.floor(args.to)
        if (outWidth !== undefined && outHeight !== undefined) {
          req.width = outWidth
          req.height = outHeight
        }
        if (bitRate !== undefined) req.bitRate = bitRate
        if (audioBitRate !== undefined) req.audioBitRate = audioBitRate
        if (noEditList) req.noEditList = true
        const jobId = addon.startExport(req)
        let progress = addon.exportProgress(jobId)
        while (progress.status === 'running') {
          onProgress?.({ done: progress.doneFrames, total: progress.totalFrames })
          await new Promise((r) => setTimeout(r, 40))
          progress = addon.exportProgress(jobId)
        }
        if (progress.status !== 'done') {
          throw new Error(progress.error || `Export ended with status ${progress.status}`)
        }
        const bytes = await measureOutputBytes(outPath)
        return {
          content: [
            {
              type: 'text',
              text: JSON.stringify(
                {
                  status: 'completed',
                  path: outPath,
                  codec,
                  ...resolvedMeta,
                  bytes,
                  durationMs: Math.round(performance.now() - started),
                  summary: progress.summary ?? null,
                },
                null,
                2,
              ),
            },
          ],
        }
      }
      const cli = resolveEditorCliBin()
      const cliArgs = ['export', projectPath, '--out', outPath, '--codec', codec]
      if (args.audioCodec) cliArgs.push('--audio-codec', String(args.audioCodec))
      if (args.alphaMode) cliArgs.push('--alpha', String(args.alphaMode))
      if (args.hdr) cliArgs.push('--hdr', String(args.hdr))
      if (typeof args.from === 'number') cliArgs.push('--from', String(Math.floor(args.from)))
      if (typeof args.to === 'number') cliArgs.push('--to', String(Math.floor(args.to)))
      if (outWidth !== undefined && outHeight !== undefined) {
        cliArgs.push('--width', String(outWidth), '--height', String(outHeight))
      }
      if (bitRate !== undefined) cliArgs.push('--bitrate', String(bitRate))
      if (audioBitRate !== undefined) cliArgs.push('--audio-bitrate', String(audioBitRate))
      if (noEditList) cliArgs.push('--no-edit-list')
      const { stdout } = await execEditorCli(cli, cliArgs, { maxBuffer: 10 * 1024 * 1024 })
      const bytes = await measureOutputBytes(outPath)
      return {
        content: [
          {
            type: 'text',
            text: JSON.stringify(
              {
                status: 'completed',
                path: outPath,
                codec,
                ...resolvedMeta,
                bytes,
                durationMs: Math.round(performance.now() - started),
                log: stdout.trim(),
              },
              null,
              2,
            ),
          },
        ],
      }
    }

    case 'cli': {
      const subcommand = typeof args.subcommand === 'string' ? args.subcommand.trim() : ''
      if (!subcommand) {
        throw new Error('`subcommand` is required for `cli` (see `catalog` `cliSubcommands`).')
      }
      const rawArgs = args.args === undefined ? [] : args.args
      if (!Array.isArray(rawArgs) || !rawArgs.every((a) => typeof a === 'string')) {
        throw new Error('`args` for `cli` must be an array of strings.')
      }
      const dedicatedToolHints = {
        catalog: 'Use the dedicated `catalog` MCP tool instead.',
        apply: 'Use the dedicated `run` MCP tool instead (preserves rotating backups and revision checks).',
        probe: 'Use the dedicated `probe` MCP tool instead.',
        beats: 'Use the dedicated `beats` MCP tool instead.',
        render: 'Use the dedicated `frame` MCP tool instead (routes through host addon when loaded).',
        export: 'Use the dedicated `export` MCP tool instead (routes through host addon when loaded).',
      }
      if (Object.hasOwn(dedicatedToolHints, subcommand)) {
        const err = new Error(`Subcommand \`${subcommand}\` is not exposed through \`cli\`. ${dedicatedToolHints[subcommand]}`)
        err.code = 'UNSUPPORTED_SUBCOMMAND'
        throw err
      }
      const rustCatalog = await loadRustCatalog()
      const allowedNames = rustCatalog.cliSubcommands.map((s) => s.name)
      if (!allowedNames.includes(subcommand)) {
        const err = new Error(
          `Unknown or disallowed \`cli\` subcommand \`${subcommand}\`. Allowed subcommands: ${allowedNames.join(', ')}.`,
        )
        err.code = 'UNSUPPORTED_SUBCOMMAND'
        throw err
      }
      const cli = resolveEditorCliBin()
      const started = performance.now()
      let stdout
      let stderr
      try {
        const res = await execEditorCli(cli, [subcommand, ...rawArgs], { maxBuffer: 20 * 1024 * 1024 })
        stdout = res.stdout ?? ''
        stderr = res.stderr ?? ''
      } catch (err) {
        throw parseCliStructuredError(err)
      }
      const trimmedOut = stdout.trim()
      let output = trimmedOut
      if (trimmedOut.startsWith('{') || trimmedOut.startsWith('[')) {
        try {
          output = JSON.parse(trimmedOut)
        } catch {}
      }
      return {
        content: [
          {
            type: 'text',
            text: JSON.stringify(
              {
                subcommand,
                args: rawArgs,
                output,
                ...(stderr.trim().length > 0 && { stderr: stderr.trim() }),
                durationMs: Math.round(performance.now() - started),
              },
              null,
              2,
            ),
          },
        ],
      }
    }

    default:
      throw new Error(`Unknown MCP tool: ${name}`)
  }
}
