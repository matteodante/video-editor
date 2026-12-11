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

const execFileAsync = promisify(execFile)
const require = createRequire(import.meta.url)
const here = path.dirname(fileURLToPath(import.meta.url))
const PACKAGED_SDK_REF = path.resolve(here, '../sdk-reference.json')
const WORKSPACE_SDK_REF = path.resolve(here, '../../editor-ui/src/studio/sdk/reference/sdk-reference.json')
const DEFAULT_SDK_REF = existsSync(PACKAGED_SDK_REF) ? PACKAGED_SDK_REF : WORKSPACE_SDK_REF
const DEFAULT_MARKER_COLOR = 'oklch(0.65 0.20 250)'
const DEFAULT_FPS = 30
const MAX_BACKUPS = 5
let cachedAddon = undefined
let cachedSdkRef = { path: null, entries: null, methods: null }
let cachedCommandCatalog = { cli: null, commands: null }

export async function resolveProjectPath(explicitPath, env = process.env) {
  const candidate = explicitPath ?? env.EDITOR_PROJECT
  if (!candidate) {
    throw new Error('No project path provided: pass projectPath or set EDITOR_PROJECT.')
  }
  const abs = path.resolve(candidate)
  if (!existsSync(abs)) {
    throw new Error(`Project file does not exist: ${abs}`)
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
  const beforeText = dryRun ? null : await fs.readFile(projectPath, 'utf8')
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
    let stdout
    try {
      const res = await execEditorCli(cli, cliArgs, { maxBuffer: 10 * 1024 * 1024 })
      stdout = res.stdout
    } catch (err) {
      throw parseCliStructuredError(err)
    }
    if (!dryRun && beforeText !== null) {
      await writeBackupSnapshot(projectPath, beforeText)
    }
    const parsed = JSON.parse(stdout)
    return {
      saved: Boolean(parsed.written),
      revision: parsed.revision,
      delta: parsed.delta,
      ...(parsed.deltas !== undefined && { deltas: parsed.deltas }),
      ...(options.label ? { label: options.label } : {}),
      durationMs: Math.round(performance.now() - started),
    }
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
      item?.embeddedAudioMuted !== true &&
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
        'speed ramp',
        'speed curve',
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
        'librosa',
      ],
      text: 'Use the native `beats` MCP tool (pass mediaPath or clipId + projectPath, optional strength 0..1, writeMarkers: true) to detect low-band music beats, estimate BPM, map timestamps to timeline frames, and write sorted markers via Rust `editor apply` into project.timeline.markers. Never shell out to librosa or python.',
    },
    {
      title: 'GPU Effects, Transitions, LUTs & Color Grading',
      source: 'guide',
      location: 'guide://effects/gpu-and-color',
      aliases: [
        'gpu effects',
        'effects',
        'transitions',
        'lut',
        'cube',
        'color grading',
        'adjustment layer',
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
        'easy ease',
        'cubic-bezier',
        'spring',
        'easing',
        'mask',
        'shape',
        'title',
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
        'ducking',
        'audioDucking',
        'volume',
        'pitch',
        'audioPitchSemitones',
        'eq',
        'mixer',
        'submix bus',
        'send',
        'automation',
        'channel mapping',
      ],
      text: 'Constant clip speed changes via studio.clips.setSpeed(id, speed) preserve pitch with native WSOLA audio stretching. Configure volume (dB), audioFadeIn/audioFadeOut (frames), audioPitchSemitones, and audioDucking directly on clips via studio.clips.update(id, patch). The track mixer is a graph of root tracks and submix buses (timeline.audioBuses): route with updateMixerStrip { stripId, outputBusId, volume, pan }, add pre- or post-fader sends with setAudioSend, draw volume/pan automation lanes with setAutomation, and split a multichannel recording onto mono or stereo tracks with mapClipChannels.',
    },
    {
      title: 'Vertical Presets › TikTok & YouTube Shorts (1080x1920)',
      source: 'guide',
      location: 'guide://presets/vertical',
      aliases: ['tiktok', 'youtube shorts', 'reels', 'vertical', '9:16', '1080x1920'],
      text: 'Set metadata.width=1080, metadata.height=1920 (9:16) via studio.project.setSize(1080, 1920) for vertical exports like TikTok, Instagram Reels, and YouTube Shorts.',
    },
    {
      title: 'Export Codecs › Native Hardware, Alpha Delivery, DNxHR, AV1 & Image Sequences',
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
      ],
      text: 'Export codecs supported natively via the `export` tool: hevc_main10 (HEVC Main 10 P010 + optional HDR PQ/HLG), h264 (NV12), prores_422 / prores_422_hq (Mac only), prores_4444 (alpha-preserving 10-bit 4:4:4:4), webm_vp9_alpha (WebM VP9 with alpha + Opus), exr_16f / exr_32f (OpenEXR RGBA image sequence + optional WAV sidecar), png_8 / png_16 (PNG RGBA image sequence), dnxhr_hq / dnxhr_hqx / dnxhr_444 (Avid DNxHR mastering), and av1 (NVENC hardware on Windows with SVT-AV1 fallback, SVT-AV1 on macOS). Alpha modes: none, straight, premultiplied. Audio codecs: aac, pcm_s16le, pcm_s24le, opus, none.',
    },
    {
      title: '3D Compositor, Lights, glTF, GPU Particles & 3D Camera Tracker',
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
        'puppet',
        'warp',
        'liquify',
      ],
      text: 'Promote layers to 3D via `run` commands `setLayer3d` and `setTransform3d`; add 1/2-node cameras (`addCamera`, `updateCamera`), lights with 2x2 PCF shadows (`addLight3d`, `updateLight3d`, `removeLight3d`), 3D nulls (`addNull3d`), watertight extrusion (`setExtrusion`), and PBR glTF 2.0 models (`addGltfModel`). Configure 3D GPU particles on a layer via `applyJsonPatch` (`metadata.particleSystem`); add ARAP/Mesh/Bezier/Liquify warps (`gpu-puppet`, `gpu-mesh-warp`, `gpu-bezier-warp`, `gpu-liquify`) via `addEffect` + `updateEffectParam`. Apply 2D, planar, mask, and pure-Rust SfM 3D camera solves via `applyPointTrack`, `applyPlanarTrack`, `applyMaskTrack`, and `applyCameraSolve`.',
    },
    {
      title: 'Multicam Editing › Audio/Timecode Sync, Live Grid & Flatten',
      source: 'guide',
      location: 'guide://editorial/multicam',
      aliases: ['multicam', 'multi-cam', 'angle', 'camera angle', 'sync', 'flatten'],
      text: 'Create synchronized multi-angle sequences via `run` with `createMulticamSequence`, record or edit angle switches with `switchMulticamAngle`, and commit the edit to standard tracks losslessly (undoable) via `flattenMulticam`.',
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
      text: 'Host crash-isolated OpenFX 1.5 and sandboxed `wasmtime` WASM video effects via `addEffect` and `updateEffectParam` (`number | boolean | string` values). Configure 8-stage mixer strip DSP and voice isolation via `setStripDsp`, `updateStripDsp`, `bypassStripDsp`, `reorderStripDsp`, and `normalizeStripLoudness`, and manage out-of-process CLAP/VST3/AU audio inserts with automatic PDC via `addAudioPlugin`, `setAudioPluginParam`, `bypassAudioPlugin`, `reorderAudioPlugins`, and `removeAudioPlugin`.',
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
      howTo: 'Call `run` with `{ command: { op: "applyJsonPatch", patchJson: JSON.stringify({ ops: [...] }) } }` updating `motionBlur` (`{ shutterDegrees: 180, smoothSlowMotion: "optical-flow", flowDetail: "high", flowEdges: "nearest" }`).',
    },
    {
      id: 'rsmb-vector-motion-blur',
      category: 'retime',
      title: 'RSMB-style Vector Motion Blur',
      tool: 'run',
      aliases: ['rsmb', 'reelsmart motion blur', 'vector motion blur', 'shutter angle'],
      replaces: ['rsmb', 'reelsmart motion blur', 'after effects pixel motion blur'],
      howTo: 'Call `run` with `{ command: { op: "applyJsonPatch", patchJson: ... } }` setting `motionBlur.shutterDegrees` (0..360 degrees; 180 = RSMB 0.5).',
    },
    {
      id: 'speed-ramps-retime',
      category: 'retime',
      title: 'Speed Ramps & Constant Retiming',
      tool: 'run',
      aliases: ['speed ramp', 'speed curve', 'retime', 'time remapping'],
      replaces: ['ffmpeg setpts', 'premiere time remapping'],
      howTo: 'Call `run` with `studio.clips.setSpeed(id, speed)` or `studio.clips.setSpeedCurve(id, [{ frame: 0, speed: 4, ease: "smooth" }, ...])`.',
    },
    {
      id: 'music-beat-detection',
      category: 'audio',
      title: 'Native Music Beat Detection & Timeline Markers',
      tool: 'beats',
      aliases: ['beats', 'beat detection', 'bpm', 'rhythm', 'tempo'],
      replaces: ['librosa', 'aubio', 'madmom', 'essentia', 'python beat detection script'],
      howTo: 'Call `beats` with `{ mediaPath }` or `{ clipId, projectPath, writeMarkers: true }`; inspect/edit markers via `studio.markers.{list,add,clear}`.',
    },
    {
      id: 'audio-wsola-fades-ducking',
      category: 'audio',
      title: 'Audio WSOLA Time-Stretch, Fades & Ducking',
      tool: 'run',
      aliases: ['wsola', 'audio fade', 'ducking', 'volume', 'pitch'],
      replaces: ['ffmpeg atempo', 'sox', 'pydub'],
      howTo: 'Call `run` with `studio.clips.setSpeed(id, speed)` for pitch-preserving WSOLA or `studio.clips.update(id, { volume, audioFadeIn, audioFadeOut, audioDucking })`.',
    },
    {
      id: 'audio-mixer-buses-automation',
      category: 'audio',
      title: 'Track Mixer: Submix Buses, Sends, Automation Lanes & Multichannel Routing',
      tool: 'run',
      aliases: ['mixer', 'submix', 'bus', 'send', 'automation', 'pan', 'channel map', 'multichannel', 'stems'],
      replaces: ['ffmpeg pan', 'ffmpeg amerge', 'ffmpeg channelsplit', 'sox remix'],
      howTo: 'Call `run` with `{ command: { op: "addAudioBus", id: "dialogue", name: "Dialogue" } }`, `{ op: "updateMixerStrip", stripId: "a1", outputBusId: "dialogue", volume: -3, pan: -0.2 }`, `{ op: "setAudioSend", stripId: "a1", busId: "verb", levelDb: -12, preFader: false }`, `{ op: "setAutomation", stripId: "a1", lane: "volume", keyframes: [{ frame: 0, value: -6 }, { frame: 48, value: 0 }] }`, or `{ op: "mapClipChannels", itemId: "cam", targets: [{ channels: [0], trackId: "boom" }, { channels: [1], trackId: "lav" }] }` (0-based source channels, one per mono track or two per stereo track).',
    },
    {
      id: 'transcript-text-cuts-captions',
      category: 'audio',
      title: 'Text-Based Editing: Cut Words, Sentences & Pauses by Transcript Times; SRT/WebVTT/ASS Captions',
      tool: 'run',
      aliases: ['transcript', 'text-based editing', 'cut words', 'remove pauses', 'filler words', 'captions', 'subtitles', 'srt', 'vtt', 'webvtt', 'ass', 'whisper'],
      replaces: ['descript', 'ffmpeg silenceremove', 'auto-editor', 'whisper.cpp', 'ffmpeg subtitles'],
      howTo: 'Call `run` with `{ command: { op: "deleteSourceRanges", itemId: "cam", ranges: [{ start: 3.5, end: 5.0 }, { start: 6.4, end: 8.0 }] } }`: ranges are seconds of the clip\'s source media (transcript word times); every part of the clip and its linked clips that plays them is removed and the gaps close, as one undoable step; add `rippleTrackIds: ["titles"]` to cut the same frames out of other tracks (captions, music) so they stay in sync. The `editor` CLI transcribes locally when the Whisper base model files are already installed (`editor transcribe <media> --models <dir> --runtime <onnxruntime library> --out <transcript.json>`; it downloads nothing), writes a transcript as the cut timeline plays it with `editor captions <project.json> --media-id <id> --transcript <transcript.json> --out <file.srt|.vtt|.ass>` and converts formats with `editor subtitles`.',
    },
    {
      id: 'gpu-color-grading',
      category: 'color',
      title: 'Native 16-bit GPU Color Grading, LUTs & Adjustment Layers',
      tool: 'run',
      aliases: ['color grading', 'lut', 'cube', 'curves', 'color wheels', 'adjustment layer'],
      replaces: ['ffmpeg lut3d', 'ffmpeg eq', 'davinci resolve'],
      howTo: 'Call `run` with `studio.effects.add(id, "gpu-lut" | "gpu-curves" | "gpu-color-wheels" | "gpu-levels" | "gpu-temperature", params)`.',
    },
    {
      id: 'gpu-effects-transitions',
      category: 'effects',
      title: '50+ Native WGSL GPU Effects & Cut Transitions',
      tool: 'run',
      aliases: ['gpu effects', 'effects', 'transitions', 'glow', 'blur', 'crt', 'vhs', 'chroma key'],
      replaces: ['ffmpeg vf', 'ffmpeg xfade', 'imagemagick'],
      howTo: 'Call `run` with `{ command: { op: "addEffect", itemId: clipId, effectId: "fx-1", kind: "gpu-glow", params: { intensity: 0.6 } } }` or `{ op: "addTransition", ... }`.',
    },
    {
      id: 'compositing-masks-titles',
      category: 'compositing',
      title: 'Masks, Vector Shapes, Titles, Corner Pin & Lottie',
      tool: 'run',
      aliases: ['mask', 'shape', 'title', 'text', 'lottie', 'blend mode', 'corner pin'],
      replaces: ['ffmpeg drawtext', 'ffmpeg overlay', 'after effects'],
      howTo: 'Edit `project.timeline.items` via `run` (`studio.clips.add` / `update`) with `blendMode`, `cornerPin`, `isMask: true`, `type: "text"`, or `type: "lottie"`.',
    },
    {
      id: 'expressions-templates',
      category: 'compositing',
      title: 'After Effects Expressions, Expression Controls & Motion Graphics Templates',
      tool: 'run',
      aliases: ['expression', 'wiggle', 'loopOut', 'sourceRectAtTime', 'expression control', 'slider control', 'color control', 'mogrt', 'motion graphics template', 'lower third'],
      replaces: ['after effects expressions', 'after effects essential graphics'],
      howTo: 'Call `run` with `{ op: "setPropertyExpression", itemId: "box", targetProperty: "width", source: "thisComp.layer(\\"title\\").sourceRectAtTime().width + 48", enabled: true }` (After Effects syntax on any property: `wiggle`, `loopOut("pingpong")`, `valueAtTime`, `linear`, `ease`, `toComp`, `comp().layer().effect()`), `{ op: "setExpressionControl", itemId: "ctrl", controlId: "accent", name: "Accent", kind: "color", value: "#ff9a1a" }` (kinds slider, point, point3d, angle, checkbox, color, layer), then `{ op: "setCompositionControls", compositionId: "lt", controls: [{ id: "name", targetItemId: "title", property: "text.text" }, { id: "accent", targetItemId: "ctrl", property: "control:color:accent" }] }` and per instance `{ op: "setCompositionControlOverride", itemId: "lowerThird1", controlId: "name", value: "Ada Lovelace" }`. `{ op: "importTemplatePackage", packageJson }` adds a template package (`editor template <project.json> --composition <id> --name <name> --out <file>` writes one).',
    },
    {
      id: 'keyframes-easing',
      category: 'keyframes',
      title: 'Keyframe Animation, Cubic-Bezier / Spring Easing & Expressions',
      tool: 'run',
      aliases: ['keyframe', 'keyframes', 'easy ease', 'cubic-bezier', 'spring', 'expression'],
      replaces: ['after effects keyframes', 'ffmpeg zoompan'],
      howTo: 'Call `run` with `{ command: { op: "setKeyframe", itemId: clipId, property, frame, value, easing } }`.',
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
      howTo: 'Call `export` with `{ codec: "hevc" | "h264" | "prores422" | "prores422hq" | "prores_4444" | "webm_vp9_alpha" | "exr_16f" | "exr_32f" | "png_8" | "png_16" | "dnxhr_hq" | "dnxhr_hqx" | "dnxhr_444" | "av1", alphaMode: "none" | "straight" | "premultiplied", audioCodec: "aac" | "pcm_s16le" | "pcm_s24le" | "opus" | "none", hdr, from, to, width, height }`.',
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
        cmd.name === 'applyJsonPatch' ||
        cmd.domain === 'effects' ||
        cmd.domain === 'mixer' ||
        cmd.domain === 'multicam'
      )
    case 'color':
    case 'retime':
    case 'stabilization':
    case 'shadow':
      return cmd.name === 'applyJsonPatch' || cmd.domain === 'effects'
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

