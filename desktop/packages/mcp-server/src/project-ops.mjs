import crypto from 'node:crypto'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import vm from 'node:vm'

const MAX_BACKUPS = 5
const MAX_SCRIPT_BYTES = 65536
const DEFAULT_MARKER_COLOR = 'oklch(0.65 0.20 250)'
const VALID_SPEED_EASES = new Set(['linear', 'smooth', 'ease-in', 'ease-out'])
const VALID_KEYFRAME_EASINGS = new Set([
  'linear',
  'ease-in',
  'ease-out',
  'ease-in-out',
  'hold',
  'cubic-bezier',
  'spring',
])
const VALID_INPUT_COLORS = new Set(['dlog-m', 'dlog', 'none'])
const SPEED_MIN = 0.1
const SPEED_MAX = 10
const RATE_STRETCHABLE_TYPES = new Set(['video', 'audio', 'composition', 'lottie', 'gif'])
let tmpCounter = 0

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

export async function atomicWriteProject(filePath, text) {
  const dir = path.dirname(filePath)
  const backupDir = path.join(dir, 'backups')
  await fs.mkdir(backupDir, { recursive: true })
  if (existsSync(filePath)) {
    const stamp = new Date().toISOString().replace(/[:.]/g, '-')
    const rand = crypto.randomBytes(3).toString('hex')
    await fs.copyFile(filePath, path.join(backupDir, `${path.basename(filePath, '.json')}.${stamp}.${rand}.json`))
    await pruneOldBackups(backupDir)
  }
  const tmpPath = path.join(dir, `.${path.basename(filePath)}.tmp.${process.pid}.${++tmpCounter}`)
  const handle = await fs.open(tmpPath, 'w', 0o644)
  try {
    await handle.writeFile(text, 'utf8')
    await handle.sync()
  } finally {
    await handle.close()
  }
  await fs.rename(tmpPath, filePath)
}

