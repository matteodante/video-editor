import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { resolveProjectPath, runProjectScript } from './project-ops.mjs'

const execFileAsync = promisify(execFile)
const require = createRequire(import.meta.url)
const here = path.dirname(fileURLToPath(import.meta.url))
const PACKAGED_SDK_REF = path.resolve(here, '../sdk-reference.json')
const WORKSPACE_SDK_REF = path.resolve(here, '../../editor-ui/src/studio/sdk/reference/sdk-reference.json')
const DEFAULT_SDK_REF = existsSync(PACKAGED_SDK_REF) ? PACKAGED_SDK_REF : WORKSPACE_SDK_REF
let cachedAddon = undefined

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

function builtinGuideEntries() {
  const entries = [
    {
      title: 'Vertical Presets › TikTok & YouTube Shorts (1080x1920)',
      source: 'guide',
      location: 'guide://presets/vertical',
      text: 'Set metadata.width=1080, metadata.height=1920 (9:16) for vertical exports like TikTok and YouTube Shorts.',
    },
    {
      title: 'Export Codecs › Native Hardware Export',
      source: 'guide',
      location: 'guide://export/codecs',
      text: 'Export codecs supported natively: hevc (HEVC Main 10 P010), h264 (NV12), prores422 / prores422hq (Mac only). Audio codecs: aac, pcm_s16le, pcm_s24le, none.',
    },
  ]
  const extraRaw = process.env.EDITOR_MCP_EXTRA_GUIDES
  if (extraRaw) {
    try {
      const extra = JSON.parse(extraRaw)
      if (Array.isArray(extra)) {
        for (const item of extra) {
          if (item && typeof item.title === 'string' && typeof item.text === 'string') {
            entries.push({
              title: item.title,
              source: typeof item.source === 'string' ? item.source : 'guide',
              location: typeof item.location === 'string' ? item.location : 'guide://extra',
              text: item.text,
            })
          }
        }
      }
    } catch {
      // Ignore malformed optional host guide overrides.
    }
  }
  return entries
}

let cachedCorpus = null

async function loadSearchCorpus() {
  if (cachedCorpus) return cachedCorpus
  const entries = [...builtinGuideEntries()]
  const refPath = process.env.EDITOR_SDK_REFERENCE_PATH || DEFAULT_SDK_REF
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
          entries.push({
            title: `studio.${ns.name}.${method.name}`,
            source: 'sdk',
            location: `sdk://${ns.name}/${method.name}`,
            text: `${method.signature ?? ''} — ${method.summary ?? ''} Example: ${method.example ?? ''}`,
          })
        }
      }
    } catch {
      // Fallback to built-in guide entries if sdk-reference JSON is unavailable.
    }
  }
  cachedCorpus = entries
  return entries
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

export const MCP_TOOLS = [
  {
    name: 'search',
    description: 'Search the editor SDK reference, DJI color/Gyroflow/vertical (TikTok & YouTube Shorts) presets, and workflows.',
    inputSchema: {
      type: 'object',
      properties: {
        query: { type: 'string', description: 'Free text query or SDK symbol (e.g., "tiktok", "studio.clips.update", "dlog-m")' },
        limit: { type: 'number', description: 'Maximum hits to return (default 8, max 20)' },
      },
      required: ['query'],
    },
  },
  {
    name: 'run',
    description: 'Inspect or mutate a native project JSON file atomically with rotating backup.',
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
    description: 'Render a single timeline frame natively via Rust GPU engine and return PNG image content.',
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
    description: 'Export a project or frame range natively via Rust hardware pipeline (HEVC Main 10, H.264, ProRes).',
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
    case 'search': {
      const query = String(args.query ?? '').trim().toLowerCase()
      const limit = Math.min(20, Math.max(1, Number(args.limit ?? 8)))
      const tokens = query.split(/\s+/).filter(Boolean)
      const corpus = await loadSearchCorpus()
      const scored = corpus
        .map((entry) => {
          const hayTitle = entry.title.toLowerCase()
          const hayText = `${hayTitle} ${entry.text.toLowerCase()}`
          let score = 0
          if (query && hayTitle.includes(query)) score += 20
          if (query && hayText.includes(query)) score += 10
          for (const tok of tokens) {
            if (hayTitle.includes(tok)) score += 6
            if (hayText.includes(tok)) score += 2
          }
          return { ...entry, score }
        })
        .filter((e) => e.score > 0 || tokens.length === 0)
        .sort((a, b) => b.score - a.score)
        .slice(0, limit)
      return { content: [{ type: 'text', text: JSON.stringify({ results: scored }, null, 2) }] }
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