async function loadRustCommandCatalog() {
  let cli
  try {
    cli = resolveEditorCliBin()
  } catch {
    return []
  }
  if (cachedCommandCatalog.cli === cli && Array.isArray(cachedCommandCatalog.commands)) {
    return cachedCommandCatalog.commands
  }
  try {
    const { stdout } = await execEditorCli(cli, ['catalog', '--json'], { maxBuffer: 4 * 1024 * 1024 })
    const parsed = JSON.parse(stdout)
    const commands = Array.isArray(parsed) ? parsed : Array.isArray(parsed?.commands) ? parsed.commands : []
    cachedCommandCatalog = { cli, commands }
    return commands
  } catch {
    return []
  }
}

export function resolveEditorCliBin() {
  const envBin = process.env.EDITOR_CLI_BIN
  if (envBin && existsSync(envBin)) return path.resolve(envBin)
  const exe = process.platform === 'win32' ? 'editor.exe' : 'editor'
  for (const rel of ['../../../../target', '../../../../../target', '../../../../../../../target']) {
    for (const profile of ['release', 'debug']) {
      const candidate = path.resolve(here, rel, profile, exe)
      if (existsSync(candidate)) return candidate
    }
  }
  throw new Error('Could not find native `editor` CLI binary. Build `editor-cli` or set EDITOR_CLI_BIN.')
}

