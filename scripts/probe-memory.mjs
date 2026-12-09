#!/usr/bin/env node
/**
 * Cross-platform memory & VRAM probe for a 6-clip 4K export workload (or an attached PID).
 *
 * - macOS: samples `vmmap --summary <pid>` (malloc bytes, physical footprint, resident set)
 *   and `ps` RSS before, during, and after a 6-clip 4K export.
 * - Windows: queries DXGI `IDXGIAdapter3::QueryVideoMemoryInfo` (`LocalUsage` dedicated VRAM bytes)
 *   plus process working set / private commit (`K32GetProcessMemoryInfo`) before, during, and after
 *   the 6-clip 4K export workload.
 *
 * Flags:
 *   --pid=PID              Attach to an existing PID instead of launching a 6-clip 4K export
 *   --addon=PATH           Path to `editor_bridge.node`
 *   --media-dir=DIR        Directory containing clip1..clip6 (or auto-generates synthetic 4K clips)
 *   --project=PATH         Optional custom project JSON to export
 *   --codec=ID             Export codec (default: hevc_main10)
 *   --interval-ms=N        Sampling interval in ms (default: 500 on Windows, 1000 on macOS)
 *   --ffmpeg=PATH          Path to ffmpeg binary (ffprobe resolved alongside it)
 *   --out-json=PATH        Write structured JSON report to PATH
 *   --keep-tmp             Preserve generated synthetic clips and exported file
 */
import assert from 'node:assert/strict'
import { execFileSync, spawn, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __filename = fileURLToPath(import.meta.url)
const ROOT_DIR = path.resolve(path.dirname(__filename), '..')
const FPS_NUM = 60000
const FPS_DEN = 1001
const FPS = FPS_NUM / FPS_DEN
const MIB = 1024 * 1024

function argValue(prefix) {
  const hit = process.argv.find((a) => a.startsWith(prefix))
  return hit ? hit.slice(prefix.length) : null
}

function hasFlag(flag) {
  return process.argv.includes(flag)
}

function parseIntArg(prefix, fallback) {
  const raw = argValue(prefix)
  if (raw == null) return fallback
  const n = Number.parseInt(raw, 10)
  assert(Number.isFinite(n) && n > 0, `Invalid integer for ${prefix}: ${raw}`)
  return n
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

function cleanToolEnv() {
  if (process.platform !== 'darwin' || !process.env.DYLD_LIBRARY_PATH) {
    return process.env
  }
  const env = { ...process.env }
  delete env.DYLD_LIBRARY_PATH
  return env
}

function resolveFfmpegTools() {
  let ffmpeg = argValue('--ffmpeg=')
  if (!ffmpeg && process.platform === 'win32') {
    for (const dir of (process.env.PATH || '').split(path.delimiter)) {
      const exe = path.join(dir, 'ffmpeg.exe')
      if (!dir || !fs.existsSync(exe)) continue
      const shim = path.join(dir, 'ffmpeg.shim')
      const target =
        fs.existsSync(shim) &&
        fs.readFileSync(shim, 'utf8').match(/^path\s*=\s*"?([^"\r\n]+)"?/m)
      ffmpeg = target ? target[1] : exe
      break
    }
  }
  if (!ffmpeg) return { FFMPEG: 'ffmpeg', FFPROBE: 'ffprobe' }
  const probe = path.join(
    path.dirname(ffmpeg),
    process.platform === 'win32' ? 'ffprobe.exe' : 'ffprobe',
  )
  return { FFMPEG: ffmpeg, FFPROBE: fs.existsSync(probe) ? probe : 'ffprobe' }
}

const { FFMPEG, FFPROBE } = resolveFfmpegTools()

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
        path.join(ROOT_DIR, '../target/release/editor_bridge.node'),
      ]

  const addonPath = candidates.find((p) => fs.existsSync(p))
  if (!addonPath) {
    throw new Error(
      'No editor_bridge.node found. Pass --addon=/path/to/editor_bridge.node or build standalone first.',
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
    const parentVendorFfmpeg = path.join(
      ROOT_DIR,
      '../vendor/ffmpeg',
      process.platform === 'darwin' ? 'macos-arm64/lib' : 'windows-x86_64/bin',
    )
    for (const dir of [adjacent, adjacentBin, bundleRoot, vendorFfmpeg, parentVendorFfmpeg]) {
      if (fs.existsSync(dir)) {
        ffmpegLibDir = dir
        break
      }
    }
  }
  return { addonPath, ffmpegLibDir }
}

