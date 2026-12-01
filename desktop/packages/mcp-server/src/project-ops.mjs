import crypto from 'node:crypto'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import vm from 'node:vm'

const MAX_BACKUPS = 5
const MAX_SCRIPT_BYTES = 65536
let tmpCounter = 0

export async function resolveProjectPath(explicitPath, env = process.env) {
  const candidate = explicitPath ?? env.EDITOR_PROJECT ?? env.DRONECLEAN_PROJECT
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

function createStudioFacade(doc) {
  const ensureTimeline = () => {
    doc.timeline ??= { tracks: [], items: [], transitions: [], keyframes: [], compositions: [] }
    doc.timeline.tracks ??= []
    doc.timeline.items ??= []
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
        const item = ensureTimeline().items.find((entry) => entry.id === id)
        if (!item) throw new Error(`Clip not found: ${id}`)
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