function execEditorCli(cli, args, options) {
  if (process.platform === 'win32' && /\.(mjs|cjs|js)$/i.test(cli)) {
    return execFileAsync(process.execPath, [cli, ...args], options)
  }
  return execFileAsync(cli, args, options)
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
      'List all native capabilities, Rust Session commands (`editor catalog --json`), and SDK methods (Twixtor optical flow, RSMB vector motion blur, speed ramps, beat detection, Gyroflow stabilization, D-Log/D-Log M, AI shadow removal, GPU effects, keyframes, probe, frame, hardware export) with optional category, namespace, and substring filter. Check this first instead of external CLIs.',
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
            'tracking',
            'text',
            'scene3d',
            'multicam',
          ],
          description: 'Optional capability category filter (default "all")',
        },
        namespace: {
          type: 'string',
          description: 'Optional studio SDK namespace filter (e.g. "clips", "markers", "effects", "keyframes", "project", "tracks")',
        },
        filter: {
          type: 'string',
          description: 'Optional substring filter matching title, aliases/synonyms, method names, command ops, and replaced external tools (e.g. "ffmpeg", "librosa", "twixtor", "rsmb", "setTransform")',
        },
        includeSdkMethods: {
          type: 'boolean',
          description: 'Include studio.* SDK method entries (default true)',
        },
        includeCommands: {
          type: 'boolean',
          description: 'Include Rust Session command entries from `editor catalog --json` (default true)',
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
        query: { type: 'string', description: 'Free text query, synonym, or SDK symbol (e.g., "twixtor", "rsmb", "beat", "rhythm", "gyroflow", "dlog-m"); omit or "" for top guides' },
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
        writeMarkers: { type: 'boolean', description: 'Atomically write detected beat markers into project.timeline.markers via Rust `editor apply` with rotating backup' },
        baseRevision: { type: 'number', description: 'Optional expected project revision for optimistic concurrency when writeMarkers is true' },
        labelPrefix: { type: 'string', description: 'Optional marker label prefix (default "Beat")' },
        color: { type: 'string', description: 'Optional marker color (#RGB, #RRGGBB, or oklch(...))' },
      },
    },
  },
  {
    name: 'run',
    description:
      'Mutate or inspect a schema 2.1 project JSON file atomically with rotating backup via native Rust `editor apply` (`Session::apply`). Pass a typed Rust `command` object or `commands` array (see `catalog` `commands`: `addTrack`, `addLayer`, `setTransform`, `addEffect`, `setKeyframe`, `setProjectMetadata`, `applyJsonPatch`, editorial `insertEdit`, `overwriteEdit`, `rippleTrim`, `rollTrim`, `slipTrim`, `slideTrim`, etc.) and optional `baseRevision` for optimistic concurrency.',
    inputSchema: {
      type: 'object',
      properties: {
        command: { type: 'object', description: 'Typed Rust Session Command object `{ op, ... }`' },
        commands: {
          type: 'array',
          items: { type: 'object' },
          description: 'Batch array of typed Rust Session Command objects executed atomically',
        },
        baseRevision: {
          type: 'number',
          description: 'Optional expected project revision for optimistic locking (fails with REVISION_CONFLICT if stale)',
        },
        projectPath: { type: 'string', description: 'Path to schema 2.1 project.json (optional if EDITOR_PROJECT is set)' },
        label: { type: 'string', description: 'Short label for backup/audit trail' },
        dryRun: { type: 'boolean', description: 'Validate and compute delta without writing project.json or creating a backup' },
        inspect: { type: 'boolean', description: 'Read-only inspection of schema 2.1 project metadata, revision, media, and timeline' },
      },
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
      'Export a project or frame range natively via Rust pipeline (HEVC Main 10 P010/HDR, H.264, ProRes 422/HQ/4444 alpha, WebM VP9 alpha + Opus, OpenEXR 16f/32f & PNG 8/16 sequences, DNxHR HQ/HQX/444, AV1 NVENC/SVT-AV1, AAC/PCM/Opus audio) with all retiming, optical flow, vector blur, effects, and keyframes.',
    inputSchema: {
      type: 'object',
      properties: {
        projectPath: { type: 'string', description: 'Path to project.json (optional if EDITOR_PROJECT is set)' },
        outPath: {
          type: 'string',
          description: 'Destination file path (.mp4, .mov, .webm, .mxf) or sequence folder/pattern (.exr, .png); defaults beside project',
        },
        codec: {
          type: 'string',
          enum: [
            'hevc',
            'hevc_main10',
            'h264',
            'prores422',
            'prores422hq',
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
        audioCodec: { type: 'string', enum: ['aac', 'pcm_s16le', 'pcm_s24le', 'opus', 'none'] },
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
      const includeCommands = args.includeCommands !== false

      const allCaps = builtinCapabilities()
      const { methods: allSdkMethods } = await loadSdkReferenceData()
      const allCommands = includeCommands ? await loadRustCommandCatalog() : []
      const categories = [...new Set([...allCaps.map((c) => c.category), 'sdk', 'commands'])]

      let capabilities = category === 'sdk' || category === 'commands' ? [] : [...allCaps]
      if (category !== 'all' && category !== 'sdk' && category !== 'commands') {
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

      let commands = includeCommands ? [...allCommands] : []
      if (includeCommands) {
        if (category === 'sdk') {
          commands = []
        } else if (category !== 'all' && category !== 'commands') {
          commands = commands.filter((cmd) => rustCommandMatchesCategory(cmd, category))
        }
        if (namespace) {
          commands = commands.filter((cmd) => String(cmd.domain ?? '').toLowerCase() === namespace)
        }
        if (filter) {
          commands = commands.filter((cmd) => {
            const hay = `${cmd.name} ${cmd.domain} ${cmd.description}`.toLowerCase()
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
                commands,
                totalCapabilities: capabilities.length,
                totalSdkMethods: sdkMethods.length,
                totalCommands: commands.length,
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
      const { stdout } = await execEditorCli(cli, ['probe', absMediaPath], { maxBuffer: 10 * 1024 * 1024 })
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

      const detected = await detectBeatsFromFile(mediaPath, {
        strength,
        fps,
        addon: tryLoadAddon(),
        resolveEditorCliBin,
      })
      const frames = mapBeatTimesToFrames(detected.timesSeconds, fps, clip)

      let markersWritten = 0
      let revision = typeof projectDoc?.revision === 'number' ? projectDoc.revision : undefined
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
        const existingMarkers = Array.isArray(projectDoc?.timeline?.markers) ? [...projectDoc.timeline.markers] : []
        const takenFrames = new Set(existingMarkers.map((m) => m.frame))
        const labelPrefix = typeof args.labelPrefix === 'string' ? args.labelPrefix.trim() : 'Beat'
        const color = typeof args.color === 'string' && args.color.trim().length > 0 ? args.color.trim() : DEFAULT_MARKER_COLOR

        for (const frame of frames) {
          if (takenFrames.has(frame)) continue
          takenFrames.add(frame)
          markersWritten += 1
          existingMarkers.push({
            id: crypto.randomUUID(),
            frame,
            label: labelPrefix ? `${labelPrefix} ${markersWritten}` : `Beat ${markersWritten}`,
            color,
          })
        }
        existingMarkers.sort((a, b) => a.frame - b.frame || String(a.id).localeCompare(String(b.id)))
        if (markersWritten > 0) {
          const applied = await applyRustCommands(
            projectPath,
            { op: 'setMarkers', markers: existingMarkers },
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
                bpm: detected.bpm,
                count: detected.count,
                fps,
                timesSeconds: detected.timesSeconds,
                frames,
                markersWritten,
                ...(revision !== undefined && { revision }),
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
      const result = await applyRustCommands(projectPath, payload, {
        baseRevision: args.baseRevision,
        dryRun: Boolean(args.dryRun),
        label,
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
          await execEditorCli(cli, ['render', projectPath, '--frame', String(frame), '--out', outPath], {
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
      const normalizedCodec = codec.toLowerCase()
      const isSequence =
        normalizedCodec.startsWith('exr') ||
        normalizedCodec.startsWith('openexr') ||
        normalizedCodec.startsWith('png')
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
      if (addon?.startExport && addon?.exportProgress) {
        const projectJson = await fs.readFile(projectPath, 'utf8')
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
      if (typeof args.width === 'number' && typeof args.height === 'number') {
        cliArgs.push('--width', String(Math.floor(args.width)), '--height', String(Math.floor(args.height)))
      }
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

    default:
      throw new Error(`Unknown MCP tool: ${name}`)
  }
}