function parseSizeTokenToBytes(token) {
  const m = String(token || '')
    .trim()
    .match(/^([\d.]+)\s*([BKMGT]?)(?:i?B)?$/i)
  if (!m) return null
  const val = Number.parseFloat(m[1])
  if (!Number.isFinite(val)) return null
  const unit = m[2].toUpperCase()
  const mult =
    unit === 'T'
      ? 1024 ** 4
      : unit === 'G'
        ? 1024 ** 3
        : unit === 'M'
          ? 1024 ** 2
          : unit === 'K'
            ? 1024
            : 1
  return Math.round(val * mult)
}

function sampleDarwinPid(pid) {
  let rssBytes = null
  try {
    const psOut = execFileSync('ps', ['-o', 'rss=', '-p', String(pid)], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    }).trim()
    const kb = Number.parseInt(psOut, 10)
    if (Number.isFinite(kb)) rssBytes = kb * 1024
  } catch {
    return null
  }

  let mallocBytes = null
  let physicalFootprintBytes = null
  let physicalFootprintPeakBytes = null
  try {
    const vmmapOut = execFileSync('vmmap', ['--summary', String(pid)], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      timeout: 5000,
    })
    const fpMatch = vmmapOut.match(/Physical footprint:\s+([^\s\n]+)/i)
    if (fpMatch) physicalFootprintBytes = parseSizeTokenToBytes(fpMatch[1])
    const fpPeakMatch = vmmapOut.match(/Physical footprint \(peak\):\s+([^\s\n]+)/i)
    if (fpPeakMatch) physicalFootprintPeakBytes = parseSizeTokenToBytes(fpPeakMatch[1])

    let mallocSum = 0
    let sawMalloc = false
    for (const line of vmmapOut.split(/\r?\n/)) {
      if (!/^\s*MALLOC_/i.test(line)) continue
      const cols = line.trim().split(/\s{2,}/)
      if (cols.length >= 4) {
        const dirty = parseSizeTokenToBytes(cols[3])
        const resident = parseSizeTokenToBytes(cols[2])
        const bytes = dirty ?? resident
        if (bytes != null) {
          mallocSum += bytes
          sawMalloc = true
        }
      }
    }
    if (sawMalloc) mallocBytes = mallocSum
  } catch {
    // Process may have exited mid-sample
  }

  return {
    tMs: Date.now(),
    rssBytes,
    mallocBytes,
    physicalFootprintBytes,
    physicalFootprintPeakBytes,
  }
}

