#!/usr/bin/env node
/**
 * Draws every benchmark chart and fills every benchmark table from docs/bench-data/.
 *
 * A data file is the --out-json report of scripts/bench-competitors.mjs or scripts/bench-showcase.mjs, named
 * <suite>-<machine id>.json (competitors-macos-m4.json, showcase-windows-rtx5070ti.json). A machine shows up in
 * every chart and table as soon as its file is there.
 *
 *   node scripts/generate-charts.mjs              write docs/media/chart-*.svg and the marked regions of the docs
 *   node scripts/generate-charts.mjs --check      fail if anything on disk differs from what the data gives
 *   node scripts/generate-charts.mjs --summary    print the figures as JSON, for a website to import
 *   node scripts/generate-charts.mjs --import=report.json --machine=windows-rtx5070ti
 *
 * --data-dir (repeatable), --out-dir and --docs-dir point it elsewhere, to look at a layout with test data.
 *
 * A report is public once it is committed, so none may hold a path of the machine it ran on or the name of a media
 * file. --import takes them out, and every other mode stops when a data file still has one.
 */
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const TIMELINE_FPS = 60000 / 1001

const MACHINES = {
  'macos-m4': { label: 'Apple M4', gpu: 'Apple M4 integrated GPU' },
  'windows-rtx5070ti': { label: 'RTX 5070 Ti', gpu: 'NVIDIA GeForce RTX 5070 Ti' },
}

const PRODUCTS = {
  'video-editor': { name: 'video-editor', role: 'ours' },
  filmcraft: { name: 'FilmCraft', role: 'competitor' },
  effectcraft: { name: 'EffectCraft', role: 'competitor' },
  ffmpeg: { name: 'ffmpeg', role: 'reference' },
}

const CONTENDER_MODES = {
  'video-editor-hevc10': 'HEVC Main 10',
  'filmcraft-hevc-auto': 'HEVC hardware',
  'filmcraft-h264-10bit': 'H.264 High 10',
  'video-editor-prores-hq': 'ProRes 422 HQ',
  'filmcraft-prores-hq': 'ProRes 422 HQ',
  'effectcraft-prores-hq': 'ProRes 422 HQ',
  'video-editor-h264': 'H.264 High',
  'filmcraft-h264-hw': 'H.264 hardware',
  'effectcraft-h264': 'H.264 software',
  'effectcraft-hevc10-probe': 'HEVC Main 10 software',
  'ffmpeg-vt-hevc10': 'hevc_videotoolbox, 10-bit',
  'ffmpeg-vt-prores-hq': 'prores_videotoolbox, HQ',
  'ffmpeg-vt-h264': 'h264_videotoolbox',
  'ffmpeg-nvenc-hevc10': 'hevc_nvenc, 10-bit',
  'ffmpeg-prores-ks-hq': 'prores_ks on the CPU, HQ',
  'ffmpeg-nvenc-h264': 'h264_nvenc',
}

const WORKLOADS = {
  'mixed-4k10-delivery': {
    name: '10-bit delivery file',
    short: '10-bit HEVC',
    detail: 'HEVC or H.264, AAC audio',
    wantsTenBit: true,
  },
  'mixed-4k10-prores': {
    name: '10-bit master',
    short: 'ProRes 422 HQ',
    detail: 'ProRes 422 HQ, PCM audio',
    wantsTenBit: true,
  },
  'mixed-4k8-h264': {
    name: '8-bit delivery file',
    short: '8-bit H.264',
    detail: 'H.264 High, AAC audio',
    wantsTenBit: false,
  },
  'ceiling-hw-reference': {
    name: 'ffmpeg alone',
    detail: 'ffmpeg on the first clip, no grade, no overlays',
    wantsTenBit: false,
    reference: true,
  },
}

const SHOWCASE = {
  'core-4k10': {
    name: 'video-editor',
    detail: 'colour wheels, vignette, AAC audio',
    job: '4K 10-bit graded export',
  },
  'flow-rsmb-1080p': {
    name: 'Optical-flow speed ramp with 180° motion blur',
    detail: '1080x1920 at 59.94 fps, 10-bit HEVC, graded',
    job: 'Optical-flow speed ramp with 180° motion blur',
  },
  'stabilized-flow-1080p': {
    name: 'Gyro stabilization, optical-flow speed ramp and 180° motion blur',
    detail: '1080x1920 at 59.94 fps, 10-bit HEVC, graded, one pass',
    job: 'Gyro stabilization, optical-flow speed ramp and 180° motion blur',
  },
}

/**
 * The exports a chart of memory or CPU time can show, the preferred one first: ProRes, which all three editors
 * write in the same codec, then the two delivery files. The chart takes the first one that video-editor ran on
 * every machine (it writes ProRes on macOS only).
 */
const RESOURCE_ORDER = ['mixed-4k10-prores', 'mixed-4k8-h264', 'mixed-4k10-delivery']

/** How a timeline run was measured, by the system it ran on, for a report that does not say so itself. */
const MEASURED_WITH = {
  darwin: {
    wrapper: '/usr/bin/time -l',
    cpu: 'user and system time of the editor process and the children it waited for',
    memory: 'maximum resident set size (ru_maxrss)',
  },
}

/** What a machine's peak memory figure counts, in the few words a chart has room for. */
const MEMORY_KINDS = {
  resident: 'the resident memory of the largest process',
  committed: 'the memory committed by the whole process tree',
}

/** The one word that follows a memory figure in a table that holds machines which count memory differently. */
const MEMORY_WORDS = { resident: 'resident', committed: 'committed' }

// ---------------------------------------------------------------------------------------------------------------
// Data: files -> one model
// ---------------------------------------------------------------------------------------------------------------

function loadFiles(dirs) {
  const found = new Map()
  for (const dir of dirs) {
    for (const name of fs.readdirSync(dir).sort()) {
      const match = /^(competitors|showcase)-([a-z0-9-]+)\.json$/.exec(name)
      if (!match) continue
      const report = JSON.parse(fs.readFileSync(path.join(dir, name), 'utf8'))
      found.set(name, { name, suite: match[1], machineId: match[2], report })
    }
  }
  return [...found.values()]
}

