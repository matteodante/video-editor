#!/usr/bin/env node
/**
 * Reproducible export benchmark for `video-editor` (and compatible N-API addons).
 *
 * Measures real end-to-end 10-bit HEVC + AAC hardware export throughput across:
 *   1. `core-4k10`: 3840x2160 @ 59.94 fps (600 frames = 10.01 s) with GPU color wheels + vignette.
 *   2. `flow-rsmb-1080p`: 1080x1920 @ 59.94 fps (300 frames = 5.01 s) with optical-flow speedCurve
 *      (1.5x -> 0.5x -> 1.5x) + 180-deg GPU vector motion blur + color grade.
 *   3. `stabilized-flow-1080p` (optional, `--with-stabilization` when addon exposes stabilization):
 *      single-pass input color conversion + gyro stabilization + optical-flow speedCurve + vector
 *      motion blur + color grade to 1080x1920 10-bit HEVC (0 intermediate files).
 *   4. Optional FFmpeg baselines (`--ffmpeg-baseline`) on the exact same 600-frame 4K 10-bit slice
 *      using the raw hardware encoder (`hevc_videotoolbox` on macOS, `hevc_nvenc` on Windows, p010le)
 *      and CPU software (`libx265`).
 *
 * Each workload runs in its own worker process (warmup + timed runs in one warm process, so fps keeps
 * meaning in-process export wall time), measured by `/usr/bin/time -l` on macOS and by
 * `scripts/bench-wintime.py` (a Windows job object) on Windows: peak memory of the process tree per
 * workload, and CPU per run from the worker's own CPU counters. Every FFmpeg baseline run is measured
 * the same way. The parent verifies every exported file with ffprobe after the worker exits. Each timed export and
 * each timed baseline run starts only once the whole machine's CPU is idle (`scripts/bench-load.mjs`); the load it
 * started on is in its row's `trials`.
 *
 * Examples:
 *   node scripts/bench-showcase.mjs
 *   node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline
 *   node scripts/bench-showcase.mjs --runs=5 --media=/path/to/clip.mp4 --addon=/path/to/addon.node --with-stabilization --ffmpeg-baseline
 *
 * Flags: --runs=N --warmup=N (or --no-warmup) --ffmpeg=PATH (ffprobe from the same folder) --keep-tmp
 *        --out-json=PATH | --out-json=auto (docs/bench-data/showcase-<machine id>.json)
 *        --machine-id=ID --machine-label=TEXT (override the detected ones)
 *        --x265-runs=N (default min(runs, 3): the CPU libx265 baseline takes minutes a run)
 *        --max-idle-load=PCT (default 5) --idle-attempts=N (default 40): the idle gate before each timed run
 *        --working-format=float16|float32|both (default float16): the project working format of every workload; a
 *        float32 row is the workload's id with `-fp32`, and `both` runs each workload in float16, then in float32
 *        --gpu-bound: add `gpu-stack-4k` (4K multi-pass GPU effect stack) to expose GPU bandwidth deltas between
 *        working formats without being masked by hardware decode/encode
 *        --only=id1,id2: run only matching workload ids (before the `-fp32` suffix)
 */
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { idleGateFromArgs, loadSnapshot, waitForIdle } from './bench-load.mjs'

const __filename = fileURLToPath(import.meta.url)
const ROOT_DIR = path.resolve(path.dirname(__filename), '..')
const FPS = 60000 / 1001

function argValue(prefix) {
  const hit = process.argv.find((a) => a.startsWith(prefix))
  return hit ? hit.slice(prefix.length) : null
}

function hasFlag(flag) {
  return process.argv.includes(flag)
}

function parseIntArg(prefix, fallback, allowZero = false) {
  const raw = argValue(prefix)
  if (raw == null) return fallback
  const n = Number.parseInt(raw, 10)
  assert(
    Number.isFinite(n) && (allowZero ? n >= 0 : n > 0),
    `Invalid integer for ${prefix}: ${raw}`,
  )
  return n
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

function resolveAddonAndFfmpeg() {
  const explicit = argValue('--addon=')
  const candidates = explicit
    ? [path.resolve(explicit)]
    : [
        path.join(
          ROOT_DIR,
          'desktop/apps/standalone/out/Video Editor.app/Contents/Resources/app/dist/editor_bridge.node',
        ),
        path.join(
          ROOT_DIR,
          'desktop/apps/standalone/out/Video Editor/resources/app/dist/editor_bridge.node',
        ),
        path.join(ROOT_DIR, 'desktop/apps/standalone/dist/editor_bridge.node'),
        path.join(ROOT_DIR, 'desktop/apps/standalone/dist/editor-addon.node'),
        path.join(ROOT_DIR, 'target/release/editor_bridge.node'),
        path.join(ROOT_DIR, 'target/release/libeditor_addon.dylib'),
        path.join(ROOT_DIR, 'target/release/editor_addon.dll'),
      ]

  const addonPath = candidates.find((p) => fs.existsSync(p))
  if (!addonPath) {
    throw new Error(
      'No N-API addon found. Pass --addon=/path/to/editor_bridge.node or build desktop/apps/standalone first.',
    )
  }

  let ffmpegLibDir = process.env.EDITOR_FFMPEG_LIBDIR || ''
  if (!ffmpegLibDir) {
    const adjacent = path.resolve(path.dirname(addonPath), '../ffmpeg')
    const adjacentBin = path.resolve(path.dirname(addonPath), '../bin')
    const bundleRoot = path.resolve(path.dirname(addonPath), '../../..')
    const vendorFfmpeg = path.join(
      ROOT_DIR,
      'vendor/ffmpeg',
      process.platform === 'darwin' ? 'macos-arm64/lib' : 'windows-x86_64/bin',
    )
    for (const dir of [adjacent, adjacentBin, bundleRoot, vendorFfmpeg]) {
      if (fs.existsSync(dir)) {
        ffmpegLibDir = dir
        break
      }
    }
  }
  return { addonPath, ffmpegLibDir }
}

function cleanToolEnv() {
  if (process.platform !== 'darwin' || !process.env.DYLD_LIBRARY_PATH) {
    return process.env
  }
  const env = { ...process.env }
  delete env.DYLD_LIBRARY_PATH
  return env
}

// `--ffmpeg=` or the first ffmpeg on PATH. A Scoop shim is resolved to the real binary, so the
// measured process tree is FFmpeg itself and not a launcher around it.
function resolveFfmpegTools() {
  let ffmpeg = argValue('--ffmpeg=')
  if (!ffmpeg && process.platform === 'win32') {
    for (const dir of (process.env.PATH || '').split(path.delimiter)) {
      const exe = path.join(dir, 'ffmpeg.exe')
      if (!dir || !fs.existsSync(exe)) continue
      const shim = path.join(dir, 'ffmpeg.shim')
      const target = fs.existsSync(shim) && fs.readFileSync(shim, 'utf8').match(/^path\s*=\s*"?([^"\r\n]+)"?/m)
      ffmpeg = target ? target[1] : exe
      break
    }
  }
  if (!ffmpeg) return { FFMPEG: 'ffmpeg', FFPROBE: 'ffprobe' }
  const probe = path.join(path.dirname(ffmpeg), process.platform === 'win32' ? 'ffprobe.exe' : 'ffprobe')
  return { FFMPEG: ffmpeg, FFPROBE: fs.existsSync(probe) ? probe : 'ffprobe' }
}