const WIN_PROBE_PY = `
import ctypes, json, sys
from ctypes import wintypes

class GUID(ctypes.Structure):
    _fields_ = [
        ("Data1", wintypes.DWORD),
        ("Data2", wintypes.WORD),
        ("Data3", wintypes.WORD),
        ("Data4", ctypes.c_ubyte * 8),
    ]

class LUID(ctypes.Structure):
    _fields_ = [("LowPart", wintypes.DWORD), ("HighPart", wintypes.LONG)]

class DXGI_ADAPTER_DESC1(ctypes.Structure):
    _fields_ = [
        ("Description", ctypes.c_wchar * 128),
        ("VendorId", wintypes.UINT),
        ("DeviceId", wintypes.UINT),
        ("SubSysId", wintypes.UINT),
        ("Revision", wintypes.UINT),
        ("DedicatedVideoMemory", ctypes.c_size_t),
        ("DedicatedSystemMemory", ctypes.c_size_t),
        ("SharedSystemMemory", ctypes.c_size_t),
        ("AdapterLuid", LUID),
        ("Flags", wintypes.UINT),
    ]

class DXGI_QUERY_VIDEO_MEMORY_INFO(ctypes.Structure):
    _fields_ = [
        ("Budget", ctypes.c_uint64),
        ("CurrentUsage", ctypes.c_uint64),
        ("AvailableForReservation", ctypes.c_uint64),
        ("CurrentReservation", ctypes.c_uint64),
    ]

class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
    ]

def com_call(ptr, index, restype, *argtypes):
    vtbl = ctypes.cast(ptr, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
    fn_type = ctypes.WINFUNCTYPE(restype, ctypes.c_void_p, *argtypes)
    return fn_type(vtbl[index])

IID_IDXGIFactory1 = GUID(0x770aae78, 0xf26f, 0x4dba, (ctypes.c_ubyte * 8)(0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87))
IID_IDXGIAdapter3 = GUID(0x645967a4, 0x1392, 0x4310, (ctypes.c_ubyte * 8)(0xa7, 0x98, 0x80, 0x53, 0xce, 0x3e, 0x93, 0xfd))

dxgi = ctypes.WinDLL("dxgi")
dxgi.CreateDXGIFactory1.argtypes = [ctypes.POINTER(GUID), ctypes.POINTER(ctypes.c_void_p)]
dxgi.CreateDXGIFactory1.restype = ctypes.c_long

factory = ctypes.c_void_p()
hr = dxgi.CreateDXGIFactory1(ctypes.byref(IID_IDXGIFactory1), ctypes.byref(factory))
if hr != 0 or not factory:
    print(json.dumps({"error": f"CreateDXGIFactory1 failed: 0x{hr & 0xffffffff:08x}"}))
    sys.exit(0)

enum_adapters1 = com_call(factory, 12, ctypes.c_long, wintypes.UINT, ctypes.POINTER(ctypes.c_void_p))
best = None
idx = 0
while True:
    adapter = ctypes.c_void_p()
    if enum_adapters1(factory, idx, ctypes.byref(adapter)) != 0 or not adapter:
        break
    idx += 1
    get_desc1 = com_call(adapter, 10, ctypes.c_long, ctypes.POINTER(DXGI_ADAPTER_DESC1))
    desc = DXGI_ADAPTER_DESC1()
    if get_desc1(adapter, ctypes.byref(desc)) == 0 and (desc.Flags & 2) == 0:
        if best is None or desc.DedicatedVideoMemory > best[0]:
            if best is not None:
                com_call(best[1], 2, ctypes.c_ulong)(best[1])
            best = (desc.DedicatedVideoMemory, adapter, desc.Description)
            continue
    com_call(adapter, 2, ctypes.c_ulong)(adapter)

vram_local_bytes = None
vram_budget_bytes = None
adapter_name = None
if best is not None:
    _, adapter, adapter_name = best
    qi = com_call(adapter, 0, ctypes.c_long, ctypes.POINTER(GUID), ctypes.POINTER(ctypes.c_void_p))
    adapter3 = ctypes.c_void_p()
    if qi(adapter, ctypes.byref(IID_IDXGIAdapter3), ctypes.byref(adapter3)) == 0 and adapter3:
        qvm = com_call(adapter3, 14, ctypes.c_long, wintypes.UINT, wintypes.UINT, ctypes.POINTER(DXGI_QUERY_VIDEO_MEMORY_INFO))
        mem_info = DXGI_QUERY_VIDEO_MEMORY_INFO()
        if qvm(adapter3, 0, 0, ctypes.byref(mem_info)) == 0:
            vram_local_bytes = int(mem_info.CurrentUsage)
            vram_budget_bytes = int(mem_info.Budget)
        com_call(adapter3, 2, ctypes.c_ulong)(adapter3)
    com_call(adapter, 2, ctypes.c_ulong)(adapter)

com_call(factory, 2, ctypes.c_ulong)(factory)

pid = int(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1].isdigit() else None
working_set_bytes = None
peak_working_set_bytes = None
private_bytes = None
vram_adapter_bytes = None
try:
    pdh = ctypes.WinDLL("pdh")
    pdh.PdhOpenQueryW.restype = ctypes.c_uint32
    pdh.PdhAddEnglishCounterW.restype = ctypes.c_uint32
    pdh.PdhCollectQueryData.restype = ctypes.c_uint32
    pdh.PdhGetFormattedCounterArrayW.restype = ctypes.c_uint32
    pdh.PdhCloseQuery.restype = ctypes.c_uint32
    class PDH_FMT_COUNTERVALUE_U(ctypes.Union):
        _fields_ = [("longValue", ctypes.c_long), ("doubleValue", ctypes.c_double), ("largeValue", ctypes.c_longlong)]
    class PDH_FMT_COUNTERVALUE(ctypes.Structure):
        _fields_ = [("CStatus", wintypes.DWORD), ("u", PDH_FMT_COUNTERVALUE_U)]
    class PDH_FMT_COUNTERVALUE_ITEM_W(ctypes.Structure):
        _fields_ = [("szName", wintypes.LPWSTR), ("FmtValue", PDH_FMT_COUNTERVALUE)]
    def pdh_sum(wildcard_path):
        q = wintypes.HANDLE()
        c = wintypes.HANDLE()
        if pdh.PdhOpenQueryW(None, 0, ctypes.byref(q)) != 0:
            return None
        try:
            if pdh.PdhAddEnglishCounterW(q, wildcard_path, 0, ctypes.byref(c)) != 0:
                return None
            if pdh.PdhCollectQueryData(q) != 0:
                return None
            buf_size = wintypes.DWORD(0)
            item_count = wintypes.DWORD(0)
            rc = pdh.PdhGetFormattedCounterArrayW(c, 0x00000400, ctypes.byref(buf_size), ctypes.byref(item_count), None)
            if rc != 0x800007D2 and rc != 0:
                return None
            if buf_size.value == 0:
                return 0
            buf = ctypes.create_string_buffer(buf_size.value)
            items = ctypes.cast(buf, ctypes.POINTER(PDH_FMT_COUNTERVALUE_ITEM_W))
            if pdh.PdhGetFormattedCounterArrayW(c, 0x00000400, ctypes.byref(buf_size), ctypes.byref(item_count), items) != 0:
                return None
            total = 0
            for i in range(item_count.value):
                if items[i].FmtValue.CStatus in (0, 1):
                    total += max(0, int(items[i].FmtValue.u.largeValue))
            return total
        finally:
            pdh.PdhCloseQuery(q)
    vram_adapter_bytes = pdh_sum("\\\\GPU Adapter Memory(*)\\\\Dedicated Usage")
    if pid:
        proc_vram = pdh_sum(f"\\\\GPU Process Memory(pid_{pid}_*)\\\\Dedicated Usage")
        if proc_vram is not None:
            vram_local_bytes = proc_vram
except Exception:
    pass

if pid:
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.OpenProcess.restype = wintypes.HANDLE
    k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    k32.K32GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD]
    k32.CloseHandle.argtypes = [wintypes.HANDLE]
    h = k32.OpenProcess(0x0400 | 0x0010, False, pid)
    if h:
        pmc = PROCESS_MEMORY_COUNTERS_EX()
        pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS_EX)
        if k32.K32GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb):
            working_set_bytes = int(pmc.WorkingSetSize)
            peak_working_set_bytes = int(pmc.PeakWorkingSetSize)
            private_bytes = int(pmc.PrivateUsage)
        k32.CloseHandle(h)

print(json.dumps({
    "adapter": adapter_name,
    "vramLocalUsageBytes": vram_local_bytes,
    "vramAdapterBytes": vram_adapter_bytes,
    "vramBudgetBytes": vram_budget_bytes,
    "workingSetBytes": working_set_bytes,
    "peakWorkingSetBytes": peak_working_set_bytes,
    "privateBytes": private_bytes,
}))
`

