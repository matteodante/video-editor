#!/usr/bin/env node
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { builtinModules } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')

export const LEGACY_FILE_CAP = 59

const LEGACY_FRAME_ALLOWLIST = new Set([])

const NON_ENGINE_FRAME_API_ALLOWLIST = new Map([
  ['packages/editor-ui/src/infrastructure/gpu-effects/effects-pipeline.ts', new Set(["the canvas's webgpu context"])],
  ['packages/editor-ui/src/infrastructure/gpu-transitions/transition-pipeline.ts', new Set(["the canvas's webgpu context"])],
  ['packages/editor-ui/src/infrastructure/side-work/engine-probe.ts', new Set(['VideoFrame'])],
])

export function stripComments(source) {
  let out = ''
  let i = 0
  while (i < source.length) {
    const c = source[i]
    const next = source[i + 1]
    if (c === '/' && next === '/') {
      while (i < source.length && source[i] !== '\n') i++
    } else if (c === '/' && next === '*') {
      i += 2
      while (i < source.length && !(source[i] === '*' && source[i + 1] === '/')) i++
      i += 2
    } else if (c === '"' || c === "'" || c === '`') {
      const quote = c
      out += c
      i++
      while (i < source.length && source[i] !== quote) {
        if (source[i] === '\\') {
          out += source[i]
          i++
        }
        out += source[i]
        i++
      }
      out += quote
      i++
    } else {
      out += c
      i++
    }
  }
  return out
}

function specifiers(code) {
  const found = []
  for (const re of [
    /\bfrom\s*['"]([^'"]+)['"]/g,
    /\bimport\s*\(\s*['"]([^'"]+)['"]\s*\)/g,
    /\brequire\s*\(\s*['"]([^'"]+)['"]\s*\)/g,
    /^\s*import\s+['"]([^'"]+)['"]/gm,
  ]) {
    for (const m of code.matchAll(re)) found.push(m[1])
  }
  return found
}

const NODE_BUILTINS = new Set(builtinModules)
const isShellModule = (spec) =>
  /^(electron(\/.*)?|@tauri-apps\/.*|node:.*|@editor\/electron-main(\/.*)?)$/.test(spec) ||
  NODE_BUILTINS.has(spec.split('/')[0])