/** What marks a string as a path of the machine a report ran on. A system tool such as /usr/bin/time is not one. */
const LOCAL_PATH_SIGNS = [
  /(^|[^A-Za-z])[A-Za-z]:[\\/]/, // a drive letter: C:\ or C:/
  /\\\\[^\\\s]+\\/, // a network share: \\server\share
  /(^|[\s"'=(,;])~[\\/]/, // the home folder: ~/
  /(^|[\s"'=(,;])\/(Users|home|Volumes|mnt|media|root|private|tmp|var\/folders)\//, // a user or volume folder
  /(^|[\\/])Users[\\/][^\\/\s]/, // a user folder, wherever the string starts
  /%(USERPROFILE|HOMEPATH|APPDATA|LOCALAPPDATA|TEMP)%|\$HOME\b/i, // the home folder by its variable
]

const MEDIA_FILE =
  /[^\s\\/"'()]+\.(mp4|mov|m4v|mkv|mxf|avi|webm|mts|m2ts|lrf|insv|braw|r3d|wav|mp3|m4a|flac|aiff?|png|jpe?g|tiff?|exr|dng)(?![A-Za-z0-9])/i

/** Every string of a report that holds a local path or the name of a media file, with where it sits. */
function privateStrings(value, where = '') {
  if (typeof value === 'string') {
    const local = LOCAL_PATH_SIGNS.some((sign) => sign.test(value))
    if (!local && !MEDIA_FILE.test(value)) return []
    return [{ where, what: local ? 'a local path' : 'the name of a media file' }]
  }
  if (Array.isArray(value)) return value.flatMap((item, i) => privateStrings(item, `${where}[${i}]`))
  if (value && typeof value === 'object') {
    return Object.entries(value).flatMap(([key, item]) => privateStrings(item, where ? `${where}.${key}` : key))
  }
  return []
}

/**
 * A report without the paths of the machine it ran on. The two fields that older bench scripts wrote as paths become
 * what the scripts write now: `addon`, a file name, and `media`, "synthetic" or "own footage". Any other string that
 * is one path or one file name keeps its file name, or becomes null when that names a media file. A path inside a
 * sentence stays, and the import then stops on it.
 */
function withoutLocalPaths(value) {
  if (Array.isArray(value)) return value.map(withoutLocalPaths)
  if (!value || typeof value !== 'object') return value
  const fileName = (text) => text.split(/[\\/]/).filter(Boolean).at(-1) ?? ''
  const onePath = (text) => /^([A-Za-z]:[\\/]|\\\\|\/|~[\\/])/.test(text) || !/\s/.test(text)
  const out = {}
  for (const [key, item] of Object.entries(value)) {
    if (key === 'addonPath') {
      out.addon = typeof item === 'string' ? fileName(item) : item
    } else if (key === 'mediaDir') {
      out.media = item == null || item === 'synthetic' ? item : 'own footage'
    } else if (typeof item === 'string' && privateStrings(item).length > 0 && onePath(item)) {
      out[key] = MEDIA_FILE.test(fileName(item)) ? null : fileName(item)
    } else {
      out[key] = withoutLocalPaths(item)
    }
  }
  return out
}

function machineRank(id) {
  const known = Object.keys(MACHINES).indexOf(id)
  return known === -1 ? Object.keys(MACHINES).length : known
}

function osName(platform, release) {
  if (platform === 'darwin') return `macOS (darwin ${release})`
  if (platform === 'win32') {
    const build = Number(String(release).split('.')[2])
    return `Windows ${build >= 22000 ? 11 : 10} (build ${build})`
  }
  return [platform, release].filter(Boolean).join(' ')
}

function describeMachine(id, files) {
  const bySuite = (suite) => files.find((f) => f.suite === suite)?.report.machine ?? {}
  const raw = { ...bySuite('showcase'), ...bySuite('competitors') }
  const [platform, release] = raw.release
    ? [raw.platform, raw.release]
    : String(raw.platform ?? '').split(' ')
  const cpu = String(raw.cpuModel ?? raw.cpu ?? 'unknown CPU')
  return {
    id,
    label: MACHINES[id]?.label ?? raw.label ?? id,
    os: raw.os ?? osName(platform, release),
    cpu: cpu.replace(/\s+/g, ' ').trim().replace(/ \d+-Core Processor$/, ''),
    threads: raw.cpus ?? raw.cores ?? null,
    gpu: raw.gpu ?? MACHINES[id]?.gpu ?? null,
    ramGb: Math.round(raw.ramGb),
    transcribed: files.some((f) => f.report.source?.kind === 'transcribed'),
    layoutTest: files.some((f) => f.report.source?.kind === 'layout-test'),
  }
}

function stat(summary, divisor = 1) {
  if (!summary || !Number.isFinite(summary.median)) return null
  const scaled = (value) => (value == null ? null : value / divisor)
  return {
    median: summary.median / divisor,
    min: scaled(summary.min),
    max: scaled(summary.max),
    runs: summary.runs ?? null,
  }
}

function bitDepth(pixFmt) {
  if (!pixFmt) return null
  return /p1[0246](le|be)?$/.test(pixFmt) || /^p[024]1[026]/.test(pixFmt) ? 10 : 8
}

function shortVersion(text) {
  const match = /(\d+)\.(\d+)/.exec(text ?? '')
  return match ? `${match[1]}.${match[2]}` : null
}

/** Whose row this is and what it exports, from its id and its label in the report. */
function contenderIdentity(id, label, versions) {
  const productId = Object.keys(PRODUCTS).find((key) => id.startsWith(key))
  const product = PRODUCTS[productId]
  const parsed = /^(.*?)\s*\((.*)\)\s*$/.exec(label ?? '')
  return {
    id,
    product: productId ?? null,
    role: product?.role ?? 'competitor',
    name: product?.name ?? parsed?.[1] ?? id,
    version: shortVersion(versions?.[productId]),
    mode: CONTENDER_MODES[id] ?? parsed?.[2] ?? '',
  }
}

function contenderRow(result, versions, wantsTenBit) {
  const output = result.verifiedOutput ?? {}
  const bits = bitDepth(output.pixFmt)
  const summary = result.summary ?? {}
  return {
    ...contenderIdentity(result.id, result.label, versions),
    codec: output.codec ?? null,
    profile: output.profile ?? null,
    pixFmt: output.pixFmt ?? null,
    bits,
    wrote8Bit: wantsTenBit && bits === 8,
    bitRateMbps: output.bitRateMbps ?? null,
    wallSec: stat(summary.wallSec),
    fps: stat(summary.fps),
    peakRssMb: stat(summary.peakRssMb),
    totalCpuSec: stat(summary.totalCpuSec),
  }
}

/** How our export compares with each rival that wrote the same kind of file, the closest rival first. */
function compare(rows, metric) {
  const ours = rows.find((row) => row.role === 'ours' && row[metric])
  if (!ours) return []
  const rivals = rows.filter((row) => row.role === 'competitor' && row[metric] && !row.wrote8Bit)
  const twice = (row) => rows.filter((other) => other.name === row.name).length > 1
  return rivals
    .map((row) => ({
      id: row.id,
      name: twice(row) ? `${row.name} (${row.mode})` : row.name,
      ratio: row[metric].median / ours[metric].median,
    }))
    .sort((a, b) => a.ratio - b.ratio)
}

/**
 * How busy the machine was around a suite, in the measure its system has: load averages on macOS and Linux, and
 * the busy share of the CPU on Windows, where the load average always reads 0.
 */
function loadOf(avgBefore, avgAfter, machine) {
  if (avgBefore?.some((value) => value > 0)) return { kind: 'average', before: avgBefore, after: avgAfter ?? null }
  const before = machine?.loadBefore?.cpuBusyPct
  if (before == null) return null
  return { kind: 'busy', before, after: machine.loadAfter?.cpuBusyPct ?? null }
}

function decoderOf(title) {
  if (!title) return null
  return /\b(D3D11VA|DXVA2|VideoToolbox|NVDEC|CUDA|QSV|VAAPI|Vulkan) decode/i.exec(title)?.[1] ?? 'CPU'
}

const decodedWords = (decoder) => (decoder === 'CPU' ? 'on the CPU' : `with ${decoder}`)

function normalizeCompetitors(report) {
  const versions = report.versions ?? {}
  const workloads = (report.workloads ?? []).map((workload) => {
    const known = WORKLOADS[workload.id]
    const wantsTenBit = known?.wantsTenBit ?? /10/.test(workload.id)
    const rows = (workload.results ?? []).map((r) => contenderRow(r, versions, wantsTenBit))
    const reference = known?.reference ?? /ceiling|reference/.test(workload.id)
    return {
      id: workload.id,
      name: known?.name ?? workload.title ?? workload.id,
      detail: known?.detail ?? '',
      wantsTenBit,
      reference,
      decoder: reference ? decoderOf(workload.title) : null,
      frames: workload.frames,
      seconds: workload.frames / TIMELINE_FPS,
      rows,
      notMeasured: (workload.notMeasured ?? []).map((entry) => ({
        ...contenderIdentity(entry.id, entry.label, versions),
        reason: entry.reason ?? '',
      })),
      versus: {
        wallSec: compare(rows, 'wallSec'),
        peakRssMb: compare(rows, 'peakRssMb'),
        totalCpuSec: compare(rows, 'totalCpuSec'),
      },
    }
  })
  const probes = (report.probes ?? []).map((probe) => ({
    ...contenderRow(probe, versions, false),
    workload: probe.workload,
    frames: probe.frames,
    seconds: probe.clipSeconds,
  }))
  const platform = String(report.machine?.platform ?? '').split(' ')[0]
  const measure = report.measurement ?? MEASURED_WITH[platform] ?? null
  return {
    runs: report.config?.runs ?? null,
    warmup: report.config?.warmup ?? null,
    measure,
    memoryKind: measure ? (/commit/i.test(measure.memory) ? 'committed' : 'resident') : null,
    versions: {
      filmcraft: shortVersion(versions.filmcraft),
      effectcraft: shortVersion(versions.effectcraft),
    },
    media: report.config?.media ?? null,
    load: loadOf(report.machine?.loadAvgBefore, report.machine?.loadAvgAfter, report.machine),
    idleGate: report.idleGate ?? null,
    workloads,
    probes,
  }
}

/** A row of the one-clip suite: `ours` is true for the report's results, false for its ffmpeg baselines. */
function showcaseRow(entry, ours) {
  const known = SHOWCASE[entry.id]
  const hardware = /videotoolbox|nvenc|amf|qsv|_mf|mediafoundation|vaapi/.test(entry.id)
  const role = ours ? 'ours' : hardware ? 'hardware' : /libx26|cpu/.test(entry.id) ? 'cpu' : 'reference'
  const encoder = /^ffmpeg-(.*?)-4k10$/.exec(entry.id)?.[1]?.replace(/^(hevc|h264)-/, '$1_').replaceAll('-', ' ')
  const fallback = { hardware: 'ffmpeg alone, hardware encoder', cpu: 'ffmpeg alone, CPU encoder' }[role]
  return {
    id: entry.id,
    role,
    name: known?.name ?? fallback ?? entry.title ?? entry.id,
    job: known?.job ?? fallback ?? entry.title ?? entry.id,
    detail: known?.detail ?? (encoder ? `${encoder}, no grading` : ''),
    decoder: ours ? null : decoderOf(entry.title),
    frames: entry.frames,
    seconds: entry.clipSeconds ?? entry.frames / TIMELINE_FPS,
    fps: stat(entry.fps),
    wallSec: stat(entry.wallMs, 1000),
    realtime: entry.realtimeRatio ?? null,
    sizeMb: entry.sizeMb ?? null,
    errors: entry.errors ?? null,
  }
}

function normalizeShowcase(report) {
  const results = (report.results ?? []).map((entry) => showcaseRow(entry, true))
  const baselines = (report.baselines ?? []).map((entry) => showcaseRow(entry, false))
  const core = results.find((row) => row.id === 'core-4k10')
  const hardware = baselines.find((row) => row.role === 'hardware')
  const cpu = baselines.find((row) => row.role === 'cpu')
  const share = (a, b) => (a?.fps && b?.fps ? a.fps.median / b.fps.median : null)
  return {
    input: report.machine?.input ?? null,
    load: loadOf(report.machine?.loadAvg1_5_15, null, report.machine),
    idleGate: report.idleGate ?? null,
    results,
    baselines,
    notMeasured: (report.notMeasured ?? []).map((entry) => {
      const { id, role, name, detail } = showcaseRow(entry, false)
      return { id, role, name, detail, reason: entry.reason ?? '' }
    }),
    ofHardware: share(core, hardware),
    timesCpu: share(core, cpu),
  }
}

function buildModel(files) {
  const ids = [...new Set(files.map((f) => f.machineId))].sort(
    (a, b) => machineRank(a) - machineRank(b) || a.localeCompare(b),
  )
  const machines = ids.map((id) => describeMachine(id, files.filter((f) => f.machineId === id)))
  const model = {
    files: files.map((f) => f.name).sort(),
    layoutTest: machines.some((machine) => machine.layoutTest),
    machines,
    competitors: {},
    showcase: {},
  }
  for (const file of files) {
    if (file.suite === 'competitors') model.competitors[file.machineId] = normalizeCompetitors(file.report)
    else model.showcase[file.machineId] = normalizeShowcase(file.report)
  }
  model.resource = {
    peakRssMb: resourceWorkload(model, 'peakRssMb'),
    totalCpuSec: resourceWorkload(model, 'totalCpuSec'),
  }
  return model
}

// ---------------------------------------------------------------------------------------------------------------
// Words and numbers
// ---------------------------------------------------------------------------------------------------------------

/**
 * A number with a fixed count of decimals, a tie rounded up on the decimal the report stores: 10.35 reads 10.4.
 * `toFixed` alone prints 10.3, because the nearest double to 10.35 is just under it, and a page that formats the
 * same report with Intl.NumberFormat prints 10.4.
 */
function fixed(value, places) {
  const shifted = Number(`${value}e${places}`)
  return Number.isFinite(shifted) ? (Math.round(shifted) / 10 ** places).toFixed(places) : value.toFixed(places)
}
const f1 = (value) => fixed(value, 1)
const f2 = (value) => fixed(value, 2)
const whole = (value) => Math.round(value).toLocaleString('en-US')
const times = (ratio) => `${ratio >= 10 ? Math.round(ratio) : f1(ratio)}x`
const percent = (share) => `${Math.round(share * 100)}%`
const sentence = (text) => `${text.charAt(0).toUpperCase()}${text.slice(1)}.`
const midSentence = (text) => (/^[A-Z]{2}/.test(text) ? text : `${text.charAt(0).toLowerCase()}${text.slice(1)}`)
const listed = (items) => (items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`)

const METRICS = {
  wallSec: {
    file: 'speed',
    unit: 's',
    hint: 'Bars show seconds to finish, so shorter is faster',
    value: (v) => `${f1(v)} s`,
    ahead: 'faster than',
    behind: 'slower than',
    aheadShort: 'faster than',
    behindShort: 'slower than',
  },
  peakRssMb: {
    file: 'ram',
    unit: 'MB',
    hint: 'Bars show megabytes at the highest point, so shorter is lighter',
    value: (v) => `${whole(v)} MB`,
    ahead: 'less memory than',
    behind: 'more memory than',
    aheadShort: 'less than',
    behindShort: 'more than',
  },
  totalCpuSec: {
    file: 'cpu',
    unit: 's',
    hint: 'Bars show seconds of processor work on all cores together, so shorter is lighter',
    value: (v) => `${f1(v)} s`,
    ahead: 'less CPU time than',
    behind: 'more CPU time than',
    aheadShort: 'less than',
    behindShort: 'more than',
  },
}

/** "3.2x faster than FilmCraft": within 5% either way counts as level. */
function versusWords(versus, metric, short = false) {
  const words = METRICS[metric]
  return versus.map(({ name, ratio }) => {
    if (ratio >= 1.05) return `${times(ratio)} ${short ? words.aheadShort : words.ahead} ${name}`
    if (ratio <= 0.95) return `${times(1 / ratio)} ${short ? words.behindShort : words.behind} ${name}`
    return `level with ${name}`
  })
}

/** Rivals that finished sooner only because the file they wrote is 8-bit where 10-bit was asked for. */
function eightBitShortcuts(workload) {
  const ours = workload.rows.find((row) => row.role === 'ours' && row.wallSec)
  if (!ours) return []
  return workload.rows.filter((row) => row.wrote8Bit && row.wallSec && row.wallSec.median < ours.wallSec.median)
}

const contenderName = (row) => (row.version ? `${row.name} ${row.version}` : row.name)
const modeOf = (row) => (row.wrote8Bit ? `${row.mode}, wrote 8-bit` : row.mode)
const range = (s, format) => (s.min == null || s.max == null ? '' : `${format(s.min)} to ${format(s.max)}`)

function machinesWith(model, suite) {
  return model.machines.filter((machine) => model[suite][machine.id])
}

function timelineWorkloadIds(model, wanted = () => true) {
  const ids = []
  for (const machine of machinesWith(model, 'competitors')) {
    for (const workload of model.competitors[machine.id].workloads) {
      if (wanted(workload) && !ids.includes(workload.id)) ids.push(workload.id)
    }
  }
  return ids
}

const workloadOf = (model, machine, id) => model.competitors[machine.id]?.workloads.find((w) => w.id === id)

function oursIn(model, machine, id, metric) {
  return workloadOf(model, machine, id)?.rows.find((row) => row.role === 'ours' && row[metric]) ?? null
}

/** The export a chart of memory or CPU time shows: see RESOURCE_ORDER. */
function resourceWorkload(model, metric) {
  const machines = machinesWith(model, 'competitors')
  const ran = (machine, id) => Boolean(oursIn(model, machine, id, metric))
  return (
    RESOURCE_ORDER.find((id) => machines.length > 0 && machines.every((m) => ran(m, id))) ??
    RESOURCE_ORDER.find((id) => machines.some((m) => ran(m, id))) ??
    null
  )
}

const modeNote = (row) => (row.mode ? `${contenderName(row)} (${row.mode})` : contenderName(row))

/** True when the machines of the timeline suite count peak memory in different ways. */
function memoryKindsDiffer(model) {
  return new Set(machinesWith(model, 'competitors').map((m) => model.competitors[m.id].memoryKind)).size > 1
}

/**
 * A peak memory figure of one machine. When the machines on the page count memory in different ways, the figure
 * carries the way it was counted ("4,710 MB committed"), so no table shows two kinds as if they were one.
 */
function memoryFigure(model, machine, megabytes) {
  const word = MEMORY_WORDS[model.competitors[machine.id]?.memoryKind]
  const figure = `${whole(megabytes)} MB`
  return memoryKindsDiffer(model) && word ? `${figure} ${word}` : figure
}

/** The warning that goes with every table that holds memory figures of machines which count memory differently. */
function memoryWarning(model) {
  if (!memoryKindsDiffer(model)) return null
  const counts = machinesWith(model, 'competitors').map((machine) => {
    const kind = MEMORY_KINDS[model.competitors[machine.id].memoryKind]
    return `${machine.label} counts ${kind ?? 'memory in a way its report does not name'}`
  })
  return `**Peak memory is not counted the same way on these machines.** ${sentence(listed(counts))} Compare the memory of two editors on one machine, never the memory of one editor on two machines.`
}

/** Why our own export has no figure in a workload, in the report's words without their quoted source. */
function oursNotMeasured(workload) {
  const entry = workload?.notMeasured.find((e) => e.role === 'ours')
  return entry ? entry.reason.replace(/\s*\(.*\)\s*$/, '') : null
}

// ---------------------------------------------------------------------------------------------------------------
// SVG
// ---------------------------------------------------------------------------------------------------------------

const THEMES = {
  dark: {
    surface: '#0d1117',
    border: '#30363d',
    text: '#f0f6fc',
    muted: '#9198a1',
    grid: '#262c36',
    axis: '#3d444d',
    ours: '#d28e05',
    hardware: '#338ced',
    rest: '#6e7681',
    warn: '#f85149',
  },
  light: {
    surface: '#ffffff',
    border: '#d1d9e0',
    text: '#1f2328',
    muted: '#59636e',
    grid: '#e6eaef',
    axis: '#c8d1da',
    ours: '#d97706',
    hardware: '#0969da',
    rest: '#818b98',
    warn: '#cf222e',
  },
}

const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif"
const CANVAS = { width: 640, pad: 26, gap: 22 }
const TYPE = { title: 24, lead: 16, head: 18, label: 16.5, value: 16.5, note: 14.5, tick: 13, figure: 46 }
const BAR = { height: 18, after: 13 }

function esc(text) {
  return String(text)
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
}

const round = (value) => Math.round(value * 10) / 10

function glyphWidth(ch) {
  if (ch === ' ') return 0.27
  if ("iljI.,:;'|!".includes(ch)) return 0.27
  if ('ftr()[]-·/°'.includes(ch)) return 0.36
  if ('mwMW@%'.includes(ch)) return 0.86
  if (ch >= 'A' && ch <= 'Z') return 0.65
  if (ch >= '0' && ch <= '9') return 0.56
  return 0.54
}

function textWidth(text, size, weight = 400) {
  let units = 0
  for (const ch of String(text)) units += glyphWidth(ch)
  return units * size * (weight >= 600 ? 1.05 : 1)
}

function wrap(text, size, weight, maxWidth) {
  const lines = []
  let line = ''
  for (const word of String(text).split(' ')) {
    const next = line ? `${line} ${word}` : word
    if (line && textWidth(next, size, weight) > maxWidth) {
      lines.push(line)
      line = word
    } else {
      line = next
    }
  }
  if (line) lines.push(line)
  return lines
}

/** A column of drawing that grows downward: every helper draws at `y` and moves it. */
class Column {
  constructor(theme, x, width, y = 0) {
    this.t = theme
    this.x = x
    this.width = width
    this.y = y
    this.parts = []
  }

  /** `halo` paints a surface-coloured edge under the glyphs, so a gridline never runs through a number. */
  text(text, { size, weight = 400, fill = this.t.text, x = this.x, y = this.y, anchor = 'start', halo = false }) {
    const edge = halo ? ` stroke="${this.t.surface}" stroke-width="5" stroke-linejoin="round" paint-order="stroke"` : ''
    this.parts.push(
      `<text x="${round(x)}" y="${round(y)}" fill="${fill}"${edge} font-family="${FONT}" font-size="${size}" font-weight="${weight}" text-anchor="${anchor}">${esc(text)}</text>`,
    )
  }

  paragraph(text, { size, weight = 400, fill = this.t.text, leading = 1.32 }) {
    for (const line of wrap(text, size, weight, this.width)) {
      this.y += size * leading
      this.text(line, { size, weight, fill, y: this.y - size * 0.3 })
    }
  }

  /** One line made of spans with their own weight and colour. */
  spans(spans, size) {
    this.y += size * 1.3
    const inner = spans
      .map((s) => `<tspan fill="${s.fill ?? this.t.text}" font-weight="${s.weight ?? 400}">${esc(s.text)}</tspan>`)
      .join('')
    this.parts.push(
      `<text x="${round(this.x)}" y="${round(this.y - size * 0.3)}" font-family="${FONT}" font-size="${size}" xml:space="preserve">${inner}</text>`,
    )
  }

  rule(colour = this.t.border) {
    this.parts.push(
      `<line x1="${round(this.x)}" y1="${round(this.y)}" x2="${round(this.x + this.width)}" y2="${round(this.y)}" stroke="${colour}" stroke-width="1"/>`,
    )
  }

  /** A bar growing right from x: square at the baseline, 4 px round at the data end. */
  bar(width, fill, opacity = 1) {
    const w = Math.max(width, 2)
    const r = Math.min(4, w / 2)
    const h = BAR.height
    this.parts.push(
      `<path d="M${round(this.x)} ${round(this.y)}h${round(w - r)}a${r} ${r} 0 0 1 ${r} ${r}v${round(h - 2 * r)}a${r} ${r} 0 0 1 -${r} ${r}h-${round(w - r)}z" fill="${fill}"${opacity < 1 ? ` fill-opacity="${opacity}"` : ''}/>`,
    )
    return w
  }

  space(amount) {
    this.y += amount
  }
}

function panelsOf(col, count) {
  const width = (col.width - CANVAS.gap * (count - 1)) / count
  return Array.from({ length: count }, (_, i) => new Column(col.t, col.x + i * (width + CANVAS.gap), width, col.y))
}

function joinPanels(col, panels) {
  for (const panel of panels) col.parts.push(...panel.parts)
  col.y = Math.max(...panels.map((panel) => panel.y))
}

function niceScale(max) {
  const rough = max / 5
  const power = 10 ** Math.floor(Math.log10(rough))
  const step = [1, 2, 2.5, 5, 10].map((m) => m * power).find((s) => s >= rough)
  const ticks = []
  for (let v = 0; v < max + step * 0.999; v += step) ticks.push(Math.round(v * 1000) / 1000)
  return { max: ticks.at(-1), ticks }
}

/** One horizontal scale for a whole chart: every panel and section uses it, so bar lengths compare anywhere. */
function sharedAxis(values, format, unit) {
  const scale = niceScale(Math.max(...values))
  const reserve = Math.max(...values.map((v) => textWidth(format(v), TYPE.value, 700))) + 14
  return { ...scale, reserve, format, unit }
}

/** The label of a bar: name and mode on one line when they fit, on two when they do not. */
function barLabel(col, name, mode, strong) {
  const weight = strong ? 700 : 600
  if (!mode || textWidth(`${name} · ${mode}`, TYPE.label, weight) <= col.width) {
    col.spans(
      [{ text: name, weight }, ...(mode ? [{ text: ` · ${mode}`, fill: col.t.muted }] : [])],
      TYPE.label,
    )
    return
  }
  col.paragraph(name, { size: TYPE.label, weight })
  col.paragraph(mode, { size: TYPE.note, fill: col.t.muted })
}

function barRow(col, axis, { name, mode, strong, value, fill, faded }) {
  barLabel(col, name, mode, strong)
  col.space(5)
  const room = col.width - axis.reserve
  for (const tick of axis.ticks) {
    const x = round(col.x + (tick / axis.max) * room)
    col.parts.push(
      `<line x1="${x}" y1="${round(col.y - 3)}" x2="${x}" y2="${round(col.y + BAR.height + 3)}" stroke="${tick === 0 ? col.t.axis : col.t.grid}" stroke-width="1"/>`,
    )
  }
  if (value == null) {
    col.text('not measured', { size: TYPE.note, fill: col.t.muted, x: col.x + 4, y: col.y + BAR.height - 4, halo: true })
  } else {
    const width = col.bar((value / axis.max) * room, fill, faded ? 0.4 : 1)
    col.text(axis.format(value), {
      size: TYPE.value,
      weight: 700,
      x: col.x + width + 8,
      y: col.y + BAR.height - 4,
      halo: true,
    })
  }
  col.space(BAR.height + BAR.after)
}

function axisLabels(col, axis) {
  const room = col.width - axis.reserve
  const spacing = room / (axis.ticks.length - 1)
  const widths = axis.ticks.map((tick) => textWidth(tick === 0 ? `0 ${axis.unit}` : whole(tick), TYPE.tick))
  const crowded = widths.some((width, i) => i > 0 && (i === 1 ? widths[0] + width / 2 : width) + 10 > spacing)
  const every = crowded ? 2 : 1
  axis.ticks.forEach((tick, i) => {
    if (i % every !== 0) return
    col.text(tick === 0 ? `0 ${axis.unit}` : whole(tick), {
      size: TYPE.tick,
      fill: col.t.muted,
      x: col.x + (tick / axis.max) * room,
      y: col.y + 6,
      anchor: tick === 0 ? 'start' : 'middle',
    })
  })
  col.space(22)
}

function chartHead(col, model, title, about, lead) {
  col.space(CANVAS.pad - 6)
  col.paragraph(title, { size: TYPE.title, weight: 700, leading: 1.25 })
  col.space(4)
  col.paragraph(about, { size: TYPE.lead })
  col.space(2)
  col.paragraph(lead, { size: TYPE.lead, fill: col.t.muted })
  for (const machine of model.machines.filter((m) => m.layoutTest)) {
    col.space(10)
    col.parts.push(
      `<rect x="${col.x}" y="${round(col.y)}" width="${col.width}" height="30" rx="6" fill="none" stroke="${col.t.warn}"/>`,
    )
    col.text(`LAYOUT TEST: the ${machine.id} numbers are invented`, {
      size: TYPE.note,
      weight: 700,
      fill: col.t.warn,
      x: col.x + 10,
      y: col.y + 20,
    })
    col.space(30)
  }
}

/** With one machine its name goes in the lead; with several, each gets a headed column. */
function machineHeads(col, machines, extra = null) {
  if (machines.length < 2) return
  col.space(18)
  const heads = panelsOf(col, machines.length)
  heads.forEach((head, i) => {
    head.paragraph(machines[i].label, { size: TYPE.head, weight: 700 })
    head.paragraph(machineLine(machines[i]), { size: TYPE.note, fill: col.t.muted })
    if (extra) head.paragraph(extra(machines[i]), { size: TYPE.note, fill: col.t.muted })
  })
  joinPanels(col, heads)
}

const osShort = (machine) => machine.os.replace(/\s*\(.*\)$/, '')
const machineLine = (machine) =>
  [machine.cpu === machine.label ? null : machine.cpu, `${machine.ramGb} GB`, osShort(machine)]
    .filter(Boolean)
    .join(', ')

/** The muted line under a chart's title: where it ran (when one machine), how to read it, how often it ran. */
function leadFor(machines, facts, oneScale = true) {
  const where = machines.length === 1 ? [`${machines[0].label}, ${machines[0].ramGb} GB`] : []
  const scale = machines.length > 1 && oneScale ? ['All machines on one scale'] : []
  return `${[...where, ...facts, ...scale].join('. ')}.`
}

function medianOf(counts) {
  const runs = [...new Set(counts.filter((count) => count != null))]
  return runs.length === 1 ? `Median of ${runs[0]} runs` : 'Median of several runs'
}

function sectionHead(col, name, detail) {
  col.space(20)
  col.rule()
  col.space(8)
  if (textWidth(`${name}  ${detail}`, TYPE.head, 700) <= col.width) {
    col.spans([{ text: name, weight: 700 }, { text: `  ${detail}`, fill: col.t.muted }], TYPE.head)
  } else {
    col.paragraph(name, { size: TYPE.head, weight: 700 })
    col.paragraph(detail, { size: TYPE.note, fill: col.t.muted })
  }
  col.space(8)
}

function chartFoot(col, text) {
  col.space(18)
  col.rule()
  col.space(6)
  col.paragraph(text, { size: TYPE.note, fill: col.t.muted })
  col.space(CANVAS.pad - 8)
}

function svg(theme, name, title, description, col) {
  const id = `${name}-${theme}`
  const height = Math.ceil(col.y)
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${CANVAS.width}" height="${height}" viewBox="0 0 ${CANVAS.width} ${height}" role="img" aria-labelledby="${id}-title ${id}-desc">
<title id="${id}-title">${esc(title)}</title>
<desc id="${id}-desc">${esc(description)}</desc>
<rect x="0.5" y="0.5" width="${CANVAS.width - 1}" height="${height - 1}" rx="12" fill="${col.t.surface}" stroke="${col.t.border}"/>
${col.parts.join('\n')}
</svg>
`
}

const FIND_MORE = 'The method and every number are in docs/BENCHMARKS.md.'

/** What the timeline suite edits. It mirrors the timeline that scripts/bench-competitors.mjs builds. */
const TIMELINE_CONTENTS =
  'three clips in three codecs with two cross-dissolves, a logo, a title, a colour grade and an audio mix'

const COMPETITOR_CHARTS = {
  wallSec: {
    title: (seconds) => `Exporting a ${seconds}-second 4K timeline`,
    about: () => `${sentence(TIMELINE_CONTENTS).slice(0, -1)}, at 59.94 fps.`,
    resource: false,
  },
  peakRssMb: {
    title: (seconds, only) => (only ? `Peak memory while exporting ${WORKLOADS[only].short}` : 'Peak memory during each export'),
    about: (seconds) => `A ${seconds}-second 4K timeline of ${TIMELINE_CONTENTS}.`,
    resource: true,
  },
  totalCpuSec: {
    title: (seconds, only) => (only ? `CPU time spent exporting ${WORKLOADS[only].short}` : 'CPU time spent on each export'),
    about: (seconds) => `A ${seconds}-second 4K timeline of ${TIMELINE_CONTENTS}.`,
    resource: true,
  },
}

function slotsOf(lists) {
  const slots = []
  for (const list of lists) {
    let at = 0
    for (const id of list) {
      const found = slots.indexOf(id)
      if (found === -1) slots.splice(at, 0, id)
      at = (found === -1 ? at : found) + 1
    }
  }
  return slots
}

function standIn(workload, slot, workloads) {
  const own = workload.rows.find((row) => row.id === slot) ?? workload.notMeasured.find((entry) => entry.id === slot)
  if (own) return own
  const other = workloads.flatMap((w) => w?.rows ?? []).find((row) => row.id === slot)
  return { ...other, version: null }
}

function competitorsChart(model, theme, metric) {
  const t = THEMES[theme]
  const words = METRICS[metric]
  const chart = COMPETITOR_CHARTS[metric]
  const machines = machinesWith(model, 'competitors')
  const measured = (workload) => !workload.reference && workload.rows.some((row) => row[metric])
  const all = timelineWorkloadIds(model, measured)
  const wanted = chart.resource ? model.resource[metric] : null
  const only = all.includes(wanted) ? wanted : null
  const ids = only ? [only] : all
  if (ids.length === 0) return null

  // Two machines that count memory in different ways each get their own scale: their bars must not be compared.
  const kinds = new Set(machines.map((m) => model.competitors[m.id].memoryKind))
  const ownScales = metric === 'peakRssMb' && kinds.size > 1
  const cellsOf = (machine) => ids.map((id) => workloadOf(model, machine, id)).filter(Boolean)
  const valuesOf = (list) => list.flatMap((w) => w.rows.filter((row) => row[metric]).map((row) => row[metric].median))
  const cells = machines.flatMap(cellsOf)
  const shared = sharedAxis(valuesOf(cells), words.value, words.unit)
  const axes = machines.map((m) => {
    const own = ownScales ? valuesOf(cellsOf(m)) : []
    return own.length ? sharedAxis(own, words.value, words.unit) : shared
  })
  const seconds = Math.round(cells[0].seconds)
  const title = chart.title(seconds, only)
  const runs = medianOf(machines.map((m) => model.competitors[m.id].runs))
  const warmed = machines.every((m) => model.competitors[m.id].warmup > 0)
  const facts = ownScales
    ? [words.hint, runs, 'Each machine counts memory its own way, so compare bars inside one machine']
    : [words.hint, runs]

  const col = new Column(t, CANVAS.pad, CANVAS.width - 2 * CANVAS.pad)
  chartHead(col, model, title, chart.about(seconds), leadFor(machines, facts, !ownScales))
  machineHeads(
    col,
    machines,
    ownScales ? (m) => `Counts ${MEMORY_KINDS[model.competitors[m.id].memoryKind] ?? 'memory in a way its report does not name'}.` : null,
  )

  for (const id of ids) {
    const named = cells.find((w) => w.id === id)
    sectionHead(col, named.name, named.detail)
    const panels = panelsOf(col, machines.length)
    const workloads = machines.map((m) => workloadOf(model, m, id))
    const drawnOf = (workload) => workload?.rows.filter((row) => row[metric]) ?? []
    const filled = panels.filter((_, i) => drawnOf(workloads[i]).length > 0)
    for (const slot of slotsOf(workloads.map((workload) => drawnOf(workload).map((row) => row.id)))) {
      panels.forEach((panel, i) => {
        const drawn = drawnOf(workloads[i])
        if (drawn.length === 0) return
        const row = drawn.find((r) => r.id === slot)
        const stand = row ?? standIn(workloads[i], slot, workloads)
        barRow(panel, axes[i], {
          name: contenderName(stand),
          mode: row ? modeOf(row) : stand.mode,
          strong: stand.role === 'ours',
          value: row ? row[metric].median : null,
          fill: stand.role === 'ours' ? t.ours : t.rest,
          faded: row?.wrote8Bit,
        })
      })
      const y = Math.max(...filled.map((panel) => panel.y))
      for (const panel of filled) panel.y = y
    }
    panels.forEach((panel, i) => {
      const workload = workloads[i]
      if (drawnOf(workload).length === 0) {
        panel.paragraph('Not measured on this machine.', { size: TYPE.note, fill: t.muted })
        return
      }
      axisLabels(panel, axes[i])
      const said = versusWords(workload.versus[metric], metric)
      if (said.length) panel.paragraph(sentence(listed(said)), { size: TYPE.label, weight: 700 })
      const notes = []
      // Our own missing export is said with its reason; the others by name.
      const why = oursNotMeasured(workload)
      const missing = [
        ...workload.rows.filter((row) => !row[metric]),
        ...workload.notMeasured.filter((entry) => !(why && entry.role === 'ours')),
      ].map(modeNote)
      if (why) notes.push(`Not measured here: ${why}.`)
      if (missing.length) notes.push(`Not measured here: ${missing.join(', ')}.`)
      if (metric === 'wallSec') {
        for (const row of eightBitShortcuts(workload)) {
          notes.push(`${contenderName(row)} (${row.mode}) finished sooner, but the file it wrote is 8-bit.`)
        }
        for (const probe of model.competitors[machines[i].id].probes.filter((p) => p.workload === id)) {
          notes.push(
            `${contenderName(probe)} (${probe.mode}) is not on this chart. It ran at ${f2(probe.fps.median)} fps on a ${f1(probe.seconds)} s test clip, so the full timeline was not timed.`,
          )
        }
      }
      for (const note of notes) {
        panel.space(3)
        panel.paragraph(note, { size: TYPE.note, fill: t.muted })
      }
    })
    joinPanels(col, panels)
  }

  const faded = cells.some((w) => w.rows.some((row) => row.wrote8Bit && row[metric]))
  chartFoot(
    col,
    `${warmed ? 'After a warmup, the' : 'The'} editors take turns for every timed run. Every file is checked with ffprobe.${faded ? ' A faded bar means the file came out 8-bit.' : ''} ${FIND_MORE}`,
  )

  const described = machines.flatMap((m) =>
    ids.flatMap((id) => {
      const workload = workloadOf(model, m, id)
      return (workload?.rows ?? [])
        .filter((row) => row[metric])
        .map((row) => `${m.label}, ${workload.name}, ${contenderName(row)} ${modeOf(row)}: ${words.value(row[metric].median)}`)
    }),
  )
  return svg(theme, `competitors-${words.file}`, title, `${described.join('. ')}.`, col)
}

/**
 * How the graded export compares with ffmpeg alone on the same clip, as the end of a sentence. ffmpeg decodes, scales
 * and encodes with no colour work, so its rows are a reference and not the limit of the hardware: a difference of
 * less than 5% reads "level with", as it does between editors.
 */
function ceilingWords(data) {
  const said = []
  if (data.ofHardware != null) {
    const reference = 'ffmpeg alone on the hardware encoder'
    if (data.ofHardware >= 1.05) said.push(`${times(data.ofHardware)} as fast as ${reference}`)
    else if (data.ofHardware <= 0.95) said.push(`at ${percent(data.ofHardware)} of the speed of ${reference}`)
    else said.push(`level with ${reference}`)
  }
  if (data.timesCpu != null) said.push(`${times(data.timesCpu)} as fast as ffmpeg alone on the CPU encoder`)
  return listed(said)
}

function ceilingChart(model, theme) {
  const t = THEMES[theme]
  const coreOf = (machine) => model.showcase[machine.id].results.find((row) => row.id === 'core-4k10' && row.fps)
  const machines = machinesWith(model, 'showcase').filter(coreOf)
  if (machines.length === 0) return null
  const rowsOf = (machine) => [coreOf(machine), ...model.showcase[machine.id].baselines.filter((row) => row.fps)]
  const values = machines.flatMap((m) => rowsOf(m).map((row) => row.fps.median))
  const axis = sharedAxis(values, (v) => `${f1(v)} fps`, 'fps')
  const core = coreOf(machines[0])
  const title = '4K 10-bit export next to ffmpeg alone'
  const fillOf = (row) => ({ ours: t.ours, hardware: t.hardware })[row.role] ?? t.rest

  const col = new Column(t, CANVAS.pad, CANVAS.width - 2 * CANVAS.pad)
  chartHead(
    col,
    model,
    title,
    `One ${Math.round(core.seconds)}-second clip, graded and written as HEVC Main 10 at 3840x2160 and 59.94 fps.`,
    leadFor(machines, ['Bars show frames per second, so longer is faster', medianOf(machines.map((m) => coreOf(m).fps.runs))]),
  )
  machineHeads(col, machines)
  col.space(16)
  col.rule()
  col.space(10)
  const panels = panelsOf(col, machines.length)
  const fewer = new Set()
  panels.forEach((panel, i) => {
    for (const row of rowsOf(machines[i])) {
      barRow(panel, axis, {
        name: row.name,
        mode: row.detail,
        strong: row.role === 'ours',
        value: row.fps.median,
        fill: fillOf(row),
      })
      if (row.fps.runs !== coreOf(machines[i]).fps.runs) {
        fewer.add(`The ${row.role === 'cpu' ? 'CPU' : row.role} encoder row ran ${row.fps.runs} times.`)
      }
    }
    axisLabels(panel, axis)
    const said = ceilingWords(model.showcase[machines[i].id])
    if (said) panel.paragraph(sentence(said), { size: TYPE.label, weight: 700 })
    const absent = model.showcase[machines[i].id].notMeasured.map((entry) => midSentence(entry.name))
    if (absent.length) {
      panel.space(3)
      panel.paragraph(`Not measured here: ${absent.join(', ')}.`, { size: TYPE.note, fill: t.muted })
    }
  })
  joinPanels(col, panels)
  const decoders = machines
    .map((machine) => [machine, model.showcase[machine.id].baselines.find((row) => row.role === 'hardware')?.decoder])
    .filter(([, decoder]) => decoder)
  const decodedNote =
    new Set(decoders.map(([, decoder]) => decoder)).size > 1
      ? `The hardware encoder row decoded the clip ${listed(decoders.map(([machine, decoder]) => `${decodedWords(decoder)} in the ${machine.label} run`))}. `
      : decoders.length
        ? `The hardware encoder row decoded the clip ${decodedWords(decoders[0][1])}. `
        : ''
  chartFoot(
    col,
    `In the ffmpeg rows, ffmpeg decodes, scales and encodes the same clip with no colour work. ${decodedNote}They are a reference, not the limit of the hardware. ${[...fewer].map((line) => `${line} `).join('')}Each video-editor file is checked with ffprobe. ${FIND_MORE}`,
  )

  const described = machines.flatMap((m) =>
    rowsOf(m).map((row) => `${m.label}, ${row.name} (${row.detail}): ${f1(row.fps.median)} fps`),
  )
  return svg(theme, 'export-speed', title, `${described.join('. ')}.`, col)
}

function effectsChart(model, theme) {
  const t = THEMES[theme]
  const machines = machinesWith(model, 'showcase')
  const rowOf = (machine, id) => model.showcase[machine.id].results.find((row) => row.id === id && row.fps)
  const ids = []
  for (const machine of machines) {
    for (const row of model.showcase[machine.id].results) {
      if (row.id !== 'core-4k10' && row.fps && !ids.includes(row.id)) ids.push(row.id)
    }
  }
  if (ids.length === 0) return null
  const shown = machines.flatMap((m) => ids.map((id) => rowOf(m, id)).filter(Boolean))
  const title = 'Retiming and motion blur on the GPU'

  const col = new Column(t, CANVAS.pad, CANVAS.width - 2 * CANVAS.pad)
  chartHead(
    col,
    model,
    title,
    'Each number is a full export with the effect on, in one pass with no intermediate file.',
    leadFor(machines, ['Frames exported per second', medianOf(shown.map((row) => row.fps.runs))], false),
  )
  machineHeads(col, machines)
  const described = []
  for (const id of ids) {
    const named = shown.find((row) => row.id === id)
    sectionHead(col, named.name, named.detail)
    const panels = panelsOf(col, machines.length)
    panels.forEach((panel, i) => {
      const row = rowOf(machines[i], id)
      if (!row) {
        panel.paragraph('Not measured on this machine.', { size: TYPE.note, fill: t.muted })
        return
      }
      panel.space(TYPE.figure)
      const figure = f1(row.fps.median)
      panel.text(figure, { size: TYPE.figure, weight: 700, y: panel.y - 6 })
      panel.text('fps', {
        size: TYPE.head,
        weight: 600,
        fill: t.muted,
        x: panel.x + textWidth(figure, TYPE.figure, 700) + 8,
        y: panel.y - 6,
      })
      panel.space(4)
      const pace = row.realtime == null ? '' : `, ${f2(row.realtime)}x real time`
      panel.paragraph(`${f1(row.wallSec.median)} s for a ${f1(row.seconds)} s clip${pace}.`, { size: TYPE.label })
      const spread = range(row.fps, f1)
      if (spread) panel.paragraph(`The runs ranged from ${spread} fps.`, { size: TYPE.note, fill: t.muted })
      described.push(`${machines[i].label}, ${row.name}: ${figure} fps`)
    })
    joinPanels(col, panels)
  }
  chartFoot(
    col,
    `Below 1x real time, the export takes longer than the clip lasts. Each file is checked with ffprobe. ${FIND_MORE}`,
  )
  return svg(theme, 'effects', title, `${described.join('. ')}.`, col)
}

function charts(model) {
  const files = {}
  for (const theme of Object.keys(THEMES)) {
    for (const metric of Object.keys(METRICS)) {
      files[`chart-competitors-${METRICS[metric].file}-${theme}.svg`] = competitorsChart(model, theme, metric)
    }
    files[`chart-export-speed-${theme}.svg`] = ceilingChart(model, theme)
    files[`chart-effects-${theme}.svg`] = effectsChart(model, theme)
  }
  return Object.fromEntries(Object.entries(files).filter(([, content]) => content))
}

// ---------------------------------------------------------------------------------------------------------------
// Markdown: the regions of README.md and docs/BENCHMARKS.md between <!-- bench:name --> and <!-- /bench:name -->
// ---------------------------------------------------------------------------------------------------------------

const table = (head, align, rows) =>
  [`| ${head.join(' | ')} |`, `|${align.map((a) => (a === 'r' ? '---:' : '---')).join('|')}|`, ...rows.map((r) => `| ${r.join(' | ')} |`)].join('\n')

const testNote = (model) =>
  model.machines.filter((m) => m.layoutTest).map((m) => `> **LAYOUT TEST: the ${m.id} numbers are invented.**\n`)

const withRange = (s, format) => (range(s, format) ? `${format(s.median)} (${range(s, format)})` : format(s.median))
const seconds2 = (v) => `${f2(v)} s`
const megabytes = (v) => `${whole(v)} MB`
const orDash = (s, format) => (s ? format(s.median) : 'not measured')
/** The bitrate ffprobe read from a file. A report copied from an older page has none. */
const megabits = (value) => (value == null ? 'not recorded' : `${value >= 100 ? whole(value) : f1(value)} Mbps`)
const probed = (row) => [row.codec, row.profile].filter(Boolean).join(' ') + (row.pixFmt ? `, \`${row.pixFmt}\`` : '')

/** One cell of the README's opening table: our figure in bold, then how it compares. */
function headlineCell(model, machine, id, metric) {
  const workload = workloadOf(model, machine, id)
  const ours = oursIn(model, machine, id, metric)
  if (!ours) return ['not measured', oursNotMeasured(workload)].filter(Boolean).join(': ')
  const said = versusWords(workload.versus[metric], metric, true)
  const figure =
    metric === 'peakRssMb' ? memoryFigure(model, machine, ours[metric].median) : METRICS[metric].value(ours[metric].median)
  return [`**${figure}**`, ...said].join(', ')
}

/**
 * The README's opening table: the time of each of the three exports, where a rival finishes sooner included, then
 * the peak memory of the export the memory chart shows.
 */
function headlineBlock(model) {
  const machines = machinesWith(model, 'competitors')
  if (machines.length === 0) return 'No machine has run the timeline suite yet.'
  const seconds = Math.round(model.competitors[machines[0].id].workloads[0].seconds)
  const memory = model.resource.peakRssMb
  const rows = [
    ['10-bit HEVC, time', 'mixed-4k10-delivery', 'wallSec'],
    ['ProRes 422 HQ, time', 'mixed-4k10-prores', 'wallSec'],
    ['8-bit H.264, time', 'mixed-4k8-h264', 'wallSec'],
    ...(memory ? [[`${WORKLOADS[memory].short}, peak memory`, memory, 'peakRssMb']] : []),
  ]
    .filter(([, id, metric]) => machines.some((m) => oursIn(model, m, id, metric)))
    .map(([name, id, metric]) => [name, ...machines.map((m) => headlineCell(model, m, id, metric))])
  const warning = memory ? memoryWarning(model) : null
  return [
    ...testNote(model),
    table(
      [`Exporting a ${seconds}-second 4K timeline`, ...machines.map((m) => m.label)],
      ['l', ...machines.map(() => 'l')],
      rows,
    ),
    ...(warning ? ['', warning] : []),
  ].join('\n')
}

function summaryBlock(model) {
  const machines = machinesWith(model, 'competitors')
  const ids = timelineWorkloadIds(model, (w) => !w.reference)
  const blocks = [...testNote(model)]
  for (const machine of machines) {
    const data = model.competitors[machine.id]
    const products = []
    for (const workload of data.workloads) {
      for (const row of workload.rows) {
        if (row.role !== 'reference' && !products.some((p) => p.name === row.name)) products.push(row)
      }
    }
    const rows = products.map((product) => {
      const cells = ids.map((id) => {
        const workload = data.workloads.find((w) => w.id === id)
        const mine = workload?.rows.filter((row) => row.name === product.name && row.wallSec) ?? []
        if (mine.length > 0) {
          return mine
            .map((row) => `${f1(row.wallSec.median)} s${mine.length > 1 || row.wrote8Bit ? ` (${modeOf(row)})` : ''}`)
            .join('<br>')
        }
        const probe = data.probes.find((p) => p.workload === id && p.name === product.name)
        if (probe) return `not timed (${f2(probe.fps.median)} fps on a ${f1(probe.seconds)} s clip)`
        const entry = workload?.notMeasured.find((e) => e.name === product.name)
        if (!entry) return 'not run'
        return entry.role === 'ours' ? `not measured (${oursNotMeasured(workload)})` : 'not measured'
      })
      const peaks = data.workloads
        .filter((w) => ids.includes(w.id))
        .flatMap((w) => w.rows.filter((row) => row.name === product.name && row.peakRssMb))
        .map((row) => row.peakRssMb.median)
      const memory =
        peaks.length === 0
          ? 'not measured'
          : Math.min(...peaks) === Math.max(...peaks)
            ? megabytes(peaks[0])
            : `${whole(Math.min(...peaks))} to ${megabytes(Math.max(...peaks))}`
      const name = product.role === 'ours' ? `**${contenderName(product)}**` : contenderName(product)
      return [name, ...cells, memory]
    })
    const heads = ids.map((id) => data.workloads.find((w) => w.id === id)?.name ?? WORKLOADS[id]?.name ?? id)
    const word = MEMORY_WORDS[data.memoryKind]
    const memoryHead = memoryKindsDiffer(model) && word ? `Peak memory, ${word}` : 'Peak memory'
    blocks.push(
      `**${machine.label}** (${machineLine(machine)}), median of ${data.runs} runs:\n`,
      table(['Editor', ...heads, memoryHead], ['l', ...ids.map(() => 'r'), 'r'], rows),
      '',
    )
  }
  const warning = memoryWarning(model)
  if (warning) blocks.push(warning)
  return blocks.join('\n').trim()
}

function tradeoffBlock(model) {
  const lines = []
  for (const machine of machinesWith(model, 'competitors')) {
    for (const workload of model.competitors[machine.id].workloads.filter((w) => !w.reference)) {
      const ours = workload.rows.find((row) => row.role === 'ours' && row.wallSec)
      if (!ours) continue
      for (const rival of workload.rows.filter((row) => row.role === 'competitor' && row.wallSec)) {
        if (rival.wallSec.median >= ours.wallSec.median * 0.95) continue
        const catchline = rival.wrote8Bit
          ? `The file ${rival.name} writes there is 8-bit, not the 10-bit that was asked for.`
          : rival.peakRssMb && ours.peakRssMb
            ? `${rival.name} uses ${times(rival.peakRssMb.median / ours.peakRssMb.median)} the memory to do it.`
            : ''
        lines.push(
          `- **${workload.name}, ${machine.label}.** ${contenderName(rival)} (${rival.mode}) finishes in ${f1(rival.wallSec.median)} s, video-editor in ${f1(ours.wallSec.median)} s. ${catchline}`.trim(),
        )
      }
    }
  }
  if (lines.length === 0) lines.push('No other editor finished a measured export sooner than video-editor.')
  return [...testNote(model), ...lines].join('\n')
}

function ceilingBlock(model) {
  const lines = [...testNote(model)]
  for (const machine of machinesWith(model, 'showcase')) {
    const data = model.showcase[machine.id]
    for (const row of data.results.filter((r) => r.fps)) {
      const against = ceilingWords(data)
      const said = row.id !== 'core-4k10' ? 'One pass, no intermediate file.' : against ? sentence(against) : ''
      lines.push(
        `- **${row.job}, ${machine.label}:** ${f1(row.fps.median)} fps (${f1(row.wallSec.median)} s for a ${Math.round(row.seconds)} s clip). ${said}`.trim(),
      )
    }
  }
  return lines.join('\n')
}

/** " Load average 2.26 2.20 2.32 at the start." or " 13% of the CPU was busy with other work before and 17% after." */
function loadWords(load) {
  if (!load) return ''
  if (load.kind === 'average') {
    const text = (values) => values.map(f2).join(' ')
    return load.after
      ? ` Load average ${text(load.before)} before and ${text(load.after)} after.`
      : ` Load average ${text(load.before)} at the start.`
  }
  const share = (value) => `${Math.round(value)}%`
  return load.after == null
    ? ` ${share(load.before)} of the CPU was busy with other work at the start.`
    : ` ${share(load.before)} of the CPU was busy with other work before and ${share(load.after)} after.`
}

function gateWords(gate) {
  if (!gate) return ''
  return ` Before each timed run, a ${gate.sampleSec}-second sample found at most ${gate.maxCpuBusyPct}% of the CPU busy. That gate does not look at the GPU or at the load during a run.`
}

const MEDIA_WORDS = {
  synthetic: ' The script generated its clips.',
  'own footage': ' The clips came from a folder of footage, not from the script.',
}

/** Whether the one-clip suite read the same kind of clip on every machine: the reports record the format only. */
function clipFormatsLine(model) {
  const inputs = machinesWith(model, 'showcase').map((machine) => model.showcase[machine.id].input)
  if (inputs.length < 2 || inputs.some((input) => !input)) return []
  const formatOf = (input) => [input.synthetic, input.width, input.height, input.codec, input.pixFmt, input.fps].join(' ')
  return new Set(inputs.map(formatOf)).size === 1
    ? ['- **One-clip suite, across machines:** each machine read a clip of the same format. The reports record the format and not the file, so it may not be the same clip.']
    : ['- **One-clip suite, across machines:** the machines read clips of different formats, so compare its numbers inside one machine.']
}

function machinesBlock(model) {
  const rows = model.machines.map((machine) => {
    const suites = [
      model.competitors[machine.id] ? 'timeline against other editors' : null,
      model.showcase[machine.id] ? 'one clip against ffmpeg alone' : null,
    ].filter(Boolean)
    const origin = machine.layoutTest
      ? 'LAYOUT TEST, invented'
      : machine.transcribed
        ? 'copied from the tables published earlier (the raw report was not kept)'
        : 'the raw report of the run'
    return [
      `**${machine.label}**`,
      machine.threads ? `${machine.cpu}, ${machine.threads} logical cores` : machine.cpu,
      machine.gpu ?? 'not recorded',
      `${machine.ramGb} GB`,
      machine.os,
      suites.join('<br>'),
      origin,
    ]
  })
  const timeline = machinesWith(model, 'competitors').map((machine) => {
    const data = model.competitors[machine.id]
    const versions = [
      data.versions.filmcraft ? `FilmCraft ${data.versions.filmcraft}` : null,
      data.versions.effectcraft ? `EffectCraft ${data.versions.effectcraft}` : null,
    ].filter(Boolean)
    const against = versions.length ? `against ${versions.join(' and ')}` : 'with no other editor installed'
    return `- **${machine.label}, timeline suite:** ${data.warmup} warmup and ${data.runs} timed runs of each export, ${against}.${MEDIA_WORDS[data.media] ?? ''}${loadWords(data.load)}${gateWords(data.idleGate)}`
  })
  const clip = machinesWith(model, 'showcase').map((machine) => {
    const data = model.showcase[machine.id]
    const input = data.input
    const source = input
      ? `${input.synthetic ? 'a generated test clip' : 'real footage'}, ${input.width}x${input.height} ${input.codec} \`${input.pixFmt}\` at ${input.fps} fps`
      : 'source clip not recorded'
    return `- **${machine.label}, one-clip suite:** ${source}.${loadWords(data.load)}${gateWords(data.idleGate)}`
  })
  return [
    ...testNote(model),
    table(
      ['Machine', 'CPU', 'GPU', 'Memory', 'System', 'Suites run', 'Where the numbers come from'],
      ['l', 'l', 'l', 'r', 'l', 'l', 'l'],
      rows,
    ),
    '',
    ...timeline,
    ...clip,
    ...clipFormatsLine(model),
  ].join('\n')
}

const memoryOrDash = (model, machine, s) => (s ? memoryFigure(model, machine, s.median) : 'not measured')

function glanceBlock(model) {
  const machines = machinesWith(model, 'competitors')
  const rows = []
  for (const id of timelineWorkloadIds(model, (w) => !w.reference)) {
    for (const machine of machines) {
      const workload = workloadOf(model, machine, id)
      const ours = workload?.rows.find((row) => row.role === 'ours' && row.wallSec)
      if (!ours) {
        const why = oursNotMeasured(workload)
        if (why) rows.push([workload.name, machine.label, 'not measured', '', `Not measured: ${why}.`])
        continue
      }
      const said = versusWords(workload.versus.wallSec, 'wallSec')
      rows.push([
        workload.name,
        machine.label,
        `${f1(ours.wallSec.median)} s`,
        memoryOrDash(model, machine, ours.peakRssMb),
        said.length ? sentence(listed(said)) : 'No other editor measured.',
      ])
    }
  }
  const warning = memoryWarning(model)
  return [
    ...testNote(model),
    table(['Export', 'Machine', 'video-editor', 'Peak memory', 'Against the other editors'], ['l', 'l', 'r', 'r', 'l'], rows),
    ...(warning ? ['', warning] : []),
  ].join('\n')
}

function contenderTable(model, id) {
  const rows = []
  for (const machine of machinesWith(model, 'competitors')) {
    const workload = workloadOf(model, machine, id)
    for (const row of workload?.rows ?? []) {
      const name = `${contenderName(row)}, ${row.mode}`
      rows.push([
        machine.label,
        row.role === 'ours' ? `**${name}**` : name,
        probed(row) + (row.wrote8Bit ? ' **(8-bit)**' : ''),
        megabits(row.bitRateMbps),
        row.wallSec ? withRange(row.wallSec, seconds2) : 'not measured',
        orDash(row.fps, f1),
        memoryOrDash(model, machine, row.peakRssMb),
        orDash(row.totalCpuSec, seconds2),
      ])
    }
    for (const probe of model.competitors[machine.id].probes.filter((p) => p.workload === id)) {
      rows.push([
        machine.label,
        `${contenderName(probe)}, ${probe.mode}`,
        probed(probe),
        megabits(probe.bitRateMbps),
        `timeline not timed: ${seconds2(probe.wallSec.median)} for a ${probe.frames}-frame test clip`,
        f2(probe.fps.median),
        memoryOrDash(model, machine, probe.peakRssMb),
        orDash(probe.totalCpuSec, seconds2),
      ])
    }
    for (const entry of workload?.notMeasured ?? []) {
      const name = `${contenderName(entry)}, ${entry.mode}`
      rows.push([machine.label, entry.role === 'ours' ? `**${name}**` : name, '', '', `not measured: ${entry.reason}`, '', '', ''])
    }
  }
  return table(
    ['Machine', 'Export', 'File written (ffprobe)', 'Bitrate of the file', 'Time, median (lowest to highest)', 'fps', 'Peak memory', 'CPU time'],
    ['l', 'l', 'l', 'r', 'r', 'r', 'r', 'r'],
    rows,
  )
}

function timelineBlock(model) {
  const warning = memoryWarning(model)
  const parts = [...testNote(model), ...(warning ? [`${warning}\n`] : [])]
  for (const id of timelineWorkloadIds(model, (w) => !w.reference)) {
    const any = machinesWith(model, 'competitors').map((m) => workloadOf(model, m, id)).find(Boolean)
    parts.push(`### ${any.name} (${any.detail})\n`, contenderTable(model, id), '')
    for (const machine of machinesWith(model, 'competitors')) {
      const workload = workloadOf(model, machine, id)
      if (!workload) continue
      const said = [
        ['It finishes', 'wallSec'],
        ['It uses', 'peakRssMb'],
        ['It uses', 'totalCpuSec'],
      ]
        .map(([verb, metric]) => [verb, versusWords(workload.versus[metric], metric)])
        .filter(([, words]) => words.length)
        .map(([verb, words]) => `${verb} ${listed(words)}.`)
      const skipped = eightBitShortcuts(workload).map(
        (row) => `${contenderName(row)} (${row.mode}) finished sooner, but its file is 8-bit, so these ratios leave it out.`,
      )
      if (said.length) parts.push(`**video-editor on ${machine.label}.** ${[...said, ...skipped].join(' ')}\n`)
    }
  }
  return parts.join('\n').trim()
}

function referenceBlock(model) {
  const ids = timelineWorkloadIds(model, (w) => w.reference)
  if (ids.length === 0) return 'No machine has run the encoder-alone reference yet.'
  const parts = [...testNote(model)]
  for (const id of ids) {
    const machines = machinesWith(model, 'competitors').filter((m) => workloadOf(model, m, id))
    parts.push(
      table(
        ['Machine', 'Encoder', 'Decoded', 'Frames', 'fps', 'Time', 'Peak memory', 'CPU time'],
        ['l', 'l', 'l', 'r', 'r', 'r', 'r', 'r'],
        machines.flatMap((machine) => {
          const workload = workloadOf(model, machine, id)
          const decoded = workload.decoder ? decodedWords(workload.decoder) : 'not recorded'
          return [
            ...workload.rows.map((row) => [
              machine.label,
              `ffmpeg ${row.mode}`,
              decoded,
              String(workload.frames),
              orDash(row.fps, f1),
              orDash(row.wallSec, seconds2),
              memoryOrDash(model, machine, row.peakRssMb),
              orDash(row.totalCpuSec, seconds2),
            ]),
            ...workload.notMeasured.map((entry) => [
              machine.label,
              `ffmpeg ${entry.mode}`,
              '',
              '',
              '',
              `not measured: ${entry.reason}`,
              '',
              '',
            ]),
          ]
        }),
      ),
      '',
    )
  }
  const without = machinesWith(model, 'competitors').filter((m) => !ids.some((id) => workloadOf(model, m, id)))
  if (without.length) parts.push(`Not measured on: ${without.map((m) => m.label).join(', ')}.`)
  return parts.join('\n').trim()
}

function showcaseBlock(model) {
  const rows = []
  for (const machine of machinesWith(model, 'showcase')) {
    const data = model.showcase[machine.id]
    for (const row of [...data.results, ...data.baselines]) {
      if (!row.fps) continue
      const name = row.role === 'ours' ? `**${row.job}**` : row.name
      const decoded = row.decoder ? `, decoded ${decodedWords(row.decoder)}` : ''
      rows.push([
        machine.label,
        `${name}<br>${row.detail}${decoded}`,
        `${row.frames} (${f2(row.seconds)} s)`,
        `${f2(row.fps.median)}${range(row.fps, f2) ? ` (${range(row.fps, f2)})` : ''}`,
        String(row.fps.runs ?? ''),
        row.wallSec ? seconds2(row.wallSec.median) : 'not measured',
        row.realtime == null ? '' : `${f2(row.realtime)}x`,
        row.sizeMb == null ? '' : `${f2(row.sizeMb)} MB`,
      ])
    }
    for (const entry of data.notMeasured) {
      rows.push([machine.label, `${entry.name}<br>${entry.detail}`, '', `not measured: ${entry.reason}`, '', '', '', ''])
    }
  }
  const said = machinesWith(model, 'showcase')
    .map((machine) => [machine, ceilingWords(model.showcase[machine.id])])
    .filter(([, text]) => text)
    .map(([machine, text]) => `**video-editor on ${machine.label}.** The graded export is ${text}.\n`)
  return [
    ...testNote(model),
    table(
      ['Machine', 'Job', 'Frames', 'fps, median (lowest to highest)', 'Runs', 'Time', 'Speed against real time', 'File'],
      ['l', 'l', 'r', 'r', 'r', 'r', 'r', 'r'],
      rows,
    ),
    '',
    ...said,
  ]
    .join('\n')
    .trim()
}

/** How each machine's timeline report counted CPU time and memory, in the report's own words. */
function measureBlock(model) {
  const machines = machinesWith(model, 'competitors').filter((m) => model.competitors[m.id].measure)
  if (machines.length === 0) return 'No report says how it counted CPU time and memory.'
  const rows = machines.map((machine) => {
    const { wrapper, cpu, memory } = model.competitors[machine.id].measure
    return [`**${machine.label}**`, `\`${wrapper}\``, cpu, memory]
  })
  const warning = memoryWarning(model)
  return [
    ...testNote(model),
    table(['Machine', 'Timed with', 'CPU time counts', 'Peak memory counts'], ['l', 'l', 'l', 'l'], rows),
    ...(warning ? ['', warning] : []),
  ].join('\n')
}

function coverageBlock(model) {
  const expected = Object.keys(MACHINES).map((id) => model.machines.find((m) => m.id === id) ?? { id, label: MACHINES[id].label })
  const others = model.machines.filter((m) => !MACHINES[m.id])
  const rows = [...expected, ...others].map((machine) => [
    machine.label,
    model.competitors[machine.id] ? 'measured' : 'not yet',
    model.showcase[machine.id] ? 'measured' : 'not yet',
  ])
  return [
    ...testNote(model),
    table(['Machine', 'Timeline against other editors', 'One clip against ffmpeg alone'], ['l', 'l', 'l'], rows),
  ].join('\n')
}

const DOCS = {
  'README.md': { headline: headlineBlock, summary: summaryBlock, tradeoff: tradeoffBlock, ceiling: ceilingBlock },
  'docs/BENCHMARKS.md': {
    glance: glanceBlock,
    machines: machinesBlock,
    timeline: timelineBlock,
    reference: referenceBlock,
    showcase: showcaseBlock,
    measure: measureBlock,
    coverage: coverageBlock,
  },
}

function fillRegions(file, text, blocks, model) {
  const named = [...text.matchAll(/<!-- bench:([a-z-]+) -->/g)].map((match) => match[1])
  for (const name of named) {
    if (!blocks[name]) throw new Error(`${file}: unknown region "${name}"`)
  }
  for (const [name, block] of Object.entries(blocks)) {
    const open = `<!-- bench:${name} -->`
    const close = `<!-- /bench:${name} -->`
    const start = text.indexOf(open)
    const end = text.indexOf(close)
    if (start === -1 || end < start) throw new Error(`${file}: region "${name}" is missing`)
    text = `${text.slice(0, start + open.length)}\n\n${block(model).trim()}\n\n${text.slice(end)}`
  }
  return text
}

// ---------------------------------------------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------------------------------------------

const flags = (name) =>
  process.argv.filter((arg) => arg.startsWith(`--${name}=`)).map((arg) => arg.slice(name.length + 3))
const has = (name) => process.argv.includes(`--${name}`)
const inside = (parent, child) => !path.relative(parent, child).startsWith('..') && !path.isAbsolute(path.relative(parent, child))

/** Where the reports of a list of data files still hold a local path or the name of a media file, as lines. */
function privateLines(files) {
  return files.flatMap((file) => privateStrings(file.report).map((found) => `${file.name}: ${found.where} holds ${found.what}`))
}

/**
 * Copies a bench script's --out-json report into the data folder under the name the charts look for, without the
 * paths of the machine it ran on, and writes the machine's id, label, system, CPU, GPU and memory at the top of its
 * `machine` object.
 */
function importReport(dataDir) {
  const source = path.resolve(flags('import')[0])
  const id = flags('machine')[0]
  const report = withoutLocalPaths(JSON.parse(fs.readFileSync(source, 'utf8')))
  const left = privateLines([{ name: path.basename(source), report }])
  if (left.length > 0) {
    throw new Error(`--import cannot take these out by itself, so edit the report first:\n${left.join('\n')}`)
  }
  const suite = flags('suite')[0] ?? (report.workloads ? 'competitors' : report.results ? 'showcase' : null)
  if (!id || !/^[a-z0-9-]+$/.test(id)) throw new Error('--import needs --machine=<id> in lower-case letters, digits and dashes')
  if (!['competitors', 'showcase'].includes(suite)) throw new Error('--import could not tell the suite: pass --suite=competitors or --suite=showcase')
  if (report.source?.kind === 'layout-test' && inside(ROOT_DIR, dataDir)) {
    throw new Error('Layout-test data never goes into the repository.')
  }
  const named = { ...report.machine }
  if (flags('label')[0]) named.label = flags('label')[0]
  if (flags('gpu')[0]) named.gpu = flags('gpu')[0]
  const { label, os, cpu, gpu, ramGb } = describeMachine(id, [{ suite, report: { ...report, machine: named } }])
  report.machine = { id, label, os, cpu, gpu, ramGb, ...named }
  const target = path.join(dataDir, `${suite}-${id}.json`)
  fs.writeFileSync(target, `${JSON.stringify(report, null, 2)}\n`)
  console.log(`wrote ${path.relative(process.cwd(), target)}`)
}

function main() {
  const dataDirs = flags('data-dir').map((dir) => path.resolve(dir))
  if (dataDirs.length === 0) dataDirs.push(path.join(ROOT_DIR, 'docs/bench-data'))
  if (flags('import').length) importReport(dataDirs[0])

  const files = loadFiles(dataDirs)
  const leaks = privateLines(files)
  if (leaks.length > 0) {
    for (const line of leaks) console.error(line)
    console.error(
      'A committed report is public. Pass each report through node scripts/generate-charts.mjs --import=<report> --machine=<id>, which takes the paths out, and never commit one that failed this check.',
    )
    process.exitCode = 1
    return
  }
  const model = buildModel(files)
  if (has('summary')) {
    process.stdout.write(`${JSON.stringify(model, null, 2)}\n`)
    return
  }

  const outDir = path.resolve(flags('out-dir')[0] ?? path.join(ROOT_DIR, 'docs/media'))
  const docsDir = path.resolve(flags('docs-dir')[0] ?? ROOT_DIR)
  if (model.layoutTest && (inside(ROOT_DIR, outDir) || inside(ROOT_DIR, docsDir))) {
    throw new Error('Layout-test data never goes into the repository: pass --out-dir and --docs-dir outside it.')
  }

  const wanted = new Map()
  for (const [name, content] of Object.entries(charts(model))) wanted.set(path.join(outDir, name), content)
  for (const [file, blocks] of Object.entries(DOCS)) {
    const target = path.join(docsDir, file)
    wanted.set(target, fillRegions(file, fs.readFileSync(target, 'utf8'), blocks, model))
  }
  const stale = fs.existsSync(outDir)
    ? fs.readdirSync(outDir).filter((name) => /^chart-.*\.svg$/.test(name) && !wanted.has(path.join(outDir, name)))
    : []
  const changed = [...wanted].filter(
    ([file, content]) => !fs.existsSync(file) || fs.readFileSync(file, 'utf8') !== content,
  )
  const shown = (file) => path.relative(process.cwd(), file)

  if (has('check')) {
    for (const [file] of changed) console.error(`out of date: ${shown(file)}`)
    for (const name of stale) console.error(`no longer generated: ${shown(path.join(outDir, name))}`)
    if (changed.length + stale.length > 0) {
      console.error('Run node scripts/generate-charts.mjs and commit the result.')
      process.exitCode = 1
    } else {
      console.log(`${wanted.size} files match the data (${model.machines.map((m) => m.label).join(', ')}).`)
    }
    return
  }
  fs.mkdirSync(outDir, { recursive: true })
  for (const [file, content] of changed) {
    fs.writeFileSync(file, content)
    console.log(`wrote ${shown(file)}`)
  }
  for (const name of stale) {
    fs.unlinkSync(path.join(outDir, name))
    console.log(`removed ${shown(path.join(outDir, name))}`)
  }
  console.log(`${wanted.size - changed.length} of ${wanted.size} files were already up to date.`)
}

main()
