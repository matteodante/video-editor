import { execFile } from 'node:child_process'
import crypto from 'node:crypto'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { detectBeatsFromFile } from './beats.mjs'
import { atomicWriteProject, resolveProjectPath, runProjectScript } from './project-ops.mjs'

const execFileAsync = promisify(execFile)
const require = createRequire(import.meta.url)
const here = path.dirname(fileURLToPath(import.meta.url))
const PACKAGED_SDK_REF = path.resolve(here, '../sdk-reference.json')
const WORKSPACE_SDK_REF = path.resolve(here, '../../editor-ui/src/studio/sdk/reference/sdk-reference.json')
const DEFAULT_SDK_REF = existsSync(PACKAGED_SDK_REF) ? PACKAGED_SDK_REF : WORKSPACE_SDK_REF
const DEFAULT_MARKER_COLOR = 'oklch(0.65 0.20 250)'
const DEFAULT_FPS = 30
let cachedAddon = undefined
let cachedSdkRef = { path: null, entries: null, methods: null }

function loadNativeAddon(absPath) {
  if (absPath.endsWith('.node')) return require(absPath)
  const mod = { exports: {} }
  process.dlopen(mod, absPath)
  return mod.exports
}

function tryLoadAddon() {
  if (cachedAddon !== undefined) return cachedAddon
  const addonPath = process.env.EDITOR_ADDON_PATH
  if (!addonPath || !existsSync(addonPath)) {
    cachedAddon = null
    return null
  }
  try {
    cachedAddon = loadNativeAddon(path.resolve(addonPath))
  } catch {
    cachedAddon = null
  }
  return cachedAddon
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
  const itemHasAudio = (item) =>
    item?.type === 'audio' ||
    (item?.type === 'video' &&
      item?.muted !== true &&
      (typeof item?.volume !== 'number' || item.volume > -59.9))
  const topHasAudio = Array.isArray(doc?.timeline?.items) && doc.timeline.items.some(itemHasAudio)
  const compHasAudio =
    Array.isArray(doc?.timeline?.compositions) &&
    doc.timeline.compositions.some((comp) => Array.isArray(comp?.items) && comp.items.some(itemHasAudio))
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
        'rallenty',
        'flusso ottico',
        'speed ramp',
        'speed curve',
        'rampa velocità',
        'frame interpolation',
      ],
      text: 'Enable Twixtor-style optical flow frame interpolation via studio.clips.setMotionBlur(id, { shutterDegrees: 180, smoothSlowMotion: "optical-flow", flowDetail: "high", flowEdges: "nearest" }). Build speed ramps with studio.clips.setSpeedCurve(id, [{ frame: 0, speed: 4, ease: "smooth" }, { frame: 30, speed: 0.45 }, { frame: 60, speed: 4 }]). Non-constant speedCurve auto-mutes embedded video audio.',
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
        'sfocatura movimento',
      ],
      text: 'Apply ReelSmart Motion Blur (RSMB) style pixel-velocity vector motion blur using studio.clips.setMotionBlur(id, { shutterDegrees: 180 }) (180 degrees equals RSMB 0.5 shutter; range 0..360). Combine with smoothSlowMotion: "optical-flow" for both motion blur and slow-motion synthesis.',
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
        'ritmo',
        'ritmo musica',
        'battito',
        'a tempo',
        'librosa',
      ],
      text: 'Use the native `beats` MCP tool (pass mediaPath or clipId + projectPath, optional strength 0..1, writeMarkers: true) to detect low-band music beats, estimate BPM, map timestamps to timeline frames, and write sorted markers directly into project.timeline.markers. Or manage markers in `run` via studio.markers.{list,add,clear}. Never shell out to librosa or python.',
    },
    {
      title: 'GPU Effects, Transitions, LUTs & Color Grading',
      source: 'guide',
      location: 'guide://effects/gpu-and-color',
      aliases: [
        'gpu effects',
        'effects',
        'effetti',
        'transitions',
        'transizioni',
        'lut',
        'cube',
        'color grading',
        'colore',
        'adjustment layer',
        'livello di regolazione',
        'glow',
        'blur',
        'vignette',
        'crt',
        'vhs',
        'chroma key',
      ],
      text: 'Apply 50+ native WGSL GPU effects via studio.effects.add(clipId, "gpu-glow" | "gpu-lut" | "gpu-curves" | "gpu-color-wheels" | "gpu-gaussian-blur" | "gpu-chroma-key" | "gpu-vignette" | "gpu-sharpen" | "gpu-crt" | "gpu-vhs", params). Adjustment layers (type: "adjustment") grade tracks below them; transitions sit on timeline.transitions between adjacent clips.',
    },
    {
      title: 'Keyframes, Easy Ease, Masks, Shapes, Titles & Lottie',
      source: 'guide',
      location: 'guide://animation/keyframes-and-layers',
      aliases: [
        'keyframe',
        'keyframes',
        'fotogrammi chiave',
        'easy ease',
        'cubic-bezier',
        'spring',
        'easing',
        'mask',
        'maschera',
        'shape',
        'title',
        'testo',
        'titoli',
        'lottie',
        'corner pin',
      ],
      text: 'Animate any transform, crop, framingX/Y, or effect param with studio.keyframes.add(clipId, property, frame, value, easing) supporting "linear", "ease-in", "ease-out", "ease-in-out", "hold", "cubic-bezier", and "spring". Masks use shape items with isMask: true; titles use type: "text"; vector animations use type: "lottie".',
    },
    {
      title: 'Audio WSOLA Time-Stretch, Fades, EQ & Ducking',
      source: 'guide',
      location: 'guide://audio/wsola-fades-ducking',
      aliases: [
        'audio',
        'wsola',
        'audio fade',
        'dissolvenza audio',
        'ducking',
        'audioDucking',
        'volume',
        'pitch',
        'audioPitchSemitones',
        'eq',
      ],
      text: 'Constant clip speed changes via studio.clips.setSpeed(id, speed) preserve pitch with native WSOLA audio stretching. Configure volume (dB), audioFadeIn/audioFadeOut (frames), audioPitchSemitones, and audioDucking directly on clips via studio.clips.update(id, patch).',
    },
    {
      title: 'Vertical Presets › TikTok & YouTube Shorts (1080x1920)',
      source: 'guide',
      location: 'guide://presets/vertical',
      aliases: ['tiktok', 'youtube shorts', 'reels', 'vertical', '9:16', '1080x1920', 'verticale'],
      text: 'Set metadata.width=1080, metadata.height=1920 (9:16) via studio.project.setSize(1080, 1920) for vertical exports like TikTok, Instagram Reels, and YouTube Shorts.',
    },
    {
      title: 'Export Codecs › Native Hardware Export',
      source: 'guide',
      location: 'guide://export/codecs',
      aliases: ['export', 'esporta', 'codec', 'hevc', 'h264', 'prores', '10-bit', 'p010', 'aac', 'pcm'],
      text: 'Export codecs supported natively via the `export` tool: hevc (HEVC Main 10 P010), h264 (NV12), prores422 / prores422hq (Mac only). Audio codecs: aac, pcm_s16le, pcm_s24le, none.',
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
      aliases: ['twixtor', 'optical flow', 'slow motion', 'frame interpolation', 'rallenty', 'flusso ottico'],
      replaces: ['twixtor', 'ffmpeg minterpolate', 'rife', 'topaz video ai'],
      howTo: 'Call `run` with `studio.clips.setMotionBlur(id, { shutterDegrees: 180, smoothSlowMotion: "optical-flow", flowDetail: "high", flowEdges: "nearest" })`.',
    },
    {
      id: 'rsmb-vector-motion-blur',
      category: 'retime',
      title: 'RSMB-style Vector Motion Blur',
      tool: 'run',
      aliases: ['rsmb', 'reelsmart motion blur', 'vector motion blur', 'shutter angle', 'sfocatura movimento'],
      replaces: ['rsmb', 'reelsmart motion blur', 'after effects pixel motion blur'],
      howTo: 'Call `run` with `studio.clips.setMotionBlur(id, { shutterDegrees: 180 })` (0..360 degrees; 180 = RSMB 0.5).',
    },
    {
      id: 'speed-ramps-retime',
      category: 'retime',
      title: 'Speed Ramps & Constant Retiming',
      tool: 'run',
      aliases: ['speed ramp', 'speed curve', 'retime', 'time remapping', 'rampa velocità'],
      replaces: ['ffmpeg setpts', 'premiere time remapping'],
      howTo: 'Call `run` with `studio.clips.setSpeed(id, speed)` or `studio.clips.setSpeedCurve(id, [{ frame: 0, speed: 4, ease: "smooth" }, ...])`.',
    },
    {
      id: 'music-beat-detection',
      category: 'audio',
      title: 'Native Music Beat Detection & Timeline Markers',
      tool: 'beats',
      aliases: ['beats', 'beat detection', 'bpm', 'rhythm', 'tempo', 'ritmo', 'ritmo musica', 'battito'],
      replaces: ['librosa', 'aubio', 'madmom', 'essentia', 'python beat detection script'],
      howTo: 'Call `beats` with `{ mediaPath }` or `{ clipId, projectPath, writeMarkers: true }`; inspect/edit markers via `studio.markers.{list,add,clear}`.',
    },
    {
      id: 'audio-wsola-fades-ducking',
      category: 'audio',
      title: 'Audio WSOLA Time-Stretch, Fades & Ducking',
      tool: 'run',
      aliases: ['wsola', 'audio fade', 'ducking', 'volume', 'pitch', 'dissolvenza audio'],
      replaces: ['ffmpeg atempo', 'sox', 'pydub'],
      howTo: 'Call `run` with `studio.clips.setSpeed(id, speed)` for pitch-preserving WSOLA or `studio.clips.update(id, { volume, audioFadeIn, audioFadeOut, audioDucking })`.',
    },
    {
      id: 'gpu-color-grading',
      category: 'color',
      title: 'Native 16-bit GPU Color Grading, LUTs & Adjustment Layers',
      tool: 'run',
      aliases: ['color grading', 'lut', 'cube', 'curves', 'color wheels', 'adjustment layer', 'colore'],
      replaces: ['ffmpeg lut3d', 'ffmpeg eq', 'davinci resolve'],
      howTo: 'Call `run` with `studio.effects.add(id, "gpu-lut" | "gpu-curves" | "gpu-color-wheels" | "gpu-levels" | "gpu-temperature", params)`.',
    },
    {
      id: 'gpu-effects-transitions',
      category: 'effects',
      title: '50+ Native WGSL GPU Effects & Cut Transitions',
      tool: 'run',
      aliases: ['gpu effects', 'effects', 'transitions', 'glow', 'blur', 'crt', 'vhs', 'chroma key', 'effetti', 'transizioni'],
      replaces: ['ffmpeg vf', 'ffmpeg xfade', 'imagemagick'],
      howTo: 'Call `run` with `studio.effects.add(clipId, "gpu-glow", { intensity: 0.6 })` or add transitions to `project.timeline.transitions`.',
    },
    {
      id: 'compositing-masks-titles',
      category: 'compositing',
      title: 'Masks, Vector Shapes, Titles, Corner Pin & Lottie',
      tool: 'run',
      aliases: ['mask', 'shape', 'title', 'text', 'lottie', 'blend mode', 'corner pin', 'maschera', 'titoli'],
      replaces: ['ffmpeg drawtext', 'ffmpeg overlay', 'after effects'],
      howTo: 'Edit `project.timeline.items` via `run` (`studio.clips.add` / `update`) with `blendMode`, `cornerPin`, `isMask: true`, `type: "text"`, or `type: "lottie"`.',
    },
    {
      id: 'keyframes-easing',
      category: 'keyframes',
      title: 'Keyframe Animation, Cubic-Bezier / Spring Easing & Expressions',
      tool: 'run',
      aliases: ['keyframe', 'keyframes', 'easy ease', 'cubic-bezier', 'spring', 'expression', 'fotogrammi chiave'],
      replaces: ['after effects keyframes', 'ffmpeg zoompan'],
      howTo: 'Call `run` with `studio.keyframes.add(clipId, property, frame, value, easing)`.',
    },
    {
      id: 'native-media-probe',
      category: 'media',
      title: 'Native Media Probe (Resolution, FPS, Codecs, Color, Audio)',
      tool: 'probe',
      aliases: ['probe', 'inspect media', 'metadata', 'codec', 'fps', 'resolution', 'metadati'],
      replaces: ['ffprobe', 'mediainfo'],
      howTo: 'Call `probe` with `{ mediaPath }` instead of running `ffprobe`.',
    },
    {
      id: 'native-frame-render',
      category: 'media',
      title: 'Native GPU Single-Frame PNG Render',
      tool: 'frame',
      aliases: ['frame', 'preview', 'screenshot', 'png', 'render frame', 'anteprima', 'fotogramma'],
      replaces: ['ffmpeg -ss -vframes 1'],
      howTo: 'Call `frame` with `{ frame, projectPath, full }` to inspect any timeline frame natively.',
    },
    {
      id: 'native-hardware-export',
      category: 'export',
      title: 'Native 10-bit Hardware Video & Audio Export',
      tool: 'export',
      aliases: ['export', 'render', 'hevc', 'h264', 'prores', '10-bit', 'p010', 'esporta'],
      replaces: ['ffmpeg', 'handbrake'],
      howTo: 'Call `export` with `{ codec: "hevc" | "h264" | "prores422" | "prores422hq", audioCodec, from, to, width, height }`.',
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
  const { entries: sdkEntries } = await loadSdkReferenceData()
  return [...guides, ...sdkEntries]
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
      return /stabilization|framing|gyroflow|horizon/.test(full)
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

export function resolveEditorCliBin() {
  const envBin = process.env.EDITOR_CLI_BIN
  if (envBin && existsSync(envBin)) return path.resolve(envBin)
  const exe = process.platform === 'win32' ? 'editor.exe' : 'editor'
  const targetRelease = path.resolve(here, '../../../../../target/release', exe)
  const targetDebug = path.resolve(here, '../../../../../target/debug', exe)
  if (existsSync(targetRelease)) return targetRelease
  if (existsSync(targetDebug)) return targetDebug
  throw new Error('Could not find native `editor` CLI binary. Build `editor-cli` or set EDITOR_CLI_BIN.')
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

function findClipInProject(doc, clipId) {
  const top = doc?.timeline?.items?.find((item) => item.id === clipId)
  if (top) return top
  for (const comp of doc?.timeline?.compositions ?? []) {
    const nested = comp?.items?.find((item) => item.id === clipId)
    if (nested) return nested
  }
  return null
}

function mapBeatTimesToFrames(timesSeconds, fps, clip) {
  if (!clip) {
    return Array.from(new Set(timesSeconds.map((t) => Math.round(t * fps)))).sort((a, b) => a - b)
  }
  const from = Number.isFinite(clip.from) ? clip.from : 0
  const duration = Number.isFinite(clip.durationInFrames) ? clip.durationInFrames : null
  const sourceFps = typeof clip.sourceFps === 'number' && clip.sourceFps > 0 ? clip.sourceFps : fps
  const sourceStartSec = (typeof clip.sourceStart === 'number' ? clip.sourceStart : 0) / sourceFps
  const speed = typeof clip.speed === 'number' && clip.speed > 0 ? clip.speed : 1
  const sourceEndSec =
    typeof clip.sourceEnd === 'number'
      ? clip.sourceEnd / sourceFps
      : duration !== null
        ? sourceStartSec + (duration / fps) * speed
        : Number.POSITIVE_INFINITY

  const mapped = new Set()
  for (const t of timesSeconds) {
    if (t < sourceStartSec - 1e-6 || t > sourceEndSec + 1e-6) continue
    const deltaSec = clip.isReversed && Number.isFinite(sourceEndSec) ? sourceEndSec - t : t - sourceStartSec
    const frame = Math.round(from + (deltaSec / speed) * fps)
    if (frame < 0) continue
    if (duration !== null && (frame < from || frame >= from + duration)) continue
    mapped.add(frame)
  }
  return [...mapped].sort((a, b) => a - b)
}

export const MCP_TOOLS = [
  {
    name: 'catalog',
    description:
      'List all native capabilities and SDK methods (Twixtor optical flow, RSMB vector motion blur, speed ramps, beat detection, Gyroflow stabilization, D-Log/D-Log M, AI shadow removal, GPU effects, keyframes, probe, frame, hardware export) with optional category, namespace, and substring filter. Check this first instead of external CLIs.',
    inputSchema: {
      type: 'object',
      properties: {
        category: {
          type: 'string',
          enum: ['all', 'retime', 'audio', 'color', 'stabilization', 'shadow', 'effects', 'compositing', 'keyframes', 'media', 'export', 'sdk'],
          description: 'Optional capability category filter (default "all")',
        },
        namespace: {
          type: 'string',
          description: 'Optional studio SDK namespace filter (e.g. "clips", "markers", "effects", "keyframes", "project", "tracks")',
        },
        filter: {
          type: 'string',
          description: 'Optional substring filter matching title, aliases/synonyms, method names, and replaced external tools (e.g. "ffmpeg", "librosa", "twixtor", "rsmb", "gyroflow")',
        },
        includeSdkMethods: {
          type: 'boolean',
          description: 'Include studio.* SDK method entries (default true)',
        },
      },
    },
  },
  {
    name: 'search',
    description:
      'Search native guides and studio SDK reference for Twixtor/Optical Flow, RSMB/Vector Blur, beat detection/BPM, speed ramps, Gyroflow, DJI D-Log/D-Log M, AI shadow removal, GPU effects, keyframes, vertical presets, and 10-bit hardware export. Empty query returns top guides.',
    inputSchema: {
      type: 'object',
      properties: {
        query: { type: 'string', description: 'Free text query, synonym, or SDK symbol (e.g., "twixtor", "rsmb", "beat", "ritmo", "gyroflow", "dlog-m"); omit or "" for top guides' },
        limit: { type: 'number', description: 'Maximum hits to return (default 8, max 20)' },
      },
    },
  },
  {
    name: 'probe',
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
    description:
      'Detect music beats and estimate BPM natively (low-band onset detector, zero Python/librosa needed) from an audio or video file or timeline clip, and optionally write sorted/deduplicated markers into project.timeline.markers.',
    inputSchema: {
      type: 'object',
      properties: {
        mediaPath: { type: 'string', description: 'Audio or video file path (optional when clipId is given)' },
        clipId: { type: 'string', description: 'Clip id in projectPath whose media should be analyzed' },
        projectPath: { type: 'string', description: 'Path to project.json (required if clipId is used or writeMarkers is true; optional if EDITOR_PROJECT is set)' },
        fps: { type: 'number', description: 'Timeline fps for frame mapping (defaults to project.metadata.fps or 30)' },
        strength: { type: 'number', description: 'Beat sensitivity 0..1 (0 = many hits, 1 = strongest hits only; default 0.5)' },
        writeMarkers: { type: 'boolean', description: 'Atomically write detected beat markers into project.timeline.markers with rotating backup' },
        labelPrefix: { type: 'string', description: 'Optional marker label prefix (default "Beat")' },
        color: { type: 'string', description: 'Optional marker color (#RGB, #RRGGBB, or oklch(...))' },
      },
    },
  },
  {
    name: 'run',
    description:
      'Inspect or mutate a native project JSON file atomically with rotating backup using the `studio` facade: Twixtor optical flow & RSMB vector motion blur (`studio.clips.setMotionBlur`), speed & speed ramps (`setSpeed`, `setSpeedCurve`), Gyroflow stabilization (`setStabilization`), DJI D-Log/D-Log M (`setInputColor`), GPU effects (`studio.effects`), markers (`studio.markers`), and keyframes (`studio.keyframes`).',
    inputSchema: {
      type: 'object',
      properties: {
        script: { type: 'string', description: 'JS snippet or arrow `(project, studio) => ...` operating on the project JSON' },
        projectPath: { type: 'string', description: 'Path to project.json (optional if EDITOR_PROJECT is set)' },
        label: { type: 'string', description: 'Short label for backup/audit trail' },
      },
      required: ['script'],
    },
  },
  {
    name: 'frame',
    description:
      'Render a single timeline frame natively via Rust GPU engine (including optical flow, RSMB vector blur, Gyroflow, D-Log M, AI shadow removal, GPU effects, and keyframes) and return PNG image content.',
    inputSchema: {
      type: 'object',
      properties: {
        frame: { type: 'number', description: 'Timeline frame index (0-based integer)' },
        projectPath: { type: 'string', description: 'Path to project.json (optional if EDITOR_PROJECT is set)' },
        full: { type: 'boolean', description: 'Keep PNG under `<projectDir>/frames/` and return file path metadata as well' },
      },
      required: ['frame'],
    },
  },
  {
    name: 'export',
    description:
      'Export a project or frame range natively via Rust hardware pipeline (HEVC Main 10 P010, H.264, ProRes 422/HQ, AAC/PCM audio) with all retiming, optical flow, vector blur, Gyroflow, D-Log M, effects, and keyframes.',
    inputSchema: {
      type: 'object',
      properties: {
        projectPath: { type: 'string', description: 'Path to project.json (optional if EDITOR_PROJECT is set)' },
        outPath: { type: 'string', description: 'Destination file path (.mp4 or .mov); defaults beside project' },
        codec: { type: 'string', enum: ['hevc', 'h264', 'prores422', 'prores422hq'] },
        audioCodec: { type: 'string', enum: ['aac', 'pcm_s16le', 'pcm_s24le', 'none'] },
        from: { type: 'number', description: 'First frame (inclusive)' },
        to: { type: 'number', description: 'End frame (exclusive)' },
        width: { type: 'number', description: 'Optional even output width' },
        height: { type: 'number', description: 'Optional even output height' },
      },
    },
  },
]

export async function handleToolCall(name, args = {}) {
  switch (name) {
    case 'catalog': {
      const category = args.category ? String(args.category).trim().toLowerCase() : 'all'
      const namespace = args.namespace ? String(args.namespace).trim().toLowerCase() : ''
      const filter = args.filter ? String(args.filter).trim().toLowerCase() : ''
      const includeSdkMethods = args.includeSdkMethods !== false

      const allCaps = builtinCapabilities()
      const { methods: allSdkMethods } = await loadSdkReferenceData()
      const categories = [...new Set([...allCaps.map((c) => c.category), 'sdk'])]

      let capabilities = category === 'sdk' ? [] : [...allCaps]
      if (category !== 'all' && category !== 'sdk') {
        capabilities = capabilities.filter((c) => c.category === category)
      }
      if (namespace) {
        capabilities = capabilities.filter((c) => {
          const hay = `${c.howTo} ${c.title} ${c.tool}`.toLowerCase()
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
        if (category !== 'all' && category !== 'sdk') {
          sdkMethods = sdkMethods.filter((m) => sdkMethodMatchesCategory(m, category))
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

      return {
        content: [
          {
            type: 'text',
            text: JSON.stringify(
              {
                categories,
                capabilities,
                sdkMethods,
                totalCapabilities: capabilities.length,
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
      const scored = corpus
        .map((entry, idx) => {
          const hayTitle = entry.title.toLowerCase()
          const hayAliases = [...(entry.aliases ?? []), ...(entry.replaces ?? [])].join(' ').toLowerCase()
          const hayText = `${hayTitle} ${hayAliases} ${entry.text.toLowerCase()}`
          let score = 0
          if (tokens.length === 0) {
            score = (entry.source === 'guide' ? 1000 : 100) - idx * 0.01
          } else {
            if (hayTitle.includes(query)) score += 20
            if (hayAliases.includes(query)) score += 18
            if (hayText.includes(query)) score += 10
            for (const tok of tokens) {
              if (hayTitle.includes(tok)) score += 6
              if (hayAliases.includes(tok)) score += 6
              if (hayText.includes(tok)) score += 2
            }
            if (score > 0 && entry.source === 'guide') score += 3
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
      if (!existsSync(absMediaPath)) {
        throw new Error(`Media file does not exist: ${absMediaPath}`)
      }
      const cli = resolveEditorCliBin()
      const { stdout } = await execFileAsync(cli, ['probe', absMediaPath], { maxBuffer: 10 * 1024 * 1024 })
      const parsed = JSON.parse(stdout)
      return { content: [{ type: 'text', text: JSON.stringify(parsed, null, 2) }] }
    }

    case 'beats': {
      const writeMarkers = Boolean(args.writeMarkers)
      const clipId = typeof args.clipId === 'string' && args.clipId.trim().length > 0 ? args.clipId.trim() : null
      const hasProjectArg = typeof args.projectPath === 'string' && args.projectPath.trim().length > 0
      const needProject = writeMarkers || clipId !== null || hasProjectArg

      let projectPath = null
      let projectDoc = null
      let clip = null

      if (needProject) {
        projectPath = await resolveProjectPath(args.projectPath)
        projectDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
        if (clipId !== null) {
          clip = findClipInProject(projectDoc, clipId)
          if (!clip) {
            throw new Error(`Clip not found in project: ${clipId}`)
          }
        }
      } else if (process.env.EDITOR_PROJECT && existsSync(path.resolve(process.env.EDITOR_PROJECT))) {
        projectPath = path.resolve(process.env.EDITOR_PROJECT)
        try {
          projectDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
        } catch {
          projectDoc = null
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

      const fps =
        typeof args.fps === 'number' && Number.isFinite(args.fps) && args.fps > 0
          ? args.fps
          : typeof projectDoc?.metadata?.fps === 'number' && Number.isFinite(projectDoc.metadata.fps) && projectDoc.metadata.fps > 0
            ? projectDoc.metadata.fps
            : DEFAULT_FPS

      const strength = args.strength === undefined ? undefined : Number(args.strength)
      if (strength !== undefined && (!Number.isFinite(strength) || strength < 0 || strength > 1)) {
        throw new Error('`beats` `strength` must be a number between 0 and 1.')
      }

      const detected = await detectBeatsFromFile(mediaPath, { strength, fps })
      const frames = mapBeatTimesToFrames(detected.timesSeconds, fps, clip)

      let markersWritten = 0
      if (writeMarkers) {
        if (!projectPath || !projectDoc) {
          projectPath = await resolveProjectPath(args.projectPath)
          projectDoc = JSON.parse(await fs.readFile(projectPath, 'utf8'))
        }
        projectDoc.timeline ??= { tracks: [], items: [], transitions: [], keyframes: [], compositions: [], markers: [] }
        projectDoc.timeline.markers ??= []
        const takenFrames = new Set(projectDoc.timeline.markers.map((m) => m.frame))
        const labelPrefix = typeof args.labelPrefix === 'string' ? args.labelPrefix.trim() : 'Beat'
        const color = typeof args.color === 'string' && args.color.trim().length > 0 ? args.color.trim() : DEFAULT_MARKER_COLOR

        for (const frame of frames) {
          if (takenFrames.has(frame)) continue
          takenFrames.add(frame)
          markersWritten += 1
          projectDoc.timeline.markers.push({
            id: crypto.randomUUID(),
            frame,
            label: labelPrefix ? `${labelPrefix} ${markersWritten}` : `Beat ${markersWritten}`,
            color,
          })
        }
        projectDoc.timeline.markers.sort(
          (a, b) => a.frame - b.frame || String(a.id).localeCompare(String(b.id)),
        )
        if (markersWritten > 0) {
          await atomicWriteProject(projectPath, `${JSON.stringify(projectDoc, null, 2)}\n`)
        }
      }

      return {
        content: [
          {
            type: 'text',
            text: JSON.stringify(
              {
                bpm: detected.bpm,
                count: detected.count,
                fps,
                timesSeconds: detected.timesSeconds,
                frames,
                markersWritten,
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
      const result = await runProjectScript(projectPath, {
        script: args.script,
        label: args.label ? String(args.label).slice(0, 120) : 'script',
      })
      return { content: [{ type: 'text', text: JSON.stringify(result, null, 2) }] }
    }

    case 'frame': {
      const projectPath = await resolveProjectPath(args.projectPath)
      const frame = Math.max(0, Math.floor(Number(args.frame ?? 0)))
      const addon = tryLoadAddon()
      const full = Boolean(args.full)
      const outDir = full ? path.join(path.dirname(projectPath), 'frames') : await fs.mkdtemp(path.join(os.tmpdir(), 'editor-mcp-frame-'))
      if (full) await fs.mkdir(outDir, { recursive: true })
      const outPath = path.join(outDir, `frame-${frame}-${Date.now()}.png`)
      try {
        if (addon?.renderProjectFrame) {
          const projectJson = await fs.readFile(projectPath, 'utf8')
          const { resolvedMedia } = resolveProjectMediaMap(projectJson, path.dirname(projectPath))
          addon.renderProjectFrame(projectJson, frame, outPath, resolvedMedia)
        } else {
          const cli = resolveEditorCliBin()
          await execFileAsync(cli, ['render', projectPath, '--frame', String(frame), '--out', outPath], {
            maxBuffer: 10 * 1024 * 1024,
          })
        }
        const bytes = await fs.readFile(outPath)
        const dim = readPngDimensions(bytes)
        const base64 = bytes.toString('base64')
        const meta = full
          ? { path: outPath, bytes: bytes.length, width: dim.width, height: dim.height, frame }
          : { bytes: bytes.length, width: dim.width, height: dim.height, frame }
        return {
          content: [
            { type: 'image', data: base64, mimeType: 'image/png' },
            { type: 'text', text: JSON.stringify(meta) },
          ],
        }
      } finally {
        if (!full) {
          await fs.rm(outDir, { recursive: true, force: true })
        }
      }
    }

    case 'export': {
      const projectPath = await resolveProjectPath(args.projectPath)
      const addon = tryLoadAddon()
      const codec = args.codec ? String(args.codec) : 'hevc'
      const ext = codec.startsWith('prores') ? '.mov' : '.mp4'
      const outPath = args.outPath
        ? path.resolve(String(args.outPath))
        : path.join(path.dirname(projectPath), 'exports', `export-${Date.now()}${ext}`)
      await fs.mkdir(path.dirname(outPath), { recursive: true })
      const started = performance.now()
      if (addon?.startExport && addon?.exportProgress) {
        const projectJson = await fs.readFile(projectPath, 'utf8')
        const { resolvedMedia, hasAudio } = resolveProjectMediaMap(projectJson, path.dirname(projectPath))
        const req = {
          projectJson,
          mediaFiles: resolvedMedia,
          outPath,
          codec,
          audioCodec: args.audioCodec ? String(args.audioCodec) : hasAudio ? 'aac' : 'none',
          overwrite: true,
        }
        if (typeof args.from === 'number') req.fromFrame = Math.floor(args.from)
        if (typeof args.to === 'number') req.toFrame = Math.floor(args.to)
        if (typeof args.width === 'number' && typeof args.height === 'number') {
          req.width = Math.floor(args.width)
          req.height = Math.floor(args.height)
        }
        const jobId = addon.startExport(req)
        let progress = addon.exportProgress(jobId)
        while (progress.status === 'running') {
          await new Promise((r) => setTimeout(r, 40))
          progress = addon.exportProgress(jobId)
        }
        if (progress.status !== 'done') {
          throw new Error(progress.error || `Export ended with status ${progress.status}`)
        }
        const st = await fs.stat(outPath)
        return {
          content: [
            {
              type: 'text',
              text: JSON.stringify(
                {
                  status: 'completed',
                  path: outPath,
                  codec,
                  bytes: st.size,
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
      if (typeof args.from === 'number') cliArgs.push('--from', String(Math.floor(args.from)))
      if (typeof args.to === 'number') cliArgs.push('--to', String(Math.floor(args.to)))
      if (typeof args.width === 'number' && typeof args.height === 'number') {
        cliArgs.push('--width', String(Math.floor(args.width)), '--height', String(Math.floor(args.height)))
      }
      const { stdout } = await execFileAsync(cli, cliArgs, { maxBuffer: 10 * 1024 * 1024 })
      const st = await fs.stat(outPath)
      return {
        content: [
          {
            type: 'text',
            text: JSON.stringify(
              {
                status: 'completed',
                path: outPath,
                codec,
                bytes: st.size,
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

    default:
      throw new Error(`Unknown MCP tool: ${name}`)
  }
}