const SHELL_GLOBALS = [
  /\bipcRenderer\b/,
  /\bipcMain\b/,
  /\bcontextBridge\b/,
  /\bsharedTexture\b/,
  /\bwindow\s*\.\s*electron\w*/,
  /\bwindow\s*\[\s*['"`]electron\w*['"`]\s*\]/,
  /\b__TAURI\w*/,
  /\brequire\s*\(/,
]
const FRAME_APIS = [
  [/\bsharedTexture\b/, 'sharedTexture'],
  [/\bVideoFrame\b/, 'VideoFrame'],
  [/\bimportExternalTexture\b/, 'importExternalTexture'],
  [/getContext\s*\(\s*['"`]webgpu['"`]/, "the canvas's webgpu context"],
  [/\b(?:host|bridge|editorHost)\s*\.\s*frames\b/, "the HostBridge's frame stream"],
]

export function problemsIn(rel, source) {
  const code = stripComments(source)
  const problems = []
  const inUi = rel.startsWith('packages/editor-ui/')
  const inBridge = rel.startsWith('packages/host-bridge/')
  const inShell = rel.startsWith('packages/electron-main/') || rel.includes('/electron/')
  const inMcpServer = rel.startsWith('packages/mcp-server/')
  const inViewport =
    rel === 'packages/editor-ui/src/VideoViewport.tsx' ||
    rel.startsWith('packages/editor-ui/src/viewport/')
  const inLegacy = rel.startsWith('packages/editor-ui/src/_legacy/')
  for (const spec of specifiers(code)) {
    if (/^electron(\/|$)/.test(spec) && !inShell) {
      problems.push(`${rel}: imports ${spec}: Electron is imported only in @editor/electron-main (rule 1)`)
    } else if ((inUi || inBridge) && isShellModule(spec)) {
      problems.push(`${rel}: imports ${spec}: the UI reaches the system only through HostBridge (rule 1)`)
    } else if (inMcpServer && (spec === 'node:vm' || spec === 'vm')) {
      problems.push(`${rel}: imports ${spec}: mcp-server must execute mutations via Rust editor-cli, never node:vm`)
    }
  }
  if (inMcpServer && /\bgetBuiltinModule\s*\(\s*['"`](?:node:)?vm['"`]\s*\)/.test(code)) {
    problems.push(`${rel}: loads node:vm via getBuiltinModule: mcp-server must execute mutations via Rust editor-cli`)
  }
  if (inUi || inBridge) {
    for (const re of SHELL_GLOBALS) {
      const m = code.match(re)
      if (m) problems.push(`${rel}: uses ${m[0].trim()}: the UI reaches the system only through HostBridge (rule 1)`)
    }
  }
  if (inUi && !inViewport && !inLegacy && !LEGACY_FRAME_ALLOWLIST.has(rel)) {
    const allowedFrameApis = NON_ENGINE_FRAME_API_ALLOWLIST.get(rel)
    for (const [re, what] of FRAME_APIS) {
      if (re.test(code) && !allowedFrameApis?.has(what)) {
        problems.push(`${rel}: touches ${what}: only <VideoViewport/> receives and draws the engine's frames (rule 2)`)
      }
    }
  }
  return problems
}

export function productIsolationProblemsIn(rel, source) {
  const inVideoEditor = rel.startsWith('video-editor/')
  const inDroneClean = rel.startsWith('droneclean/')
  if (!inVideoEditor && !inDroneClean) return []
  const problems = []
  for (const spec of specifiers(stripComments(source))) {
    if (/(^|\/)\.\.\/.*studio\//.test(spec) || spec.startsWith('studio/')) {
      problems.push(`${rel}: imports ${spec}: 0.1.11's root studio/ sources stay out of the v2 product (rule 3)`)
    }
    if (inVideoEditor && (/(^|\/)droneclean(\/|$)/.test(spec) || spec.startsWith('@dc/') || spec.startsWith('@droneclean/'))) {
      problems.push(`${rel}: imports ${spec}: video-editor/ may never import GPLv3 droneclean/ code (rule 3 / D19)`)
    }
  }
  return problems
}

function sources(dir) {
  const out = []
  for (const name of readdirSync(dir)) {
    if (['node_modules', 'out', 'target', 'vendor', 'dist'].includes(name)) continue
    const full = path.join(dir, name)
    if (statSync(full).isDirectory()) out.push(...sources(full))
    else if (/\.(ts|tsx|js|jsx|mjs|cjs)$/.test(name)) out.push(full)
  }
  return out
}

function selfTest() {
  const cases = [
    ['packages/editor-ui/src/Panel.tsx', "import { ipcRenderer } from 'electron'\n", 2],
    ['packages/editor-ui/src/Panel.tsx', "const fs = require('node:fs')\n", 2],
    ['packages/editor-ui/src/Panel.tsx', 'window.electronAPI.open()\n', 1],
    ['packages/editor-ui/src/Panel.tsx', "import { invoke } from '@tauri-apps/api/core'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', 'const f: VideoFrame = x\n', 1],
    ['packages/editor-ui/src/Panel.tsx', "canvas.getContext('webgpu')\n", 1],
    ['packages/editor-ui/src/Panel.tsx', 'host.frames.subscribe(() => {})\n', 1],
    ['packages/editor-ui/src/Panel.tsx', 'device.importExternalTexture({ source })\n', 1],
    ['packages/host-bridge/src/index.ts', "import { app } from 'electron'\n", 1],
    ['packages/editor-ui/src/VideoViewport.tsx', "const f: VideoFrame = frame.open(); canvas.getContext('webgpu'); host.frames.subscribe(f)\n", 0],
    ['packages/editor-ui/src/viewport/ring.ts', 'const f: VideoFrame = x\n', 0],
    ['packages/electron-main/src/preload.ts', "import { contextBridge, sharedTexture } from 'electron'\n", 0],
    ['packages/editor-ui/src/Panel.tsx', '// VideoFrame and ipcRenderer in prose do not count\n/* nor sharedTexture here */\nconst a = 1\n', 0],
    ['packages/editor-ui/src/Panel.tsx', "import { VideoViewport } from './VideoViewport'\n", 0],
    ['packages/editor-ui/src/Panel.tsx', "import { exposeHostBridge } from '@editor/electron-main/preload'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', "import fs from 'fs'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', "import { spawn } from 'child_process'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', "window['electron'].open()\n", 1],
    ['packages/editor-ui/src/Panel.tsx', 'const s = host.frames; s.subscribe(f)\n', 1],
    ['packages/editor-ui/src/Panel.tsx', 'canvas.getContext(`webgpu`)\n', 1],
    ['packages/editor-ui/src/Panel.tsx', 'sharedTexture.importSharedTexture(x)\n', 2],
    ['packages/editor-ui/src/Panel.tsx', 'contextBridge.exposeInMainWorld(a, b)\n', 1],
    ['packages/editor-ui/src/Panel.tsx', "ipcMain.on('x', f)\n", 1],
    ['packages/editor-ui/src/Panel.tsx', 'window.__TAURI__.invoke(x)\n', 1],
    ['packages/host-bridge/src/index.ts', "import { readFileSync } from 'node:fs'\n", 1],
    ['packages/editor-ui/src/VideoViewport.tsx', "import { readFileSync } from 'fs'\n", 1],
    ['packages/mcp-server/src/tools.mjs', "import vm from 'node:vm'\n", 1],
    ['packages/mcp-server/src/tools.mjs', "const vm = require('vm')\n", 1],
    ['packages/mcp-server/src/tools.mjs', "const vm = await import('node:vm')\n", 1],
    ['packages/mcp-server/src/tools.mjs', "process.getBuiltinModule('node:vm')\n", 1],
    ['packages/mcp-server/src/tools.mjs', "import { execFile } from 'node:child_process'\n", 0],
    ['packages/editor-ui/src/infrastructure/gpu-effects/effects-pipeline.ts', "canvas.getContext('webgpu')\n", 0],
    ['packages/editor-ui/src/infrastructure/gpu-effects/effects-pipeline.ts', "canvas.getContext('webgpu'); sharedTexture.importSharedTexture(x)\n", 2],
    ['packages/editor-ui/src/infrastructure/gpu-transitions/transition-pipeline.ts', "canvas.getContext('webgpu')\n", 0],
    ['packages/editor-ui/src/infrastructure/gpu-transitions/transition-pipeline.ts', "canvas.getContext('webgpu'); host.frames.subscribe(f)\n", 1],
    ['packages/editor-ui/src/infrastructure/side-work/engine-probe.ts', "const f: VideoFrame = x\n", 0],
    ['packages/editor-ui/src/infrastructure/side-work/engine-probe.ts', "const f: VideoFrame = x; host.frames.subscribe(f)\n", 1],
  ]
  const isolationCases = [
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { x } from '../../../../../../studio/src/types/timeline'\n", 1],
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { x } from '@dc/shadow/model'\n", 1],
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { x } from '../../../../droneclean/desktop/extensions/index'\n", 1],
    ['droneclean/addon/scripts/build.mjs', "const m = await import('../../../studio/src/studio/sdk/index.ts')\n", 1],
    ['droneclean/desktop/extensions/index.tsx', "import { mountEditor } from '@editor/ui'\n", 0],
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { useItemsStore } from '@/features/timeline/stores/items-store'\n", 0],
    ['tools/plan-fixture.ts', "import { plan } from '../../studio/src/studio/motion-blur/plan'\n", 0],
  ]
  let failed = 0
  for (const [rel, source, expected] of isolationCases) {
    const got = productIsolationProblemsIn(rel, source).length
    if (got !== expected) {
      failed++
      console.error(`self-test: ${rel} with ${JSON.stringify(source)}: ${got} problems, expected ${expected}`)
    }
  }
  for (const [rel, source, expected] of cases) {
    const got = problemsIn(rel, source).length
    if (got !== expected) {
      failed++
      console.error(`self-test: ${rel} with ${JSON.stringify(source)}: ${got} problems, expected ${expected}`)
    }
  }
  if (failed) {
    console.error(`check-boundaries self-test: ${failed} of ${cases.length + isolationCases.length} cases wrong`)
    process.exit(1)
  }
  console.log(`check-boundaries self-test: ${cases.length + isolationCases.length} cases ok`)
}

if (process.argv.includes('--self-test')) {
  selfTest()
} else {
  const files = sources(path.join(root, 'packages'))
  const problems = files.flatMap((file) =>
    problemsIn(path.relative(root, file).split(path.sep).join('/'), readFileSync(file, 'utf8')),
  )
  const repoRoot = path.resolve(root, '..')
  const v2 = path.resolve(repoRoot, '..')
  const self = fileURLToPath(import.meta.url)
  const isMonorepo =
    !existsSync(path.join(repoRoot, '.git')) &&
    existsSync(path.join(v2, 'Cargo.toml')) &&
    existsSync(path.join(v2, 'droneclean'))
  const product = isMonorepo
    ? ['video-editor', 'droneclean'].flatMap((tree) => sources(path.join(v2, tree))).filter((file) => file !== self)
    : sources(repoRoot).filter((file) => file !== self)
  problems.push(
    ...product.flatMap((file) => {
      const rel = isMonorepo
        ? path.relative(v2, file).split(path.sep).join('/')
        : `video-editor/${path.relative(repoRoot, file).split(path.sep).join('/')}`
      return productIsolationProblemsIn(rel, readFileSync(file, 'utf8'))
    }),
  )
  const legacyDir = path.join(root, 'packages/editor-ui/src/_legacy')
  const legacyCount = sources(legacyDir).length
  if (legacyCount > LEGACY_FILE_CAP) {
    problems.push(`packages/editor-ui/src/_legacy/ has ${legacyCount} files, exceeding ratchet cap ${LEGACY_FILE_CAP} (rule 4)`)
  }
  for (const p of problems) console.error(p)
  if (problems.length) {
    console.error(`check-boundaries: ${problems.length} problem(s) in ${files.length} files`)
    process.exit(1)
  }
  console.log(
    `check-boundaries: ${files.length} files, UI boundaries hold; ${product.length} product files isolated (AGPL-3.0/GPL + no studio/); _legacy ratchet ${legacyCount}/${LEGACY_FILE_CAP}`,
  )
}