function isPlainObject(value) {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function requireClip(tl, id) {
  const item = tl.items.find((entry) => entry.id === id)
  if (!item) throw new Error(`Clip not found: ${id}`)
  return item
}

function requireVideoClip(tl, id, method) {
  const item = requireClip(tl, id)
  if (item.type !== 'video') {
    throw new Error(`${method}: clip ${id} is type "${item.type}", expected "video".`)
  }
  return item
}

function validateMotionBlurSettings(settings) {
  if (!isPlainObject(settings)) {
    throw new Error('setMotionBlur: settings must be null or an object.')
  }
  const { shutterDegrees, smoothSlowMotion, blendSlowMotion, flowDetail, flowEdges } = settings
  if (typeof shutterDegrees !== 'number' || !Number.isFinite(shutterDegrees) || shutterDegrees < 0 || shutterDegrees > 360) {
    throw new Error('setMotionBlur: shutterDegrees must be a number in 0..360.')
  }
  if (smoothSlowMotion !== undefined && blendSlowMotion !== undefined) {
    throw new Error('setMotionBlur: pass smoothSlowMotion or blendSlowMotion, not both.')
  }
  let resolvedSmooth = smoothSlowMotion
  if (blendSlowMotion !== undefined) {
    if (typeof blendSlowMotion !== 'boolean') {
      throw new Error('setMotionBlur: blendSlowMotion must be a boolean.')
    }
    resolvedSmooth = blendSlowMotion ? 'blend' : undefined
  } else if (resolvedSmooth !== undefined && resolvedSmooth !== null) {
    if (resolvedSmooth !== 'blend' && resolvedSmooth !== 'optical-flow') {
      throw new Error('setMotionBlur: smoothSlowMotion must be "blend" or "optical-flow".')
    }
  } else {
    resolvedSmooth = undefined
  }
  if ((flowDetail !== undefined || flowEdges !== undefined) && resolvedSmooth !== 'optical-flow') {
    throw new Error('setMotionBlur: flowDetail and flowEdges require smoothSlowMotion: "optical-flow".')
  }
  if (flowDetail !== undefined && flowDetail !== 'normal' && flowDetail !== 'high') {
    throw new Error('setMotionBlur: flowDetail must be "normal" or "high".')
  }
  if (flowEdges !== undefined && flowEdges !== 'mix' && flowEdges !== 'nearest') {
    throw new Error('setMotionBlur: flowEdges must be "mix" or "nearest".')
  }
  return {
    shutterDegrees,
    ...(resolvedSmooth !== undefined && { smoothSlowMotion: resolvedSmooth }),
    ...(flowDetail !== undefined && { flowDetail }),
    ...(flowEdges !== undefined && { flowEdges }),
  }
}

function validateSpeedKeys(rawKeys) {
  const keyList = Array.isArray(rawKeys) ? rawKeys : isPlainObject(rawKeys) && Array.isArray(rawKeys.keys) ? rawKeys.keys : null
  if (!keyList || keyList.length < 2) {
    throw new Error('setSpeedCurve: keys must be an array of at least 2 speed keys.')
  }
  let prevFrame = -1
  return keyList.map((entry, idx) => {
    if (!isPlainObject(entry)) {
      throw new Error(`setSpeedCurve: keys[${idx}] must be an object.`)
    }
    const { frame, speed, ease } = entry
    if (typeof frame !== 'number' || !Number.isInteger(frame) || frame < 0) {
      throw new Error(`setSpeedCurve: keys[${idx}].frame must be an integer >= 0.`)
    }
    if (idx === 0 && frame !== 0) {
      throw new Error('setSpeedCurve: keys[0].frame must be 0.')
    }
    if (frame <= prevFrame) {
      throw new Error(`setSpeedCurve: keys[${idx}].frame must be strictly increasing.`)
    }
    if (typeof speed !== 'number' || !Number.isFinite(speed) || speed < SPEED_MIN || speed > SPEED_MAX) {
      throw new Error(`setSpeedCurve: keys[${idx}].speed must be in ${SPEED_MIN}..${SPEED_MAX}.`)
    }
    if (ease !== undefined && !VALID_SPEED_EASES.has(ease)) {
      throw new Error(`setSpeedCurve: keys[${idx}].ease must be linear, smooth, ease-in, or ease-out.`)
    }
    prevFrame = frame
    return ease && ease !== 'linear' ? { frame, speed, ease } : { frame, speed }
  })
}

function validateStabilizationSettings(settings, existing) {
  if (!isPlainObject(settings)) {
    throw new Error('setStabilization: settings must be null or an object.')
  }
  const base = isPlainObject(existing) ? existing : {}
  const enabled = settings.enabled === undefined ? true : settings.enabled
  if (typeof enabled !== 'boolean') {
    throw new Error('setStabilization: enabled must be a boolean.')
  }
  const method = settings.method === undefined ? (base.method ?? 'Default') : settings.method
  if (typeof method !== 'string' || method.length === 0) {
    throw new Error('setStabilization: method must be a non-empty string.')
  }
  const numOr = (val, fallback, name) => {
    if (val === undefined) return fallback
    if (typeof val !== 'number' || !Number.isFinite(val)) {
      throw new Error(`setStabilization: ${name} must be a finite number.`)
    }
    return val
  }
  const fov = numOr(settings.fov, base.fov ?? 1.0, 'fov')
  const horizonLockPercent = numOr(settings.horizonLockPercent, base.horizonLockPercent ?? 0, 'horizonLockPercent')
  const horizonLockRoll = numOr(settings.horizonLockRoll, base.horizonLockRoll ?? 0, 'horizonLockRoll')
  const adaptiveZoomSeconds = numOr(settings.adaptiveZoomSeconds, base.adaptiveZoomSeconds ?? 4.0, 'adaptiveZoomSeconds')
  const framingX = settings.framingX !== undefined ? numOr(settings.framingX, 0, 'framingX') : base.framingX
  const framingY = settings.framingY !== undefined ? numOr(settings.framingY, 0, 'framingY') : base.framingY
  let params = isPlainObject(base.params) ? { ...base.params } : {}
  if (settings.params !== undefined) {
    if (!isPlainObject(settings.params)) {
      throw new Error('setStabilization: params must be an object.')
    }
    params = { ...params }
    for (const [k, v] of Object.entries(settings.params)) {
      if (typeof v !== 'number' && typeof v !== 'boolean') {
        throw new Error(`setStabilization: params.${k} must be a number or boolean.`)
      }
      if (typeof v === 'number' && !Number.isFinite(v)) {
        throw new Error(`setStabilization: params.${k} must be finite.`)
      }
      params[k] = v
    }
  }
  const result = {
    enabled,
    method,
    params,
    fov,
    horizonLockPercent,
    horizonLockRoll,
    adaptiveZoomSeconds,
    ...(framingX !== undefined && { framingX }),
    ...(framingY !== undefined && { framingY }),
  }
  const lensProfile = settings.lensProfile !== undefined ? settings.lensProfile : base.lensProfile
  if (lensProfile !== undefined && lensProfile !== null) {
    if (typeof lensProfile !== 'string' || lensProfile.length === 0) {
      throw new Error('setStabilization: lensProfile must be a non-empty string.')
    }
    result.lensProfile = lensProfile
  }
  return result
}

export function createStudioFacade(doc) {
  const ensureTimeline = () => {
    doc.timeline ??= { tracks: [], items: [], transitions: [], keyframes: [], compositions: [], markers: [] }
    doc.timeline.tracks ??= []
    doc.timeline.items ??= []
    doc.timeline.keyframes ??= []
    doc.timeline.markers ??= []
    return doc.timeline
  }

  return {
    project: {
      current: () => ({ id: doc.id, name: doc.name, metadata: doc.metadata }),
      setSize: (width, height) => {
        doc.metadata ??= {}
        doc.metadata.width = width
        doc.metadata.height = height
      },
      setFps: (fps) => {
        doc.metadata ??= {}
        doc.metadata.fps = fps
      },
      doc,
    },
    tracks: {
      list: () => [...ensureTimeline().tracks],
      add: (track) => {
        ensureTimeline().tracks.push(track)
        return track
      },
    },
    clips: {
      list: () => [...ensureTimeline().items],
      get: (id) => ensureTimeline().items.find((item) => item.id === id) ?? null,
      update: (id, patch) => {
        const item = requireClip(ensureTimeline(), id)
        Object.assign(item, patch)
        return item
      },
      add: (item) => {
        ensureTimeline().items.push(item)
        return item
      },
      remove: (id) => {
        const tl = ensureTimeline()
        const idx = tl.items.findIndex((entry) => entry.id === id)
        if (idx === -1) return false
        tl.items.splice(idx, 1)
        return true
      },
      setMotionBlur: (id, settings) => {
        const item = requireVideoClip(ensureTimeline(), id, 'setMotionBlur')
        if (item.isReversed) {
          throw new Error(`setMotionBlur: reversed clip ${id} cannot hold motion blur.`)
        }
        if (settings === null) {
          delete item.motionBlur
          return null
        }
        item.motionBlur = validateMotionBlurSettings(settings)
        return item.motionBlur
      },
      setSpeed: (id, speed) => {
        const item = requireClip(ensureTimeline(), id)
        if (!RATE_STRETCHABLE_TYPES.has(item.type)) {
          throw new Error(`setSpeed: clip ${id} of type "${item.type}" has no playback speed.`)
        }
        if (typeof speed !== 'number' || !Number.isFinite(speed) || speed < SPEED_MIN || speed > SPEED_MAX) {
          throw new Error(`setSpeed: speed must be a number in ${SPEED_MIN}..${SPEED_MAX}.`)
        }
        const prevSpeed = typeof item.speed === 'number' && item.speed > 0 ? item.speed : 1
        if (item.sourceStart !== undefined && item.sourceEnd !== undefined) {
          const tlFps = doc.metadata?.fps ?? 30
          const srcFps = item.sourceFps ?? tlFps
          const span = item.sourceEnd - item.sourceStart
          if (span > 0) {
            item.durationInFrames = Math.max(1, Math.round((span / speed) * (tlFps / srcFps)))
          }
        } else if (typeof item.durationInFrames === 'number' && item.durationInFrames > 0) {
          item.durationInFrames = Math.max(1, Math.round((item.durationInFrames * prevSpeed) / speed))
        }
        item.speed = speed
        delete item.speedCurve
        delete item.sourceFrameOffset
        return item
      },
      setSpeedCurve: (id, keys) => {
        const item = requireVideoClip(ensureTimeline(), id, 'setSpeedCurve')
        if (item.isReversed) {
          throw new Error(`setSpeedCurve: reversed clip ${id} cannot hold a speed curve.`)
        }
        if (keys === null) {
          delete item.speedCurve
          delete item.sourceFrameOffset
          return item
        }
        const validKeys = validateSpeedKeys(keys)
        item.speedCurve = { keys: validKeys }
        item.durationInFrames = validKeys[validKeys.length - 1].frame
        // Rust Project::parse refuses non-constant speedCurve on unmuted video audio.
        const isNonConstant = validKeys.some((k) => Math.abs(k.speed - validKeys[0].speed) > 1e-6)
        if (isNonConstant && item.embeddedAudioMuted !== true) {
          item.embeddedAudioMuted = true
        }
        return item
      },
      setStabilization: (id, settings) => {
        const item = requireVideoClip(ensureTimeline(), id, 'setStabilization')
        if (settings === null) {
          if (item.stabilization) {
            item.stabilization = { ...item.stabilization, enabled: false }
          }
          return item.stabilization ?? null
        }
        item.stabilization = validateStabilizationSettings(settings, item.stabilization)
        return item.stabilization
      },
      setInputColor: (id, colorSpace) => {
        const item = requireVideoClip(ensureTimeline(), id, 'setInputColor')
        if (colorSpace === null) {
          delete item.inputColor
          return null
        }
        if (typeof colorSpace !== 'string' || !VALID_INPUT_COLORS.has(colorSpace)) {
          throw new Error('setInputColor: colorSpace must be "dlog-m", "dlog", "none", or null.')
        }
        item.inputColor = colorSpace
        return item.inputColor
      },
    },
    effects: {
      list: (clipId) => {
        const item = requireClip(ensureTimeline(), clipId)
        return [...(item.effects ?? [])]
      },
      add: (clipId, type, params = {}) => {
        const item = requireClip(ensureTimeline(), clipId)
        if (item.type === 'audio') {
          throw new Error(`effects.add: audio clip ${clipId} cannot hold GPU effects.`)
        }
        if (typeof type !== 'string' || type.trim().length === 0) {
          throw new Error('effects.add: type must be a non-empty GPU effect id.')
        }
        if (!isPlainObject(params)) {
          throw new Error('effects.add: params must be a plain object.')
        }
        for (const [k, v] of Object.entries(params)) {
          if (typeof v !== 'number' && typeof v !== 'boolean' && typeof v !== 'string') {
            throw new Error(`effects.add: params.${k} must be a number, boolean, or string.`)
          }
          if (typeof v === 'number' && !Number.isFinite(v)) {
            throw new Error(`effects.add: params.${k} must be finite.`)
          }
        }
        item.effects ??= []
        const id = `fx-${crypto.randomUUID().slice(0, 8)}`
        item.effects.push({
          id,
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: type,
            params: { ...params },
          },
        })
        return id
      },
      remove: (clipId, effectId) => {
        const item = requireClip(ensureTimeline(), clipId)
        if (!Array.isArray(item.effects)) {
          throw new Error(`Effect not found: ${effectId}`)
        }
        const idx = item.effects.findIndex((entry) => entry.id === effectId)
        if (idx === -1) {
          throw new Error(`Effect not found: ${effectId}`)
        }
        item.effects.splice(idx, 1)
        return true
      },
    },
    markers: {
      list: () =>
        [...ensureTimeline().markers].sort(
          (a, b) => a.frame - b.frame || String(a.id).localeCompare(String(b.id)),
        ),
      add: (input) => {
        if (!isPlainObject(input)) {
          throw new Error('markers.add: input must be an object { frame, label?, color? }.')
        }
        const { frame, label, color } = input
        if (typeof frame !== 'number' || !Number.isInteger(frame) || frame < 0) {
          throw new Error('markers.add: frame must be an integer >= 0.')
        }
        if (label !== undefined && typeof label !== 'string') {
          throw new Error('markers.add: label must be a string.')
        }
        if (color !== undefined && typeof color !== 'string') {
          throw new Error('markers.add: color must be a string.')
        }
        const tl = ensureTimeline()
        const id = crypto.randomUUID()
        tl.markers.push({
          id,
          frame,
          ...(label !== undefined && { label }),
          color: color ?? DEFAULT_MARKER_COLOR,
        })
        tl.markers.sort((a, b) => a.frame - b.frame || String(a.id).localeCompare(String(b.id)))
        return id
      },
      clear: () => {
        const tl = ensureTimeline()
        const removed = tl.markers.length
        tl.markers = []
        return removed
      },
    },
    keyframes: {
      list: (clipId, property) => {
        requireClip(ensureTimeline(), clipId)
        const tl = ensureTimeline()
        const entry = tl.keyframes.find((k) => k.itemId === clipId)
        if (!entry || !Array.isArray(entry.properties)) return []
        const out = []
        for (const lane of entry.properties) {
          if (property !== undefined && lane.property !== property) continue
          for (const kf of lane.keyframes ?? []) {
            out.push({
              id: kf.id,
              property: lane.property,
              frame: kf.frame,
              value: kf.value,
              easing: kf.easing,
              ...(kf.easingConfig !== undefined && { easingConfig: kf.easingConfig }),
            })
          }
        }
        return out.sort((a, b) => a.frame - b.frame)
      },
      add: (clipId, property, frame, value, easing = 'linear', easingConfig) => {
        requireClip(ensureTimeline(), clipId)
        if (typeof property !== 'string' || property.trim().length === 0) {
          throw new Error('keyframes.add: property must be a non-empty string.')
        }
        if (typeof frame !== 'number' || !Number.isInteger(frame) || frame < 0) {
          throw new Error('keyframes.add: frame must be an integer >= 0.')
        }
        if (typeof value !== 'number' || !Number.isFinite(value)) {
          throw new Error('keyframes.add: value must be a finite number.')
        }
        if (typeof easing !== 'string' || !VALID_KEYFRAME_EASINGS.has(easing)) {
          throw new Error(`keyframes.add: unknown easing "${easing}".`)
        }
        const tl = ensureTimeline()
        let entry = tl.keyframes.find((k) => k.itemId === clipId)
        if (!entry) {
          entry = { itemId: clipId, properties: [] }
          tl.keyframes.push(entry)
        }
        entry.properties ??= []
        let lane = entry.properties.find((l) => l.property === property)
        if (!lane) {
          lane = { property, keyframes: [] }
          entry.properties.push(lane)
        }
        const id = crypto.randomUUID()
        const nextKf = {
          id,
          frame,
          value,
          easing,
          ...(easingConfig !== undefined && { easingConfig }),
        }
        const existingIdx = lane.keyframes.findIndex((kf) => kf.frame === frame)
        if (existingIdx >= 0) {
          lane.keyframes[existingIdx] = nextKf
        } else {
          lane.keyframes.push(nextKf)
          lane.keyframes.sort((a, b) => a.frame - b.frame)
        }
        return id
      },
    },
  }
}