function sampleWindowsPid(pid) {
  try {
    const out = execFileSync(
      process.env.BENCH_PYTHON || 'python',
      ['-I', '-', pid ? String(pid) : '0'],
      {
        input: WIN_PROBE_PY,
        encoding: 'utf8',
        stdio: ['pipe', 'pipe', 'ignore'],
        timeout: 5000,
      },
    ).trim()
    if (!out) return null
    const parsed = JSON.parse(out)
    return { tMs: Date.now(), ...parsed }
  } catch {
    return null
  }
}

function sampleMemory(pid) {
  if (process.platform === 'darwin') return sampleDarwinPid(pid)
  if (process.platform === 'win32') return sampleWindowsPid(pid)
  return { tMs: Date.now(), rssBytes: process.memoryUsage().rss }
}

function generateSixClipSuite(dir) {
  const env = cleanToolEnv()
  fs.mkdirSync(dir, { recursive: true })
  const clips = []
  const sources = [
    { name: 'clip1.mp4', filter: 'testsrc2', codec: 'hevc10', freq: 220 },
    { name: 'clip2.mp4', filter: 'smptebars', codec: 'h264', freq: 261.63 },
    { name: 'clip3.mp4', filter: 'rgbtestsrc', codec: 'hevc10', freq: 293.66 },
    { name: 'clip4.mp4', filter: 'testsrc2', codec: 'h264', freq: 329.63 },
    { name: 'clip5.mp4', filter: 'smptebars', codec: 'hevc10', freq: 392.0 },
    { name: 'clip6.mp4', filter: 'rgbtestsrc', codec: 'h264', freq: 440.0 },
  ]
  const hevcArgs =
    process.platform === 'darwin'
      ? ['-c:v', 'hevc_videotoolbox', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '60M', '-tag:v', 'hvc1']
      : ['-c:v', 'hevc_nvenc', '-preset', 'p4', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '60M', '-tag:v', 'hvc1']
  const h264Args =
    process.platform === 'darwin'
      ? ['-c:v', 'h264_videotoolbox', '-pix_fmt', 'nv12', '-b:v', '60M']
      : ['-c:v', 'h264_nvenc', '-preset', 'p4', '-pix_fmt', 'nv12', '-b:v', '60M']

  for (const s of sources) {
    const out = path.join(dir, s.name)
    const vArgs = s.codec === 'hevc10' ? hevcArgs : h264Args
    execFileSync(
      FFMPEG,
      [
        '-y', '-v', 'error',
        '-f', 'lavfi', '-i', `${s.filter}=size=3840x2160:rate=60000/1001:duration=2.5`,
        '-f', 'lavfi', '-i', `sine=frequency=${s.freq}:sample_rate=48000:duration=2.5`,
        '-ac', '2', ...vArgs, '-c:a', 'aac', '-b:a', '192k', out,
      ],
      { stdio: 'inherit', env },
    )
    clips.push(out)
  }
  return clips
}

