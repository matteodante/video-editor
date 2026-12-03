#!/usr/bin/env node
// The UI halves of Master Plan v8 section 5.4 and D19/D23, as a check that fails (the Rust half is `cargo xtask check-boundaries`):
//
//   1. HostBridge: `@editor/ui` and `@editor/host-bridge` never reach a shell. No import of `electron` (or
//      `electron/*`), `@tauri-apps/*`, `@editor/electron-main` (the shell's own package), a Node built-in (`fs`,
//      `node:fs`, `child_process`, ...), no `require`, and none of the shell's globals (`ipcRenderer`, `ipcMain`,
//      `contextBridge`, `sharedTexture`, `window.electron*` or `window['electron*']`, `__TAURI__`). Electron is imported
//      only in `@editor/electron-main` (and app electron/ entries).
//   2. <VideoViewport/>: only the viewport's files (`packages/editor-ui/src/VideoViewport.tsx`,
//      `packages/editor-ui/src/viewport/`) touch the engine's frames: `sharedTexture`, `VideoFrame`,
//      `importExternalTexture`, the canvas's `webgpu` context, and the HostBridge's frame stream (`host.frames` /
//      `bridge.frames` / `editorHost.frames`). Quarantined `_legacy/` files and the explicit M8-retired allow-list
//      below are ratcheted down to zero as M6–M10 move remaining subsystems to Rust.
//   3. Product & legacy isolation:
//      - No file in `desktop/` imports legacy root `studio/` sources (`../studio/`, `studio/`).
//      - No file in `desktop/` imports external downstream `droneclean/`, `@dc/`, or `@droneclean/` packages.
//   4. `_legacy/` ratchet: the quarantined legacy browser-engine folder (`packages/editor-ui/src/_legacy/`) may only
//      shrink (ratchet cap updated downward in M6–M10 until it reaches 0).
//
//   node scripts/check-boundaries.mjs              # check the workspace
//   node scripts/check-boundaries.mjs --self-test  # verify the check catches every forbidden pattern
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { builtinModules } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')

/** Exact ratchet cap on files inside `packages/editor-ui/src/_legacy/` (shrinks in M6–M10 to 0). */
export const LEGACY_FILE_CAP = 258

/** Non-`_legacy/` files temporarily touching WebCodecs/WebGPU (emptied in M8b: 0 exceptions remain). */
const LEGACY_FRAME_ALLOWLIST = new Set([])

/** The source without comments; strings are kept (import specifiers are strings). */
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

/** Problems in one file, `rel` its path from the desktop folder (forward slashes). */
export function problemsIn(rel, source) {
  const code = stripComments(source)
  const problems = []
  const inUi = rel.startsWith('packages/editor-ui/')
  const inBridge = rel.startsWith('packages/host-bridge/')
  const inShell = rel.startsWith('packages/electron-main/') || rel.includes('/electron/')
  const inViewport =
    rel === 'packages/editor-ui/src/VideoViewport.tsx' ||
    rel.startsWith('packages/editor-ui/src/viewport/')
  const inLegacy = rel.startsWith('packages/editor-ui/src/_legacy/')
  for (const spec of specifiers(code)) {
    if (/^electron(\/|$)/.test(spec) && !inShell) {
      problems.push(`${rel}: imports ${spec}: Electron is imported only in @editor/electron-main (rule 1)`)
    } else if ((inUi || inBridge) && isShellModule(spec)) {
      problems.push(`${rel}: imports ${spec}: the UI reaches the system only through HostBridge (rule 1)`)
    }
  }
  if (inUi || inBridge) {
    for (const re of SHELL_GLOBALS) {
      const m = code.match(re)
      if (m) problems.push(`${rel}: uses ${m[0].trim()}: the UI reaches the system only through HostBridge (rule 1)`)
    }
  }
  if (inUi && !inViewport && !inLegacy && !LEGACY_FRAME_ALLOWLIST.has(rel)) {
    for (const [re, what] of FRAME_APIS) {
      if (re.test(code)) {
        problems.push(`${rel}: touches ${what}: only <VideoViewport/> receives and draws the engine's frames (rule 2)`)
      }
    }
  }
  return problems
}

/** Rule 3: product isolation (no external `studio/` path imports; no `droneclean/`, `@dc/`, or `@droneclean/` imports in the core editor tree). */
export function productIsolationProblemsIn(rel, source) {
  const problems = []
  for (const spec of specifiers(stripComments(source))) {
    // Path escaping out to legacy `studio/` (internal `@/studio/...` inside editor-ui is our migrated internal folder, not an external `studio/` import)
    if (/(^|\/)\.\.\/.*studio\//.test(spec) || spec.startsWith('studio/')) {
      problems.push(`${rel}: imports ${spec}: legacy external studio/ sources stay out of the core editor (rule 3)`)
    }
    if (/(^|\/)droneclean(\/|$)/.test(spec) || spec.startsWith('@dc/') || spec.startsWith('@droneclean/')) {
      problems.push(`${rel}: imports ${spec}: core desktop packages may never import external droneclean/ packages (rule 3)`)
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
  ]
  const isolationCases = [
    ['packages/editor-ui/src/Panel.tsx', "import { x } from '../../../../../../studio/src/types/timeline'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', "import { x } from '@dc/shadow/model'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', "import { x } from '@droneclean/stabilizer'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', "import { x } from '../../../../droneclean/desktop/extensions/index'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', "import { useItemsStore } from '@/features/timeline/stores/items-store'\n", 0],
    ['packages/editor-ui/src/Panel.tsx', "import { formatTime } from '@/studio/time'\n", 0],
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
  // Rule 3 over the standalone desktop workspace
  const self = fileURLToPath(import.meta.url)
  const product = sources(root).filter((file) => file !== self)
  problems.push(
    ...product.flatMap((file) =>
      productIsolationProblemsIn(path.relative(root, file).split(path.sep).join('/'), readFileSync(file, 'utf8')),
    ),
  )
  // Rule 4: _legacy/ file count ratchet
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
    `check-boundaries: ${files.length} files, UI boundaries hold; ${product.length} product files isolated (core/external + no studio/); _legacy ratchet ${legacyCount}/${LEGACY_FILE_CAP}`,
  )
}
