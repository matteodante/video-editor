import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __filename = fileURLToPath(import.meta.url)
export const SCRIPTS_DIR = path.dirname(__filename)
export const ROOT_DIR = path.resolve(SCRIPTS_DIR, '..')
export const FPS_NUM = 60000
export const FPS_DEN = 1001
export const FPS = FPS_NUM / FPS_DEN

export function argValue(prefix) {
  const hit = process.argv.find((a) => a.startsWith(prefix))
  return hit ? hit.slice(prefix.length) : null
}

export function hasFlag(flag) {
  return process.argv.includes(flag)
}

export function parseIntArg(prefix, fallback, allowZero = false) {
  const raw = argValue(prefix)
  if (raw == null) return fallback
  const n = Number.parseInt(raw, 10)
  assert(
    Number.isFinite(n) && (allowZero ? n >= 0 : n > 0),
    `Invalid integer for ${prefix}: ${raw}`,
  )
  return n
}

export function cleanToolEnv() {
  if (process.platform !== 'darwin' || !process.env.DYLD_LIBRARY_PATH) {
    return process.env
  }
  const env = { ...process.env }
  delete env.DYLD_LIBRARY_PATH
  return env
}

// `--ffmpeg=` or the first ffmpeg on PATH. A Scoop shim is resolved to the real binary, so the
// measured process tree is FFmpeg itself and not a launcher around it.
export function resolveFfmpegTools() {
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

export const { FFMPEG, FFPROBE } = resolveFfmpegTools()
export const NVENC_HEVC10 = ['-c:v', 'hevc_nvenc', '-preset', 'p4', '-profile:v', 'main10', '-pix_fmt', 'p010le']
export const NVENC_H264 = ['-c:v', 'h264_nvenc', '-preset', 'p4', '-pix_fmt', 'nv12']
export const HWDEC = process.platform === 'darwin' ? ['-hwaccel', 'videotoolbox'] : ['-hwaccel', 'd3d11va']

// A one-frame encode proves the encoder runs on this machine, which `ffmpeg -encoders` does not.
export function encoderWorks(encoderArgs) {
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

export function tryExec(cmd, args) {
  try {
    return execFileSync(cmd, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
  } catch {
    return ''
  }
}

export function measurementMetadata({ darwinCpu, darwinMemory }) {
  return (
    {
      darwin: {
        wrapper: '/usr/bin/time -l',
        cpu: darwinCpu,
        memory: darwinMemory,
      },
      win32: {
        wrapper: 'scripts/bench-wintime.py (Windows job object)',
        cpu: 'TotalUserTime+TotalKernelTime of every process in the job (the whole tree)',
        memory:
          'PeakJobMemoryUsed: peak private memory committed by the whole tree at one time (commit, not resident set; GPU VRAM is not counted). rootPeakWorkingSetMb is the top process peak working set',
      },
    }[process.platform] || { wrapper: 'none (worker process.resourceUsage)', cpu: 'worker only', memory: 'worker maxRSS' }
  )
}

export function machineIdentity() {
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

export function resolveAddonAndFfmpeg(
  missingMessage = 'No N-API addon found. Pass --addon=/path/to/editor_bridge.node or build desktop/apps/standalone first.',
) {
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
    throw new Error(missingMessage)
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

export function loadAddonWithReexec(addonPath, ffmpegLibDir) {
  if (ffmpegLibDir) {
    process.env.EDITOR_FFMPEG_LIBDIR = ffmpegLibDir
    if (process.platform === 'win32') {
      process.env.PATH = `${ffmpegLibDir}${path.delimiter}${process.env.PATH || ''}`
    }
  }
  const require = createRequire(import.meta.url)
  try {
    return require(addonPath)
  } catch (err) {
    const vendorLib = path.join(ROOT_DIR, 'vendor/ffmpeg/macos-arm64/lib')
    const fallbackLib = ffmpegLibDir || vendorLib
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
}

let wintimeSeq = 0

export function runTimedCommand(
  cmd,
  args,
  { env = cleanToolEnv(), timeoutMs = 300_000, includeFootprint = false } = {},
) {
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
    const helper = path.join(SCRIPTS_DIR, 'bench-wintime.py')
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
    if (includeFootprint) {
      const footprintMatch = stderr.match(/(\d+)\s+peak memory footprint/)
      if (footprintMatch) {
        peakFootprintMb = Number.parseInt(footprintMatch[1], 10) / (1024 * 1024)
      }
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

  return {
    wallSec,
    userCpuSec,
    sysCpuSec,
    peakRssMb,
    ...(includeFootprint ? { peakFootprintMb } : {}),
    ...windowsTree,
    stdout: res.stdout || '',
    stderr,
  }
}

export function summarize(values) {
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