function probeClipMeta(filePath) {
  const v = JSON.parse(
    execFileSync(
      FFPROBE,
      ['-v', 'error', '-select_streams', 'v:0', '-show_entries', 'stream=width,height,nb_frames', '-of', 'json', filePath],
      { encoding: 'utf8', env: cleanToolEnv() },
    ),
  ).streams[0]
  return {
    width: v.width,
    height: v.height,
    nbFrames: Number.parseInt(v.nb_frames || '150', 10),
  }
}

function createSixClipProject(clips) {
  const metas = clips.map(probeClipMeta)
  const media = {}
  const items = []
  const clipFrames = 120
  const overlap = 20
  let cursor = 0

  for (let i = 0; i < clips.length; i++) {
    const id = `v${i + 1}`
    media[id] = clips[i]
    items.push({
      id: `c${i + 1}`,
      trackId: 't-vid',
      from: cursor,
      durationInFrames: clipFrames,
      type: 'video',
      mediaId: id,
      sourceWidth: metas[i].width,
      sourceHeight: metas[i].height,
      sourceFps: FPS,
      sourceStart: 0,
      sourceDuration: metas[i].nbFrames,
      embeddedAudioMuted: false,
      speed: 1,
      transform: {
        x: 0,
        y: 0,
        width: 3840,
        height: 2160,
        rotation: 0,
        opacity: 1,
        aspectRatioLocked: true,
      },
    })
    cursor += clipFrames - overlap
  }

  const totalFrames = cursor + overlap
  items.unshift({
    id: 'adj-grade',
    trackId: 't-fx',
    from: 0,
    durationInFrames: totalFrames,
    type: 'adjustment',
    label: 'Grade',
    effects: [
      {
        id: 'fx-wheels',
        enabled: true,
        effect: {
          type: 'gpu-effect',
          gpuEffectType: 'gpu-color-wheels',
          params: { exposure: 0.05, contrast: 1.08, saturation: 8 },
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
    ],
  })

  const transitions = []
  for (let i = 0; i < clips.length - 1; i++) {
    transitions.push({
      id: `tr-${i + 1}`,
      type: 'crossfade',
      leftClipId: `c${i + 1}`,
      rightClipId: `c${i + 2}`,
      trackId: 't-vid',
      presentation: 'fade',
      durationInFrames: overlap,
      timing: 'linear',
      alignment: 0.5,
    })
  }

  return {
    schemaVersion: '2.1',
    id: 'probe-6clip-4k',
    name: '6-Clip 4K Memory Probe',
    metadata: { width: 3840, height: 2160, fps: FPS, backgroundColor: '#000000' },
    media,
    timeline: {
      masterBusDb: 0,
      tracks: [
        { id: 't-fx', name: 'V2', kind: 'video', order: 0, visible: true, muted: false, solo: false, volume: 0, items: [] },
        { id: 't-vid', name: 'V1', kind: 'video', order: 1, visible: true, muted: false, solo: false, volume: 0, items: [] },
      ],
      items,
      transitions,
      keyframes: [],
      compositions: [],
    },
  }
}

async function runExportWorker() {
  const payloadPath = argValue('--worker-payload=')
  assert(payloadPath && fs.existsSync(payloadPath), 'Missing --worker-payload file')
  const payload = JSON.parse(fs.readFileSync(payloadPath, 'utf8'))

  if (payload.ffmpegLibDir) {
    process.env.EDITOR_FFMPEG_LIBDIR = payload.ffmpegLibDir
    if (process.platform === 'win32') {
      process.env.PATH = `${payload.ffmpegLibDir}${path.delimiter}${process.env.PATH || ''}`
    }
  }
  const require = createRequire(import.meta.url)
  const addon = require(payload.addonPath)
  const t0 = performance.now()
  const jobId = addon.startExport({
    projectJson: JSON.stringify(payload.project),
    mediaFiles: payload.project.media,
    outPath: payload.outPath,
    codec: payload.codec,
    audioCodec: 'aac',
    overwrite: true,
  })
  let progress = addon.exportProgress(jobId)
  while (progress.status === 'running') {
    await sleep(25)
    progress = addon.exportProgress(jobId)
  }
  const wallSec = (performance.now() - t0) / 1000
  if (progress.status !== 'done') {
    console.error(`Export failed (${progress.status}): ${progress.error}`)
    process.exit(1)
  }
  console.log(JSON.stringify({ wallSec, frames: progress.doneFrames }))
}

function maxFinite(arr) {
  const nums = arr.filter((v) => Number.isFinite(v))
  return nums.length ? Math.max(...nums) : null
}

function summarizeReport(platform, samples, extra = {}) {
  const toMb = (b) => (b == null ? null : Number((b / MIB).toFixed(1)))
  if (platform === 'darwin') {
    const mallocs = samples.map((s) => s.mallocBytes)
    const rss = samples.map((s) => s.rssBytes)
    const fp = samples.map((s) => s.physicalFootprintBytes)
    const fpPeak = samples.map((s) => s.physicalFootprintPeakBytes)
    return {
      platform,
      sampleCount: samples.length,
      mallocPeakBytes: maxFinite(mallocs),
      mallocPeakMb: toMb(maxFinite(mallocs)),
      physicalFootprintPeakBytes: maxFinite(fpPeak) ?? maxFinite(fp),
      physicalFootprintPeakMb: toMb(maxFinite(fpPeak) ?? maxFinite(fp)),
      rssPeakBytes: maxFinite(rss),
      rssPeakMb: toMb(maxFinite(rss)),
      ...extra,
    }
  }
  if (platform === 'win32') {
    const vram = samples.map((s) => s.vramLocalUsageBytes)
    const vramAdapter = samples.map((s) => s.vramAdapterBytes)
    const ws = samples.map((s) => s.workingSetBytes)
    const peakWs = samples.map((s) => s.peakWorkingSetBytes)
    const priv = samples.map((s) => s.privateBytes)
    return {
      platform,
      sampleCount: samples.length,
      adapter: samples.find((s) => s.adapter)?.adapter || null,
      vramBeforeBytes: samples[0]?.vramLocalUsageBytes ?? null,
      vramPeakBytes: maxFinite(vram),
      vramAfterBytes: samples[samples.length - 1]?.vramLocalUsageBytes ?? null,
      vramBeforeMb: toMb(samples[0]?.vramLocalUsageBytes ?? null),
      vramPeakMb: toMb(maxFinite(vram)),
      vramAfterMb: toMb(samples[samples.length - 1]?.vramLocalUsageBytes ?? null),
      vramAdapterBeforeMb: toMb(samples[0]?.vramAdapterBytes ?? null),
      vramAdapterPeakMb: toMb(maxFinite(vramAdapter)),
      vramAdapterAfterMb: toMb(samples[samples.length - 1]?.vramAdapterBytes ?? null),
      workingSetPeakBytes: maxFinite(peakWs) ?? maxFinite(ws),
      workingSetPeakMb: toMb(maxFinite(peakWs) ?? maxFinite(ws)),
      privatePeakBytes: maxFinite(priv),
      privatePeakMb: toMb(maxFinite(priv)),
      ...extra,
    }
  }
  return { platform, sampleCount: samples.length, ...extra }
}

async function main() {
  if (argValue('--worker-payload=')) {
    await runExportWorker()
    return
  }

  const intervalMs = parseIntArg('--interval-ms=', process.platform === 'win32' ? 500 : 1000)
  const attachPid = argValue('--pid=') ? parseIntArg('--pid=', 0) : null
  const outJsonPath = argValue('--out-json=')

  let report
  if (attachPid) {
    const durationSec = parseIntArg('--duration-sec=', 15)
    const samples = []
    const deadline = Date.now() + durationSec * 1000
    while (Date.now() < deadline) {
      const s = sampleMemory(attachPid)
      if (!s) break
      samples.push(s)
      await sleep(intervalMs)
    }
    report = summarizeReport(process.platform, samples, { pid: attachPid })
  } else {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'editor-probe-mem-'))
    const keepTmp = hasFlag('--keep-tmp')
    try {
      const { addonPath, ffmpegLibDir } = resolveAddonAndFfmpeg()
      const projectPath = argValue('--project=')
      let project
      if (projectPath) {
        project = JSON.parse(fs.readFileSync(path.resolve(projectPath), 'utf8'))
      } else {
        const mediaDir = argValue('--media-dir=')
        let clips
        if (mediaDir) {
          const dir = path.resolve(mediaDir)
          clips = fs
            .readdirSync(dir)
            .filter((f) => /\.(mp4|mov|mkv)$/i.test(f))
            .sort()
            .slice(0, 6)
            .map((f) => path.join(dir, f))
          assert(clips.length === 6, `Expected 6 clips in ${dir}, found ${clips.length}`)
        } else {
          clips = generateSixClipSuite(path.join(tmpDir, 'media'))
        }
        project = createSixClipProject(clips)
      }

      const payloadPath = path.join(tmpDir, 'payload.json')
      const outPath = path.join(tmpDir, 'export.mp4')
      const codec = argValue('--codec=') || 'hevc_main10'
      fs.writeFileSync(
        payloadPath,
        JSON.stringify({ addonPath, ffmpegLibDir, project, outPath, codec }),
      )

      const before = sampleMemory(0)
      const samples = before ? [before] : []
      const child = spawn(
        process.execPath,
        [__filename, `--worker-payload=${payloadPath}`],
        { stdio: ['ignore', 'pipe', 'pipe'] },
      )
      let stdout = ''
      let stderr = ''
      child.stdout.on('data', (d) => (stdout += d.toString()))
      child.stderr.on('data', (d) => (stderr += d.toString()))

      let exited = false
      const exitPromise = new Promise((resolve) => {
        child.on('exit', (code) => {
          exited = true
          resolve(code ?? 1)
        })
      })

      while (!exited) {
        const s = sampleMemory(child.pid)
        if (s) samples.push(s)
        await sleep(intervalMs)
      }
      const code = await exitPromise
      const after = sampleMemory(0)
      if (after) samples.push(after)

      assert.equal(code, 0, `Export worker exited with ${code}:\n${stderr}`)
      const workerInfo = JSON.parse(stdout.trim().split(/\r?\n/).pop() || '{}')
      report = summarizeReport(process.platform, samples, {
        codec,
        exportWallSec: workerInfo.wallSec ?? null,
        exportedFrames: workerInfo.frames ?? null,
      })
    } finally {
      if (!keepTmp) {
        fs.rmSync(tmpDir, { recursive: true, force: true })
      }
    }
  }

  if (outJsonPath) {
    fs.mkdirSync(path.dirname(path.resolve(outJsonPath)), { recursive: true })
    fs.writeFileSync(path.resolve(outJsonPath), `${JSON.stringify(report, null, 2)}\n`)
  }
  console.log('Memory Probe Summary:', JSON.stringify(report, null, 2))
}

main().catch((err) => {
  console.error(err?.stack || err)
  process.exit(1)
})