export async function runProjectScript(projectPath, { script, label = 'script' }) {
  const started = performance.now()
  if (typeof script !== 'string' || script.trim().length === 0) {
    throw new Error('`script` must be a non-empty string.')
  }
  if (Buffer.byteLength(script, 'utf8') > MAX_SCRIPT_BYTES) {
    throw new Error(`Script exceeds ${MAX_SCRIPT_BYTES} UTF-8 bytes.`)
  }
  const beforeText = await fs.readFile(projectPath, 'utf8')
  const project = JSON.parse(beforeText)
  const studio = createStudioFacade(project)
  const sandbox = {
    project,
    studio,
    JSON,
    Math,
    Object,
    Array,
    Number,
    String,
    Boolean,
    Map,
    Set,
  }
  const context = vm.createContext(sandbox)
  let rawValue
  const trimmed = script.trim()
  const expr = trimmed.startsWith('(') || /^(async\s+)?[a-zA-Z_$][\w$]*\s*=>/.test(trimmed) || /^(async\s+)?\([^)]*\)\s*=>/.test(trimmed)
    ? `(${trimmed})(project, studio)`
    : `(() => {\n${script}\n})()`
  const evaluated = vm.runInContext(expr, context, { timeout: 5000 })
  rawValue = await Promise.resolve(evaluated)
  if (!project || typeof project !== 'object' || !project.metadata || !project.timeline) {
    throw new Error(`Script "${label}" produced invalid project structure (missing metadata or timeline).`)
  }
  const afterText = `${JSON.stringify(project, null, 2)}\n`
  const changed = afterText !== beforeText
  if (changed) {
    await atomicWriteProject(projectPath, afterText)
  }
  return {
    value: rawValue === undefined ? null : JSON.parse(JSON.stringify(rawValue)),
    saved: changed,
    undoSteps: changed ? 1 : 0,
    changes: {
      commands: changed ? [{ type: `mcp:${label}` }] : [],
      added: [],
      removed: [],
      updated: changed ? [{ kind: 'project', id: String(project.id ?? 'project'), fields: ['timeline', 'metadata'] }] : [],
      undoSteps: changed ? 1 : 0,
    },
    durationMs: Math.round(performance.now() - started),
  }
}