const { FFMPEG, FFPROBE } = resolveFfmpegTools()
const NVENC_HEVC10 = ['-c:v', 'hevc_nvenc', '-preset', 'p4', '-profile:v', 'main10', '-pix_fmt', 'p010le']
const HWDEC = process.platform === 'darwin' ? ['-hwaccel', 'videotoolbox'] : ['-hwaccel', 'd3d11va'] // the ceiling rows decode on the GPU too

// A one-frame encode proves the encoder runs on this machine, which `ffmpeg -encoders` does not.
function encoderWorks(encoderArgs) {
  try {
    execFileSync(
      FFMPEG,
      ['-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=size=1280x720:rate=30', '-frames:v', '1', ...encoderArgs, '-f', 'null', '-'],
      { stdio: 'pipe', env: cleanToolEnv() },
    )
    return true
  } catch {
    return false
  }
}

function tryExec(cmd, args) {
  try {
    return execFileSync(cmd, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
  } catch {
    return ''
  }
}

const MEASUREMENT = {
  darwin: {
    wrapper: '/usr/bin/time -l',
    cpu: 'user+sys of the measured process and the children it waited for',
    memory:
      'maximum resident set size (ru_maxrss); peakFootprintMb is the peak memory footprint (phys_footprint), which also counts the Metal buffers and textures the process owns',
  },
  win32: {
    wrapper: 'scripts/bench-wintime.py (Windows job object)',
    cpu: 'TotalUserTime+TotalKernelTime of every process in the job (the whole tree)',
    memory:
      'PeakJobMemoryUsed: peak private memory committed by the whole tree at one time (commit, not resident set; GPU VRAM is not counted). rootPeakWorkingSetMb is the top process peak working set',
  },
}[process.platform] || { wrapper: 'none (worker process.resourceUsage)', cpu: 'worker only', memory: 'worker maxRSS' }

function machineIdentity() {
  const cpu = (os.cpus()[0]?.model || 'unknown').trim()
  let osName = `${os.type()} ${os.release()}`
  let gpu = 'unknown'
  let gpuShort = gpu
  let idBase = 'unknown'
  if (process.platform === 'win32') {
    osName = `${os.version()} (${os.release()})`
    const gpus = tryExec('powershell.exe', [
      '-NoProfile', '-NonInteractive', '-Command', '(Get-CimInstance Win32_VideoController).Name',
    ]).split(/\r?\n/).map((s) => s.trim()).filter(Boolean)
    gpu = gpus.find((n) => /nvidia|geforce|radeon rx|arc a|arc b/i.test(n)) || gpus[0] || gpu
    gpuShort = gpu.match(/(rtx|gtx|rx|arc)\s*[a-z]?\d+\w*(\s+(ti|super|xtx|xt))?/i)?.[0] || gpu
    idBase = `windows-${gpuShort.toLowerCase().replace(/[^a-z0-9]/g, '')}`
  } else if (process.platform === 'darwin') {
    const ver = tryExec('sw_vers', ['-productVersion'])
    osName = `macOS ${ver || os.release()}`
    let cores = ''
    try {
      const d = JSON.parse(tryExec('system_profiler', ['SPDisplaysDataType', '-json'])).SPDisplaysDataType?.[0]
      gpu = d?.sppci_model || cpu
      cores = d?.sppci_cores ? ` (${d.sppci_cores}-core GPU)` : ''
    } catch {
      gpu = cpu
    }
    gpuShort = gpu
    gpu = `${gpu}${cores}`
    idBase = `macos-${cpu.replace(/^apple\s+/i, '').toLowerCase().replace(/[^a-z0-9]/g, '')}`
  }
  const driver = process.platform === 'win32' ? tryExec('nvidia-smi', ['--query-gpu=driver_version', '--format=csv,noheader']) : ''
  return {
    id: argValue('--machine-id=') || idBase,
    label: argValue('--machine-label=') || `${gpuShort} (${process.platform === 'win32' ? 'Windows' : process.platform === 'darwin' ? 'macOS' : os.type()})`,
    os: osName,
    cpu,
    gpu,
    gpuDriver: driver || null,
  }
}

let wintimeSeq = 0

function runTimedCommand(cmd, args, { env = cleanToolEnv(), timeoutMs = 300_000 } = {}) {
  const startNs = process.hrtime.bigint()
  let res
  let wintimeOut = null
  if (process.platform === 'darwin') {
    res = spawnSync('/usr/bin/time', ['-l', cmd, ...args], {
      encoding: 'utf8',
      env,
      timeout: timeoutMs,
      maxBuffer: 32 * 1024 * 1024,
    })
  } else if (process.platform === 'win32') {
    wintimeOut = path.join(os.tmpdir(), `bench-wintime-${process.pid}-${++wintimeSeq}.json`)
    const helper = path.join(path.dirname(__filename), 'bench-wintime.py')
    res = spawnSync(process.env.BENCH_PYTHON || 'python', ['-I', helper, wintimeOut, '--', cmd, ...args], {
      encoding: 'utf8',
      env,
      timeout: timeoutMs,
      maxBuffer: 32 * 1024 * 1024,
    })
  } else {
    res = spawnSync(cmd, args, {
      encoding: 'utf8',
      env,
      timeout: timeoutMs,
      maxBuffer: 32 * 1024 * 1024,
    })
  }
  const fallbackWallSec = Number(process.hrtime.bigint() - startNs) / 1e9
  const tree = wintimeOut && fs.existsSync(wintimeOut) ? JSON.parse(fs.readFileSync(wintimeOut, 'utf8')) : null
  if (wintimeOut) fs.rmSync(wintimeOut, { force: true })
  if (res.error) {
    throw new Error(`Command failed (${cmd}): ${res.error.message}`)
  }
  if (res.status !== 0) {
    const tail = `${res.stdout || ''}\n${res.stderr || ''}`.trim().slice(-1500)
    throw new Error(`Command exited with ${res.status} (${cmd} ${args.join(' ')}):\n${tail}`)
  }

  const stderr = res.stderr || ''
  let wallSec = fallbackWallSec
  let userCpuSec = null
  let sysCpuSec = null
  let peakRssMb = null
  let peakFootprintMb = null
  let windowsTree = {}

  if (process.platform === 'win32') {
    assert(tree, `bench-wintime.py wrote no result for ${cmd}`)
    wallSec = tree.wallSec
    userCpuSec = tree.userCpuSec
    sysCpuSec = tree.sysCpuSec
    peakRssMb = tree.peakJobCommitMb
    windowsTree = {
      rootPeakWorkingSetMb: tree.rootPeakWorkingSetMb,
      processes: tree.processes,
      lingeringProcesses: tree.lingeringProcesses,
      gpu: tree.gpu,
    }
  } else if (process.platform === 'darwin') {
    const timeMatch = stderr.match(/([\d.]+)\s+real\s+([\d.]+)\s+user\s+([\d.]+)\s+sys/)
    if (timeMatch) {
      wallSec = Number.parseFloat(timeMatch[1])
      userCpuSec = Number.parseFloat(timeMatch[2])
      sysCpuSec = Number.parseFloat(timeMatch[3])
    }
    const rssMatch = stderr.match(/(\d+)\s+maximum resident set size/)
    if (rssMatch) {
      peakRssMb = Number.parseInt(rssMatch[1], 10) / (1024 * 1024)
    }
    const footprintMatch = stderr.match(/(\d+)\s+peak memory footprint/)
    if (footprintMatch) {
      peakFootprintMb = Number.parseInt(footprintMatch[1], 10) / (1024 * 1024)
    }
  } else {
    const lastLine = (res.stdout || '').trim().split(/\r?\n/).pop() || ''
    if (lastLine.startsWith('{') && lastLine.includes('"userCpuSec"')) {
      try {
        const parsed = JSON.parse(lastLine)
        userCpuSec = Number.isFinite(parsed.userCpuSec) ? parsed.userCpuSec : null
        sysCpuSec = Number.isFinite(parsed.sysCpuSec) ? parsed.sysCpuSec : null
        peakRssMb = Number.isFinite(parsed.peakRssMb) ? parsed.peakRssMb : null
      } catch {
        // Ignore malformed worker trailer and keep fallback wallSec
      }
    }
  }

  return { wallSec, userCpuSec, sysCpuSec, peakRssMb, peakFootprintMb, ...windowsTree, stdout: res.stdout || '', stderr }
}

function probeMedia(filePath) {
  const raw = execFileSync(
    FFPROBE,
    [
      '-v',
      'error',
      '-show_entries',
      'stream=index,codec_type,codec_name,pix_fmt,width,height,r_frame_rate,nb_frames,duration',
      '-show_entries',
      'format=duration,size',
      '-of',
      'json',
      filePath,
    ],
    { encoding: 'utf8', env: cleanToolEnv() },
  )
  const info = JSON.parse(raw)
  const video = (info.streams || []).find((s) => s.codec_type === 'video')
  assert(video, `No video stream found in ${filePath}`)
  const audio = (info.streams || []).find((s) => s.codec_type === 'audio') || null
  const [num, den] = String(video.r_frame_rate || '60/1')
    .split('/')
    .map((v) => Number.parseFloat(v))
  const fps = num > 0 && den > 0 ? num / den : 60
  const duration = Number.parseFloat(video.duration || info.format?.duration || '0')
  const nbFrames = video.nb_frames ? Number.parseInt(video.nb_frames, 10) : Math.round(duration * fps)
  return {
    width: video.width,
    height: video.height,
    codec: video.codec_name,
    pixFmt: video.pix_fmt,
    fps,
    duration,
    nbFrames,
    hasAudio: Boolean(audio),
    audioCodec: audio?.codec_name ?? null,
    sizeBytes: Number.parseInt(info.format?.size || '0', 10),
  }
}

function summarize(values) {
  const valid = values.filter((v) => Number.isFinite(v))
  if (valid.length === 0) return null
  const s = [...valid].sort((a, b) => a - b)
  const mid = Math.floor(s.length / 2)
  const median = s.length % 2 === 1 ? s[mid] : (s[mid - 1] + s[mid]) / 2
  return {
    runs: s.length,
    median: +median.toFixed(2),
    min: +s[0].toFixed(2),
    max: +s[s.length - 1].toFixed(2),
  }
}

function buildSyntheticInputs(tmpDir, nvencOk) {
  const videoPath = path.join(tmpDir, 'synthetic-4k10-5994.mp4')
  const encArgs =
    process.platform === 'darwin'
      ? ['-c:v', 'hevc_videotoolbox', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '60M', '-tag:v', 'hvc1']
      : nvencOk
        ? [...NVENC_HEVC10, '-b:v', '60M', '-tag:v', 'hvc1']
        : ['-c:v', 'libx265', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p10le', '-tag:v', 'hvc1']
  console.log(`Generating synthetic 10.5s 4K 10-bit 59.94 fps source via ${encArgs[1]}...`)
  execFileSync(
    FFMPEG,
    [
      '-y',
      '-v',
      'error',
      '-f',
      'lavfi',
      '-i',
      'testsrc2=size=3840x2160:rate=60000/1001:duration=10.5',
      ...encArgs,
      videoPath,
    ],
    { stdio: 'inherit', env: cleanToolEnv() },
  )
  return videoPath
}

function buildAudioBed(tmpDir, durationSec) {
  const wavPath = path.join(tmpDir, 'audio-bed-48k.wav')
  execFileSync(
    FFMPEG,
    [
      '-y',
      '-v',
      'error',
      '-f',
      'lavfi',
      '-i',
      `sine=frequency=220:sample_rate=48000:duration=${durationSec}`,
      '-ac',
      '2',
      wavPath,
    ],
    { stdio: 'pipe', env: cleanToolEnv() },
  )
  return wavPath
}

function makeProject({
  id,
  width,
  height,
  frames,
  videoPath,
  videoInfo,
  audioPath,
  audioDuration,
  sourceStartFrame,
  inputColor,
  speedCurve,
  motionBlur,
  stabilization,
  extraEffects,
}) {
  const sourceDurFrames = Math.max(frames * 2, Math.floor(videoInfo.duration * videoInfo.fps))
  const videoItem = {
    id: 'clip-v0',
    trackId: 't-video',
    from: 0,
    durationInFrames: frames,
    type: 'video',
    mediaId: 'v0',
    sourceWidth: videoInfo.width,
    sourceHeight: videoInfo.height,
    sourceFps: videoInfo.fps,
    sourceStart: sourceStartFrame,
    sourceDuration: sourceDurFrames,
    embeddedAudioMuted: true,
    speed: 1,
    ...(inputColor ? { inputColor } : {}),
    ...(speedCurve ? { speedCurve } : {}),
    ...(motionBlur ? { motionBlur } : {}),
    ...(stabilization ? { stabilization } : {}),
    transform: {
      x: 0,
      y: 0,
      width,
      height,
      rotation: 0,
      opacity: 1,
      aspectRatioLocked: true,
    },
  }

  const gradeItem = {
    id: 'adj-grade',
    trackId: 't-fx',
    from: 0,
    durationInFrames: frames,
    type: 'adjustment',
    label: 'Color Grade',
    effects: [
      {
        id: 'fx-wheels',
        enabled: true,
        effect: {
          type: 'gpu-effect',
          gpuEffectType: 'gpu-color-wheels',
          params: { exposure: 0.04, contrast: 1.06, saturation: 6 },
        },
      },
      {
        id: 'fx-vig',
        enabled: true,
        effect: {
          type: 'gpu-effect',
          gpuEffectType: 'gpu-vignette',
          params: { amount: 0.18 },
        },
      },
      ...(extraEffects || []),
    ],
  }

  const audioItem = {
    id: 'clip-a0',
    trackId: 't-audio',
    from: 0,
    durationInFrames: frames,
    type: 'audio',
    mediaId: 'a0',
    sourceStart: 0,
    sourceDuration: Math.round(audioDuration * FPS),
    volume: -6,
  }

  return {
    schemaVersion: '2.1',
    id,
    name: id,
    metadata: {
      width,
      height,
      fps: FPS,
      backgroundColor: '#06080c',
    },
    media: {
      v0: videoPath,
      a0: audioPath,
    },
    timeline: {
      masterBusDb: 0,
      tracks: [
        { id: 't-fx', name: 'V2', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-video', name: 'V1', kind: 'video', order: 1, visible: true, muted: false, solo: false, volume: 0 },
        { id: 't-audio', name: 'A1', kind: 'audio', order: 2, visible: true, muted: false, solo: false, volume: 0 },
      ],
      items: [gradeItem, videoItem, audioItem],
      transitions: [],
      keyframes: [],
      compositions: [],
    },
  }
}

async function exportOnce(addon, project, outPath, expectedFrames) {
  const cpu0 = process.cpuUsage()
  const t0 = performance.now()
  const jobId = addon.startExport({
    projectJson: JSON.stringify(project),
    mediaFiles: project.media,
    outPath,
    codec: 'hevc_main10',
    audioCodec: 'aac',
    bitsPerPixel: 0.25,
    overwrite: true,
  })
  let progress = addon.exportProgress(jobId)
  while (progress.status === 'running') {
    await sleep(10)
    progress = addon.exportProgress(jobId)
  }
  const wallMs = performance.now() - t0
  const cpu = process.cpuUsage(cpu0)
  if (progress.status !== 'done') {
    throw new Error(`Export ${project.id} failed (${progress.status}): ${progress.error}`)
  }
  const summary = progress.summary
  assert(summary, `Missing summary for completed export ${project.id}`)
  assert.equal(summary.frames, expectedFrames, `Expected ${expectedFrames} frames, got ${summary.frames}`)
  // Addons that report it say which working format the frames were drawn in; a float32 row that fell back to
  // float16 is not a float32 measurement.
  const asked = project.metadata.workingFormat ?? 'float16'
  if (summary.workingFormat != null) {
    assert.equal(summary.workingFormat, asked, `${project.id} was drawn in ${summary.workingFormat}, not ${asked}`)
  } else {
    assert.equal(asked, 'float16', `${project.id}: this addon does not report its working format`)
  }
  return {
    wallMs,
    engineMs: summary.elapsedMs,
    cpuSec: (cpu.user + cpu.system) / 1e6,
    workingFormat: summary.workingFormat ?? null,
  }
}

// Worker process: one workload's warmup and timed runs in one warm process, as the in-process
// benchmark always ran them. It prints one `benchRun` line per export; the parent verifies the files.
async function runExportWorker() {
  const payloadPath = argValue('--payload=')
  assert(payloadPath && fs.existsSync(payloadPath), 'Missing --payload file')
  const payload = JSON.parse(fs.readFileSync(payloadPath, 'utf8'))

  if (payload.ffmpegLibDir) {
    process.env.EDITOR_FFMPEG_LIBDIR = payload.ffmpegLibDir
    if (process.platform === 'win32') {
      process.env.PATH = `${payload.ffmpegLibDir}${path.delimiter}${process.env.PATH || ''}`
    }
  }
  const require = createRequire(import.meta.url)
  let addon
  try {
    addon = require(payload.addonPath)
  } catch (err) {
    const vendorLib = path.join(ROOT_DIR, 'vendor/ffmpeg/macos-arm64/lib')
    const fallbackLib = payload.ffmpegLibDir || vendorLib
    if (
      process.platform === 'darwin' &&
      err?.code === 'ERR_DLOPEN_FAILED' &&
      !process.env._BENCH_REEXEC &&
      fs.existsSync(fallbackLib)
    ) {
      const res = spawnSync(process.execPath, process.argv.slice(1), {
        stdio: 'inherit',
        env: {
          ...process.env,
          _BENCH_REEXEC: '1',
          DYLD_LIBRARY_PATH: [fallbackLib, process.env.DYLD_LIBRARY_PATH].filter(Boolean).join(':'),
          EDITOR_FFMPEG_LIBDIR: fallbackLib,
        },
      })
      process.exit(res.status ?? 1)
    }
    throw err
  }

  if (payload.requireStabilization) {
    assert.equal(
      typeof addon.stabilizationMethods,
      'function',
      '--with-stabilization requires an addon exposing stabilizationMethods()',
    )
    const probe =
      typeof addon.probeStabilization === 'function' ? await addon.probeStabilization(payload.requireStabilization) : null
    assert.ok(probe && probe.status === 'ready', `Input media is not gyro-ready: ${JSON.stringify(probe)}`)
  }

  for (let i = 0; i < payload.warmup + payload.runs; i++) {
    const warmup = i < payload.warmup
    const outPath = path.join(payload.outDir, `${payload.id}-${i}.mp4`)
    const idle = warmup ? null : await waitForIdle(payload.idleGate, `${payload.id} run ${i - payload.warmup + 1}/${payload.runs}`)
    const res = await exportOnce(addon, payload.project, outPath, payload.frames)
    console.log(JSON.stringify({ benchRun: { warmup, outPath, idle, ...res } }))
  }
  if (process.platform !== 'darwin') {
    const ru = process.resourceUsage()
    console.log(
      JSON.stringify({ userCpuSec: ru.userCPUTime / 1e6, sysCpuSec: ru.systemCPUTime / 1e6, peakRssMb: ru.maxRSS / 1024 }),
    )
  }
}

function verifyAddonOutput(project, outPath, expectedFrames) {
  const probed = probeMedia(outPath)
  assert.equal(probed.codec, 'hevc', `Expected hevc output, got ${probed.codec}`)
  assert.ok(
    probed.pixFmt.includes('10'),
    `Expected 10-bit pix_fmt (p010le/yuv420p10le), got ${probed.pixFmt}`,
  )
  assert.equal(probed.width, project.metadata.width)
  assert.equal(probed.height, project.metadata.height)
  assert.equal(probed.nbFrames, expectedFrames)
  assert.equal(probed.hasAudio, true, 'Expected muxed AAC audio stream')
  assert.equal(probed.audioCodec, 'aac')
  return { sizeMb: probed.sizeBytes / (1024 * 1024), pixFmt: probed.pixFmt }
}

function runFfmpegBaseline({ label, videoPath, audioPath, startSec, frames, outPath, decoderArgs = [], encoderArgs, targetBitrateBps }) {
  const timing = runTimedCommand(
    FFMPEG,
    [
      '-y',
      '-v',
      'error',
      ...decoderArgs,
      '-ss',
      startSec.toFixed(6),
      '-i',
      videoPath,
      '-i',
      audioPath,
      '-map',
      '0:v:0',
      '-map',
      '1:a:0',
      '-frames:v',
      String(frames),
      '-vf',
      'scale=3840:2160:force_original_aspect_ratio=increase,crop=3840:2160',
      '-r',
      '60000/1001',
      ...encoderArgs,
      '-b:v',
      String(targetBitrateBps),
      '-c:a',
      'aac',
      '-b:a',
      '192k',
      '-shortest',
      outPath,
    ],
    { timeoutMs: 1_800_000 },
  )
  const wallMs = timing.wallSec * 1000
  const probed = probeMedia(outPath)
  assert.equal(probed.codec, 'hevc', `${label}: expected hevc`)
  assert.equal(probed.width, 3840)
  assert.equal(probed.height, 2160)
  assert.equal(probed.nbFrames, frames, `${label}: expected ${frames} frames, got ${probed.nbFrames}`)
  return {
    wallMs,
    fps: frames / (wallMs / 1000),
    sizeMb: probed.sizeBytes / (1024 * 1024),
    pixFmt: probed.pixFmt,
    cpuSec: timing.userCpuSec != null && timing.sysCpuSec != null ? timing.userCpuSec + timing.sysCpuSec : null,
    peakRssMb: timing.peakRssMb,
    rootPeakWorkingSetMb: timing.rootPeakWorkingSetMb,
    gpu: timing.gpu,
  }
}

// Repeats one baseline, each timed run after the idle gate, and folds its runs into the report's baseline row.
async function measureBaseline({ id, title, runs, warmup, decoderArgs, encoderArgs, common, idleGate }) {
  for (let i = 0; i < warmup; i++) {
    runFfmpegBaseline({ ...common, label: `${id}-warmup`, decoderArgs, encoderArgs })
  }
  const list = []
  for (let i = 0; i < runs; i++) {
    const idle = await waitForIdle(idleGate, `${id} run ${i + 1}/${runs}`)
    const r = { ...runFfmpegBaseline({ ...common, label: id, decoderArgs, encoderArgs }), idle }
    list.push(r)
    console.log(
      `[${id} run ${i + 1}/${runs}] wall=${r.wallMs.toFixed(0)} ms (${r.fps.toFixed(2)} fps) cpu=${r.cpuSec?.toFixed(2)} s peak=${Math.round(r.peakRssMb ?? 0)} MB, started at CPU ${idle.cpuBusyPct}%`,
    )
  }
  const last = list[list.length - 1]
  return {
    id,
    title,
    frames: common.frames,
    pixFmt: last.pixFmt,
    sizeMb: +last.sizeMb.toFixed(2),
    wallMs: summarize(list.map((r) => r.wallMs)),
    fps: summarize(list.map((r) => r.fps)),
    errors: 0,
    totalCpuSec: summarize(list.map((r) => r.cpuSec)),
    peakRssMb: summarize(list.map((r) => r.peakRssMb)),
    ...(process.platform === 'win32'
      ? { rootPeakWorkingSetMb: summarize(list.map((r) => r.rootPeakWorkingSetMb)), gpu: last.gpu }
      : {}),
    trials: list.map((r) => ({
      wallMs: +r.wallMs.toFixed(0),
      fps: +r.fps.toFixed(2),
      cpuSec: r.cpuSec != null ? +r.cpuSec.toFixed(2) : null,
      idle: r.idle,
    })),
  }
}

async function main() {
  if (hasFlag('--worker')) {
    await runExportWorker()
    return
  }

  const runs = parseIntArg('--runs=', 5)
  const warmup = hasFlag('--no-warmup') ? 0 : parseIntArg('--warmup=', 1, true)
  const x265Runs = parseIntArg('--x265-runs=', Math.min(runs, 3))
  const idleGate = idleGateFromArgs()
  const withStabilization = hasFlag('--with-stabilization')
  const withGpuBound = hasFlag('--gpu-bound')
  const onlyArg = argValue('--only=')
  const onlyIds = onlyArg
    ? new Set(
        onlyArg
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
      )
    : null
  const runBaseline = hasFlag('--ffmpeg-baseline')
  const keepTmp = hasFlag('--keep-tmp')
  const mediaArg = argValue('--media=')
  const workingFormatArg = argValue('--working-format=') || 'float16'
  const workingFormats = { float16: ['float16'], float32: ['float32'], both: ['float16', 'float32'] }[workingFormatArg]
  assert(workingFormats, `--working-format must be float16, float32 or both, not ${workingFormatArg}`)
  const machineId = machineIdentity()
  const outJsonArg = argValue('--out-json=')
  const outJsonPath =
    outJsonArg === 'auto' ? path.join(ROOT_DIR, 'docs/bench-data', `showcase-${machineId.id}.json`) : outJsonArg
  const nvencOk = process.platform === 'win32' && encoderWorks(NVENC_HEVC10)

  const { addonPath, ffmpegLibDir } = resolveAddonAndFfmpeg()

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'video-editor-bench-'))
  try {
    const videoPath = mediaArg ? path.resolve(mediaArg) : buildSyntheticInputs(tmpDir, nvencOk)
    assert(fs.existsSync(videoPath), `Media file not found: ${videoPath}`)
    const videoInfo = probeMedia(videoPath)
    const audioDuration = 12
    const audioPath = buildAudioBed(tmpDir, audioDuration)

    // Leave 60 frames (~1s) of source headroom if clip is long enough so 0.5x/1.5x ramps stay well inside bounds.
    const sourceStartFrame = videoInfo.duration > 15 ? 60 : 0
    const startSec = sourceStartFrame / videoInfo.fps

    const cpus = os.cpus()
    const loadAvg = os.loadavg().map((v) => +v.toFixed(2))
    const loadBefore = await loadSnapshot()
    const machine = {
      platform: `${os.platform()} ${os.release()} (${os.arch()})`,
      cpu: cpus[0]?.model || 'unknown',
      cores: cpus.length,
      ramGb: +(os.totalmem() / (1024 ** 3)).toFixed(1),
      loadAvg1_5_15: loadAvg,
      // No path of this machine goes into a report: the addon by file name, the clip by its format.
      addon: path.basename(addonPath),
      input: {
        synthetic: !mediaArg,
        width: videoInfo.width,
        height: videoInfo.height,
        codec: videoInfo.codec,
        pixFmt: videoInfo.pixFmt,
        fps: +videoInfo.fps.toFixed(3),
      },
      ...machineId,
      loadBefore,
    }

    const workloads = [
      {
        id: 'core-4k10',
        title: '4K 10-bit graded export (3840x2160 @ 59.94 fps, color wheels + vignette + AAC)',
        frames: 600,
        project: makeProject({
          id: 'bench-core-4k10',
          width: 3840,
          height: 2160,
          frames: 600,
          videoPath,
          videoInfo,
          audioPath,
          audioDuration,
          sourceStartFrame,
        }),
      },
      {
        id: 'flow-rsmb-1080p',
        title: 'Optical-flow speed ramp (1.5x->0.5x->1.5x) + 180-deg vector motion blur (1080x1920 @ 59.94 fps)',
        frames: 300,
        project: makeProject({
          id: 'bench-flow-rsmb-1080p',
          width: 1080,
          height: 1920,
          frames: 300,
          videoPath,
          videoInfo,
          audioPath,
          audioDuration,
          sourceStartFrame,
          speedCurve: {
            keys: [
              { frame: 0, speed: 1.5, ease: 'smooth' },
              { frame: 150, speed: 0.5, ease: 'smooth' },
              { frame: 300, speed: 1.5 },
            ],
          },
          motionBlur: {
            shutterDegrees: 180,
            smoothSlowMotion: 'optical-flow',
            flowDetail: 'normal',
            flowEdges: 'mix',
          },
        }),
      },
    ]

    if (withGpuBound) {
      workloads.push({
        id: 'gpu-stack-4k',
        title: '4K 10-bit GPU-bound effect stack (color wheels + 2x Gaussian blur + glow + vignette @ 59.94 fps)',
        frames: 300,
        project: makeProject({
          id: 'bench-gpu-stack-4k',
          width: 3840,
          height: 2160,
          frames: 300,
          videoPath,
          videoInfo,
          audioPath,
          audioDuration,
          sourceStartFrame,
          extraEffects: [
            {
              id: 'fx-blur-1',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-gaussian-blur',
                params: { radius: 14, samples: 12 },
              },
            },
            {
              id: 'fx-glow',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-glow',
                params: { amount: 0.45, radius: 18, threshold: 0.6 },
              },
            },
            {
              id: 'fx-blur-2',
              enabled: true,
              effect: {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-gaussian-blur',
                params: { radius: 10, samples: 10 },
              },
            },
          ],
        }),
      })
    }

    if (withStabilization) {
      const inputColor = argValue('--input-color=') || undefined
      workloads.push({
        id: 'stabilized-flow-1080p',
        title: 'Single-pass gyro stabilization + D-Log M + optical-flow speed ramp + vector blur (1080x1920 @ 59.94 fps)',
        frames: 300,
        requireStabilization: videoPath,
        project: makeProject({
          id: 'bench-stabilized-flow-1080p',
          width: 1080,
          height: 1920,
          frames: 300,
          videoPath,
          videoInfo,
          audioPath,
          audioDuration,
          sourceStartFrame,
          inputColor,
          speedCurve: {
            keys: [
              { frame: 0, speed: 1.5, ease: 'smooth' },
              { frame: 150, speed: 0.5, ease: 'smooth' },
              { frame: 300, speed: 1.5 },
            ],
          },
          motionBlur: {
            shutterDegrees: 180,
            smoothSlowMotion: 'optical-flow',
            flowDetail: 'normal',
            flowEdges: 'mix',
          },
          stabilization: {
            enabled: true,
            method: 'Default',
            params: {},
            fov: 1.0,
            horizonLockPercent: 0,
            horizonLockRoll: 0,
            adaptiveZoomSeconds: 4.0,
          },
        }),
      })
    }

    const selectedWorkloads = onlyIds ? workloads.filter((w) => onlyIds.has(w.id)) : workloads
    assert(selectedWorkloads.length > 0, `No workloads matched --only=${onlyArg}`)

    // A float32 row is the same workload with the project's working format set to float32.
    const rows = selectedWorkloads.flatMap((w) =>
      workingFormats.map((workingFormat) =>
        workingFormat === 'float16'
          ? { ...w, workingFormat }
          : {
              ...w,
              workingFormat,
              id: `${w.id}-fp32`,
              title: `${w.title}, float32 working format`,
              project: {
                ...w.project,
                id: `${w.project.id}-fp32`,
                name: `${w.project.id}-fp32`,
                metadata: { ...w.project.metadata, workingFormat },
              },
            },
      ),
    )

    const results = []
    for (const w of rows) {
      const payloadPath = path.join(tmpDir, `${w.id}-payload.json`)
      fs.writeFileSync(
        payloadPath,
        JSON.stringify({
          addonPath,
          ffmpegLibDir,
          project: w.project,
          frames: w.frames,
          warmup,
          runs,
          outDir: tmpDir,
          id: w.id,
          requireStabilization: w.requireStabilization || null,
          idleGate,
        }),
      )
      console.log(`[${w.id}] worker: ${warmup} warmup + ${runs} timed exports...`)
      const worker = runTimedCommand(process.execPath, [__filename, '--worker', `--payload=${payloadPath}`], {
        timeoutMs: (warmup + runs) * 600_000 + runs * idleGate.attempts * (idleGate.sampleSec + idleGate.pauseSec) * 1000,
      })
      // Per-run CPU is the worker's own counter: the whole tree only while the worker spawns nothing.
      if (process.platform === 'win32') {
        assert.equal(worker.processes, 1, `${w.id}: the export worker spawned child processes`)
      }
      const exportsDone = worker.stdout
        .split(/\r?\n/)
        .filter((l) => l.startsWith('{"benchRun"'))
        .map((l) => JSON.parse(l).benchRun)
      assert.equal(exportsDone.length, warmup + runs, `${w.id}: expected ${warmup + runs} exports from the worker`)

      const timed = []
      for (const run of exportsDone) {
        const verified = verifyAddonOutput(w.project, run.outPath, w.frames)
        fs.rmSync(run.outPath, { force: true })
        if (run.warmup) continue
        timed.push({ ...run, ...verified, fps: w.frames / (run.wallMs / 1000) })
        const res = timed[timed.length - 1]
        console.log(
          `[${w.id} run ${timed.length}/${runs}] wall=${res.wallMs.toFixed(0)} ms (${res.fps.toFixed(2)} fps) engine=${res.engineMs.toFixed(0)} ms cpu=${res.cpuSec.toFixed(2)} s size=${res.sizeMb.toFixed(2)} MB, started at CPU ${res.idle.cpuBusyPct}%`,
        )
      }
      const fpsSummary = summarize(timed.map((r) => r.fps))
      const last = timed[timed.length - 1]
      results.push({
        id: w.id,
        title: w.title,
        workingFormat: w.workingFormat,
        engineWorkingFormat: [...new Set(timed.map((r) => r.workingFormat))].join(',') || null,
        frames: w.frames,
        clipSeconds: +(w.frames / FPS).toFixed(2),
        pixFmt: last.pixFmt,
        sizeMb: +last.sizeMb.toFixed(2),
        wallMs: summarize(timed.map((r) => r.wallMs)),
        engineMs: summarize(timed.map((r) => r.engineMs)),
        fps: fpsSummary,
        realtimeRatio: +(fpsSummary.median / FPS).toFixed(2),
        errors: 0,
        totalCpuSec: summarize(timed.map((r) => r.cpuSec)),
        peakRssMb: summarize([worker.peakRssMb]),
        ...(worker.peakFootprintMb != null ? { peakFootprintMb: summarize([worker.peakFootprintMb]) } : {}),
        trials: timed.map((r) => ({
          wallMs: +r.wallMs.toFixed(0),
          fps: +r.fps.toFixed(2),
          engineMs: +r.engineMs.toFixed(0),
          cpuSec: +r.cpuSec.toFixed(2),
          idle: r.idle,
        })),
        worker: {
          scope: `one process: ${warmup} warmup + ${runs} timed exports, each timed export after the idle gate`,
          wallSec: worker.wallSec,
          userCpuSec: worker.userCpuSec,
          sysCpuSec: worker.sysCpuSec,
          ...(process.platform === 'win32'
            ? { processes: worker.processes, rootPeakWorkingSetMb: worker.rootPeakWorkingSetMb, gpu: worker.gpu }
            : {}),
        },
      })
    }

    const baselines = []
    const notMeasured = []
    if (runBaseline) {
      const targetBitrateBps = Math.round(3840 * 2160 * FPS * 0.25)
      const common = { videoPath, audioPath, startSec, frames: 600, outPath: path.join(tmpDir, 'ffmpeg-baseline-4k10.mp4'), targetBitrateBps }
      if (process.platform === 'darwin') {
        baselines.push(
          await measureBaseline({
            id: 'ffmpeg-hevc-videotoolbox-4k10',
            title: 'FFmpeg hevc_videotoolbox 10-bit, VideoToolbox decode, scale (ceiling baseline, no grading)',
            decoderArgs: HWDEC,
            runs,
            warmup,
            encoderArgs: ['-c:v', 'hevc_videotoolbox', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-tag:v', 'hvc1'],
            common,
            idleGate,
          }),
        )
      } else if (process.platform === 'win32') {
        const id = 'ffmpeg-hevc-nvenc-4k10'
        const title = 'FFmpeg hevc_nvenc 10-bit preset p4, D3D11VA decode, scale (ceiling baseline, no grading)'
        if (nvencOk) {
          baselines.push(
            await measureBaseline({ id, title, runs, warmup, decoderArgs: HWDEC, encoderArgs: [...NVENC_HEVC10, '-tag:v', 'hvc1'], common, idleGate }),
          )
        } else {
          notMeasured.push({ id, title, reason: `hevc_nvenc Main 10 does not run with the FFmpeg in versions.ffmpeg` })
        }
      }

      // CPU libx265 10-bit baseline: no warmup and --x265-runs runs (3 at most by default), because each takes minutes.
      baselines.push(
        await measureBaseline({
          id: 'ffmpeg-libx265-medium-4k10',
          title: 'FFmpeg CPU libx265 -preset medium 10-bit scale (no grading)',
          runs: x265Runs,
          warmup: 0,
          encoderArgs: ['-c:v', 'libx265', '-preset', 'medium', '-pix_fmt', 'yuv420p10le', '-tag:v', 'hvc1'],
          common,
          idleGate,
        }),
      )
    }

    machine.loadAfter = await loadSnapshot()
    const report = {
      timestamp: new Date().toISOString(),
      machine,
      idleGate,
      results,
      baselines,
      notMeasured,
      measurement: MEASUREMENT,
      versions: {
        node: process.version,
        ffmpeg: tryExec(FFMPEG, ['-hide_banner', '-version']).split(/\r?\n/)[0] || null,
      },
    }

    console.log('\n=== SUMMARY ===')
    console.log(`Machine: ${machine.id} (${machine.label}), ${machine.cpu}, GPU ${machine.gpu}${machine.gpuDriver ? ` driver ${machine.gpuDriver}` : ''}`)
    const loadText = (l) =>
      `CPU ${l.cpuBusyPct}% busy${l.gpu ? `, GPU ${l.gpu.utilPct}% ${l.gpu.tempC} C ${l.gpu.pstate}, ${l.gpu.encoderSessions} NVENC sessions` : ''}`
    console.log(`Load before: ${loadText(machine.loadBefore)} | after: ${loadText(machine.loadAfter)}`)
    console.log(`Measured with ${MEASUREMENT.wrapper}; peak memory = ${MEASUREMENT.memory}`)
    const usage = (r) =>
      `cpu ${r.totalCpuSec?.median ?? 'n/a'} s, peak ${r.peakRssMb ? Math.round(r.peakRssMb.median) : 'n/a'} MB${r.peakFootprintMb ? `, footprint ${Math.round(r.peakFootprintMb.median)} MB` : ''}`
    for (const r of results) {
      console.log(
        `${r.id}: median ${r.fps.median} fps (${r.fps.min}-${r.fps.max} fps), wall ${r.wallMs.median} ms, ${r.realtimeRatio}x real-time, ${r.sizeMb} MB, ${r.pixFmt}, ${usage(r)}, errors=${r.errors} (n=${r.fps.runs})`,
      )
    }
    for (const b of baselines) {
      console.log(
        `${b.id}: median ${b.fps.median} fps (${b.fps.min}-${b.fps.max} fps), wall ${b.wallMs.median} ms, ${b.sizeMb} MB, ${b.pixFmt}, ${usage(b)}, errors=${b.errors} (n=${b.fps.runs})`,
      )
    }
    for (const n of notMeasured) {
      console.log(`${n.id}: not measured: ${n.reason}`)
    }

    if (outJsonPath) {
      fs.mkdirSync(path.dirname(path.resolve(outJsonPath)), { recursive: true })
      fs.writeFileSync(outJsonPath, JSON.stringify(report, null, 2) + '\n', 'utf8')
      console.log(`Wrote JSON report to ${outJsonPath}`)
    }
  } finally {
    if (!keepTmp) {
      fs.rmSync(tmpDir, { recursive: true, force: true })
    } else {
      console.log(`Kept temp dir: ${tmpDir}`)
    }
  }
}

main().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
