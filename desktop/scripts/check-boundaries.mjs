#!/usr/bin/env node
import { existsSync, lstatSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { builtinModules } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  CommentDirectiveType,
  LanguageVariant,
  SyntaxKind,
  createScanner,
} from 'typescript/unstable/ast'
import { API } from 'typescript/unstable/sync'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')

export const LEGACY_FILE_CAP = 0

const NON_ENGINE_FRAME_API_ALLOWLIST = new Map([
  ['packages/editor-ui/src/infrastructure/gpu-effects/effects-pipeline.ts', new Set(["the canvas's webgpu context"])],
  ['packages/editor-ui/src/infrastructure/gpu-transitions/transition-pipeline.ts', new Set(["the canvas's webgpu context"])],
  ['packages/editor-ui/src/infrastructure/side-work/engine-probe.ts', new Set(['VideoFrame'])],
])

const AS_ANY_ALLOWLIST = new Set([
  'packages/editor-ui/src/routeTree.gen.ts',
  'packages/editor-ui/src/app/debug/project-debug.ts',
  'packages/editor-ui/src/infrastructure/analysis/embeddings/clip-worker.ts',
])

const RAW_NETWORK_ALLOWLIST = new Set([
  'packages/editor-ui/src/infrastructure/upscale/anime4k-upscaler.ts',
  'packages/editor-ui/src/infrastructure/lottie/lottie-metadata.ts',
  'packages/editor-ui/src/shared/utils/onnx-model-cache.ts',
  'packages/editor-ui/src/features/lottie-browser/services/lottiefiles-api.ts',
  'packages/editor-ui/src/features/media-library/utils/audio-scrub-preview.ts',
  'packages/editor-ui/src/features/media-library/services/media-processor-service.ts',
  'packages/editor-ui/src/features/media-library/services/media-library-service.ts',
  'packages/editor-ui/src/features/timeline/services/waveform-cache.ts',
  'packages/editor-ui/src/features/timeline/services/gif-frame-cache.ts',
  'packages/editor-ui/src/studio/desktop/bridge.ts',
])

const OPFS_WORKER_SCRATCH_ALLOWLIST = new Set([
  'packages/editor-ui/src/features/media-library/services/frame-interpolation-service.ts',
  'packages/editor-ui/src/features/media-library/services/upscale-service.ts',
  'packages/editor-ui/src/features/media-library/workers/render-support.ts',
  'packages/editor-ui/src/features/editor/services/moss-tts-service.ts',
])

const RETIRED_OPFS_IDENTIFIERS = new Set([
  'opfsService',
  'getOpfsFileHandle',
  'getOpfsFileBlob',
  'waveformOPFSStorage',
])

const BANNED_INDEXEDDB_IDENTIFIERS = new Set([
  'indexedDB',
  'IDBFactory',
  'IDBDatabase',
  'IDBRequest',
  'IDBOpenDBRequest',
  'IDBTransaction',
  'IDBObjectStore',
  'IDBIndex',
  'IDBCursor',
  'IDBKeyRange',
  'getLegacyWaveformFromIndexedDB',
])

const NODE_BUILTINS = new Set(builtinModules)
const isShellModule = (spec) =>
  /^(electron(\/.*)?|@tauri-apps\/.*|node:.*|@editor\/electron-main(\/.*)?)$/.test(spec) ||
  NODE_BUILTINS.has(spec.split('/')[0])

const PLACEHOLDER_RE = /\b(?:TODO|FIXME|not implemented|placeholder)\b/i

const LEGACY_SYNC_EDITORIAL_MUTATORS = new Set([
  'splitItemSync',
  'trimItemStartSync',
  'trimItemEndSync',
  '_splitItem',
  '_trimItemStart',
  '_trimItemEnd',
  '_joinItems',
  '_rateStretchItem',
  '_rippleDeleteItems',
  '_closeGapAtPosition',
  '_duplicateItems',
  'rateStretchItemWithoutHistory',
  'propagateRemovedIntervalsToSyncLockedTracks',
])

const RETIRED_SESSION_DIFF_APIS = new Set([
  'commitDocDiff',
  'buildTypedCommandFromDiff',
  'buildTypedEditorCommand',
  'executeTimelineCommand',
])

function scanSourceTokens(rel, source, onToken) {
  const variant = /\.(tsx|jsx)$/.test(rel) ? LanguageVariant.JSX : LanguageVariant.Standard
  const scanner = createScanner(true, variant, source)
  let prevPos = -1
  let tok
  while ((tok = scanner.scan()) !== SyntaxKind.EndOfFile) {
    const start = scanner.getTokenStart()
    const end = scanner.getTokenEnd()
    if (end <= prevPos) break
    prevPos = end
    const value =
      tok === SyntaxKind.StringLiteral || tok === SyntaxKind.NoSubstitutionTemplateLiteral
        ? scanner.getTokenValue()
        : scanner.getTokenText()
    onToken({ kind: tok, value, start, end })
  }
  return (scanner.getCommentDirectives() ?? []).some(
    (d) => d.type === CommentDirectiveType.Ignore,
  )
}

function scanSource(rel, source) {
  const tokens = []
  const hasTsIgnore = scanSourceTokens(rel, source, (t) => tokens.push(t))
  return { tokens, hasTsIgnore }
}

const isStringTok = (t) =>
  t && (t.kind === SyntaxKind.StringLiteral || t.kind === SyntaxKind.NoSubstitutionTemplateLiteral)

function extractSpecifiers(tokens) {
  const found = []
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i]
    // import '...' / import ... from '...' / export ... from '...'
    if (t.kind === SyntaxKind.ImportKeyword || t.kind === SyntaxKind.ExportKeyword) {
      if (tokens[i + 1]?.kind === SyntaxKind.OpenParenToken && isStringTok(tokens[i + 2])) {
        found.push(tokens[i + 2].value)
        continue
      }
      if (t.kind === SyntaxKind.ImportKeyword && isStringTok(tokens[i + 1])) {
        found.push(tokens[i + 1].value)
        continue
      }
      for (let j = i + 1; j < tokens.length; j++) {
        if (tokens[j].kind === SyntaxKind.SemicolonToken) break
        if (tokens[j].kind === SyntaxKind.FromKeyword && isStringTok(tokens[j + 1])) {
          found.push(tokens[j + 1].value)
          break
        }
        if (
          (tokens[j].kind === SyntaxKind.ImportKeyword || tokens[j].kind === SyntaxKind.ExportKeyword) &&
          tokens[j].start !== t.start
        ) {
          break
        }
      }
    }
    // require('...') or process.getBuiltinModule('...')
    if (
      (t.kind === SyntaxKind.RequireKeyword ||
        (t.kind === SyntaxKind.Identifier && t.value === 'require') ||
        (t.kind === SyntaxKind.Identifier && t.value === 'getBuiltinModule')) &&
      tokens[i + 1]?.kind === SyntaxKind.OpenParenToken &&
      isStringTok(tokens[i + 2])
    ) {
      found.push(tokens[i + 2].value)
    }
  }
  return found
}

export function checkPlaceholderHandlers(rel, source, tokens) {
  if (!PLACEHOLDER_RE.test(source)) return []
  const resolvedTokens = tokens ?? scanSource(rel, source).tokens
  const problems = []
  for (let i = 0; i < resolvedTokens.length; i++) {
    const t = resolvedTokens[i]
    if (
      t.kind === SyntaxKind.Identifier &&
      /^on[A-Z]/.test(t.value) &&
      resolvedTokens[i + 1]?.kind === SyntaxKind.EqualsToken &&
      resolvedTokens[i + 2]?.kind === SyntaxKind.OpenBraceToken
    ) {
      let depth = 1
      let j = i + 3
      while (j < resolvedTokens.length && depth > 0) {
        if (resolvedTokens[j].kind === SyntaxKind.OpenBraceToken) depth++
        else if (resolvedTokens[j].kind === SyntaxKind.CloseBraceToken) depth--
        j++
      }
      const endOffset = resolvedTokens[Math.min(j - 1, resolvedTokens.length - 1)]?.end ?? t.end
      const slice = source.slice(t.start, endOffset)
      if (PLACEHOLDER_RE.test(slice)) {
        problems.push(`${rel}: placeholder comment inside handler ${t.value}: remove TODO/FIXME/not implemented placeholder`)
      }
    }
  }
  return problems
}

export function problemsIn(rel, source) {
  const { tokens, hasTsIgnore } = scanSource(rel, source)
  const problems = []
  const inUi = rel.startsWith('packages/editor-ui/')
  const inUiSrc = rel.startsWith('packages/editor-ui/src/')
  const inBridge = rel.startsWith('packages/host-bridge/')
  const inShell = rel.startsWith('packages/electron-main/') || rel.includes('/electron/')
  const inMcpServer = rel.startsWith('packages/mcp-server/')
  const inViewport =
    rel === 'packages/editor-ui/src/VideoViewport.tsx' ||
    rel.startsWith('packages/editor-ui/src/viewport/')
  const isTestFile = /\.(test|spec)\.[cm]?[jt]sx?$/.test(rel) || rel.includes('/test-') || rel.includes('test-helpers')

  for (const spec of extractSpecifiers(tokens)) {
    if (/^electron(\/|$)/.test(spec) && !inShell) {
      problems.push(`${rel}: imports ${spec}: Electron is imported only in @editor/electron-main (rule 1)`)
    } else if ((inUi || inBridge) && isShellModule(spec)) {
      problems.push(`${rel}: imports ${spec}: the UI reaches the system only through HostBridge (rule 1)`)
    } else if (inMcpServer && (spec === 'node:vm' || spec === 'vm')) {
      problems.push(`${rel}: imports ${spec}: mcp-server must execute mutations via Rust editor-cli, never node:vm`)
    } else if (
      inUiSrc &&
      !isTestFile &&
      /(?:^|\/)(?:opfs-(?:service|worker|file-access)|waveform-opfs-storage)(?:\.[cm]?[jt]sx?)?$/.test(
        spec,
      )
    ) {
      problems.push(
        `${rel}: imports retired OPFS module ${spec}: persist desktop media and caches in workspace-fs instead`,
      )
    } else if (
      inUi &&
      (/(?:^|\/)keyframes\/utils\/interpolation(?:\.[cm]?[jt]sx?)?$/.test(spec) ||
        (rel.startsWith('packages/editor-ui/src/features/keyframes/utils/') &&
          /^\.\/interpolation(?:\.[cm]?[jt]sx?)?$/.test(spec)))
    ) {
      problems.push(
        `${rel}: imports ${spec}: local TS keyframe interpolation is banned; read evaluated values from the Rust session`,
      )
    }
  }

  if (inUi && rel === 'packages/editor-ui/src/features/keyframes/utils/interpolation.ts') {
    problems.push(
      `${rel}: duplicate TS keyframe interpolation module is banned; read evaluated values from the Rust session`,
    )
  }

  if (inUi) {
    const seenInterp = new Set()
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i]
      if (
        t.kind === SyntaxKind.Identifier &&
        (t.value === 'interpolatePropertyValue' || t.value === 'interpolateBetweenKeyframes') &&
        !seenInterp.has(t.value)
      ) {
        seenInterp.add(t.value)
        problems.push(
          `${rel}: uses ${t.value}: local TS keyframe interpolation math is banned; read evaluated values from the Rust session`,
        )
      }
    }
  }

  if (inUi || inBridge) {
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i]
      if (t.kind === SyntaxKind.Identifier) {
        if (t.value === 'ipcRenderer' || t.value === 'ipcMain' || t.value === 'contextBridge' || t.value === 'sharedTexture') {
          problems.push(`${rel}: uses ${t.value}: the UI reaches the system only through HostBridge (rule 1)`)
        } else if (/^__TAURI/.test(t.value)) {
          problems.push(`${rel}: uses ${t.value}: the UI reaches the system only through HostBridge (rule 1)`)
        } else if (t.value === 'require' && tokens[i + 1]?.kind === SyntaxKind.OpenParenToken) {
          problems.push(`${rel}: uses require(: the UI reaches the system only through HostBridge (rule 1)`)
        } else if (t.value === 'window') {
          if (tokens[i + 1]?.kind === SyntaxKind.DotToken && /^electron/i.test(tokens[i + 2]?.value ?? '')) {
            problems.push(`${rel}: uses window.${tokens[i + 2].value}: the UI reaches the system only through HostBridge (rule 1)`)
          } else if (
            tokens[i + 1]?.kind === SyntaxKind.OpenBracketToken &&
            isStringTok(tokens[i + 2]) &&
            /^electron/i.test(tokens[i + 2].value)
          ) {
            problems.push(`${rel}: uses window['${tokens[i + 2].value}']: the UI reaches the system only through HostBridge (rule 1)`)
          }
        }
      } else if (t.kind === SyntaxKind.RequireKeyword && tokens[i + 1]?.kind === SyntaxKind.OpenParenToken) {
        problems.push(`${rel}: uses require(: the UI reaches the system only through HostBridge (rule 1)`)
      }
    }
  }

  if (inUi && !inViewport) {
    const allowedFrameApis = NON_ENGINE_FRAME_API_ALLOWLIST.get(rel)
    const seenFrame = new Set()
    const flagFrame = (what) => {
      if (!allowedFrameApis?.has(what) && !seenFrame.has(what)) {
        seenFrame.add(what)
        problems.push(`${rel}: touches ${what}: only <VideoViewport/> receives and draws the engine's frames (rule 2)`)
      }
    }
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i]
      if (t.kind === SyntaxKind.Identifier) {
        if (t.value === 'sharedTexture') flagFrame('sharedTexture')
        else if (t.value === 'VideoFrame') flagFrame('VideoFrame')
        else if (t.value === 'importExternalTexture') flagFrame('importExternalTexture')
        else if (
          t.value === 'getContext' &&
          tokens[i + 1]?.kind === SyntaxKind.OpenParenToken &&
          isStringTok(tokens[i + 2]) &&
          tokens[i + 2].value === 'webgpu'
        ) {
          flagFrame("the canvas's webgpu context")
        } else if (
          (t.value === 'host' || t.value === 'bridge' || t.value === 'editorHost') &&
          tokens[i + 1]?.kind === SyntaxKind.DotToken &&
          tokens[i + 2]?.value === 'frames'
        ) {
          flagFrame("the HostBridge's frame stream")
        }
      }
    }
  }

  if (inUiSrc && hasTsIgnore) {
    problems.push(`${rel}: uses @ts-ignore: fix types cleanly instead of suppressing TypeScript`)
  }

  if (inUiSrc && !isTestFile && !AS_ANY_ALLOWLIST.has(rel)) {
    for (let i = 0; i < tokens.length; i++) {
      if (tokens[i].kind === SyntaxKind.AsKeyword && tokens[i + 1]?.kind === SyntaxKind.AnyKeyword) {
        problems.push(`${rel}: uses 'as any': strengthen types instead of casting to any`)
        break
      }
    }
  }

  if (inUiSrc && !isTestFile && !RAW_NETWORK_ALLOWLIST.has(rel)) {
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i]
      const prev = tokens[i - 1]
      if (
        t.kind === SyntaxKind.Identifier &&
        t.value === 'fetch' &&
        prev?.kind !== SyntaxKind.DotToken &&
        tokens[i + 1]?.kind === SyntaxKind.OpenParenToken
      ) {
        problems.push(`${rel}: calls raw fetch(): route HTTP calls through the dedicated UI/host client`)
        break
      }
      if (
        t.kind === SyntaxKind.NewKeyword &&
        tokens[i + 1]?.kind === SyntaxKind.Identifier &&
        (tokens[i + 1].value === 'WebSocket' || tokens[i + 1].value === 'XMLHttpRequest')
      ) {
        problems.push(`${rel}: constructs ${tokens[i + 1].value}: use HostBridge instead of raw sockets/XHR`)
        break
      }
    }
  }

  if (inUiSrc && !isTestFile) {
    problems.push(...checkPlaceholderHandlers(rel, source, tokens))
    for (const t of tokens) {
      if (t.kind === SyntaxKind.Identifier && LEGACY_SYNC_EDITORIAL_MUTATORS.has(t.value)) {
        problems.push(
          `${rel}: references legacy editorial mutator ${t.value}: all editorial splits, trims, joins, rate stretches, speed curves, and sync-lock ripples must run through Rust Session`,
        )
        break
      }
    }
    for (const t of tokens) {
      if (t.kind === SyntaxKind.Identifier && RETIRED_SESSION_DIFF_APIS.has(t.value)) {
        problems.push(
          `${rel}: references retired session diff helper ${t.value}: emit typed Rust EditorCommands via submitTyped / dispatchCommand instead`,
        )
        break
      }
      if (isStringTok(t) && t.value === 'applyJsonPatch') {
        problems.push(
          `${rel}: emits legacy 'applyJsonPatch': emit typed Rust EditorCommands via submitTyped / dispatchCommand instead`,
        )
        break
      }
    }
    for (const t of tokens) {
      if (t.kind === SyntaxKind.Identifier && RETIRED_OPFS_IDENTIFIERS.has(t.value)) {
        problems.push(
          `${rel}: references retired browser OPFS API ${t.value}: persist desktop media and caches in workspace-fs instead`,
        )
        break
      }
    }
    for (const t of tokens) {
      if (t.kind === SyntaxKind.Identifier && BANNED_INDEXEDDB_IDENTIFIERS.has(t.value)) {
        problems.push(
          `${rel}: references browser IndexedDB API ${t.value}: persist desktop data in workspace-fs instead`,
        )
        break
      }
    }
    if (!OPFS_WORKER_SCRATCH_ALLOWLIST.has(rel)) {
      for (let i = 0; i < tokens.length; i++) {
        const t = tokens[i]
        const op = tokens[i + 1]
        const prop = tokens[i + 2]
        if (
          t.kind === SyntaxKind.Identifier &&
          t.value === 'storage' &&
          (op?.kind === SyntaxKind.DotToken || op?.kind === SyntaxKind.QuestionDotToken) &&
          prop?.kind === SyntaxKind.Identifier &&
          prop.value === 'getDirectory'
        ) {
          problems.push(
            `${rel}: accesses browser OPFS via storage.getDirectory: persist desktop data in workspace-fs instead`,
          )
          break
        }
      }
    }
  }

  return problems
}

export function productIsolationProblemsIn(rel, source) {
  const inVideoEditor = rel.startsWith('video-editor/')
  const inDroneClean = rel.startsWith('droneclean/')
  if (!inVideoEditor && !inDroneClean) return []
  if (!source.includes('studio') && !source.includes('droneclean') && !source.includes('@dc')) return []
  const { tokens } = scanSource(rel, source)
  const problems = []
  for (const spec of extractSpecifiers(tokens)) {
    if (/(^|\/)\.\.\/.*studio\//.test(spec) || spec.startsWith('studio/')) {
      problems.push(`${rel}: imports ${spec}: 0.1.11's root studio/ sources stay out of the v2 product (rule 3)`)
    }
    if (inVideoEditor && (/(^|\/)droneclean(\/|$)/.test(spec) || spec.startsWith('@dc/') || spec.startsWith('@droneclean/'))) {
      problems.push(`${rel}: imports ${spec}: video-editor/ may never import GPLv3 droneclean/ code (rule 3 / D19)`)
    }
  }
  return problems
}

export function findCycles(edgeMap) {
  const vis = new Map()
  const cycles = []
  function dfs(u, chain) {
    vis.set(u, 1)
    for (const v of edgeMap.get(u) ?? []) {
      if (vis.get(v) === 1) {
        const idx = chain.indexOf(v)
        cycles.push(idx >= 0 ? [...chain.slice(idx), v] : [u, v])
      } else if (!vis.get(v)) {
        dfs(v, [...chain, v])
      }
    }
    vis.set(u, 2)
  }
  for (const k of edgeMap.keys()) {
    if (!vis.get(k)) dfs(k, [k])
  }
  return cycles
}

function resolveUiImport(uiSrc, fromFile, spec) {
  let base = null
  if (spec.startsWith('@/')) {
    base = path.join(uiSrc, spec.slice(2))
  } else if (spec.startsWith('./') || spec.startsWith('../')) {
    base = path.resolve(path.dirname(fromFile), spec)
  } else {
    return null
  }
  for (const ext of ['', '.ts', '.tsx', '.js', '.jsx', '/index.ts', '/index.tsx']) {
    const cand = path.normalize(base + ext)
    if (existsSync(cand) && statSync(cand).isFile()) return cand.replace(/\\/g, '/')
  }
  return null
}

function checkTypeScriptAstGraph() {
  const problems = []
  const uiSrc = path.join(root, 'packages/editor-ui/src')
  const api = new API({ cwd: root })
  try {
    const snapshot = api.updateSnapshot({ openProject: path.join(root, 'tsconfig.ui.json') })
    const prog = snapshot.getProjects()[0]?.program
    if (!prog) return ['check-boundaries: failed to open tsconfig.ui.json program']
    const names = prog
      .getSourceFileNames()
      .filter((n) => n.replace(/\\/g, '/').includes('/packages/editor-ui/src/'))

    const runtimeEdges = new Map()
    const featOf = (p) => {
      const m = /packages\/editor-ui\/src\/features\/([^/]+)\//.exec(p.replace(/\\/g, '/'))
      return m ? m[1] : null
    }

    for (const file of names) {
      const sf = prog.getSourceFile(file)
      if (!sf) continue
      const normFile = file.replace(/\\/g, '/')
      const relFromUi = path.relative(uiSrc, normFile).replace(/\\/g, '/')
      const fromFeat = featOf(normFile)
      const isTestFile = /\.(test|spec)\.[cm]?[jt]sx?$/.test(normFile) || normFile.includes('test-helpers')
      const isDepsFile = /\/features\/[^/]+\/(?:deps|contracts)\//.test(normFile)
      const edges = new Set()
      runtimeEdges.set(normFile, edges)

      const stack = [sf]
      while (stack.length) {
        const n = stack.pop()
        if (!n) continue
        if (n.kind === SyntaxKind.ImportDeclaration || n.kind === SyntaxKind.ExportDeclaration) {
          const spec = n.moduleSpecifier?.text
          const isTypeOnly = Boolean(n.importClause?.isTypeOnly || n.isTypeOnly)
          if (spec) {
            const resolved = resolveUiImport(uiSrc, normFile, spec)
            if (resolved) {
              if (!isTypeOnly) edges.add(resolved)
              const toFeat = featOf(resolved)
              if (
                !isTestFile &&
                !isDepsFile &&
                fromFeat &&
                toFeat &&
                toFeat !== fromFeat &&
                !resolved.endsWith(`/features/${toFeat}/index.ts`)
              ) {
                problems.push(
                  `packages/editor-ui/src/${relFromUi}: imports ${spec} bypassing deps/ or index.ts`,
                )
              }
            }
          }
        }
        n.forEachChild((c) => {
          stack.push(c)
        })
      }
    }

    const cycles = findCycles(runtimeEdges)
    for (const cycle of cycles) {
      const short = cycle.map((p) => path.relative(uiSrc, p).replace(/\\/g, '/')).join(' -> ')
      problems.push(`runtime import cycle detected: ${short}`)
    }
  } finally {
    api.close()
  }
  return problems
}

function sources(dir) {
  if (!existsSync(dir)) return []
  const out = []
  for (const name of readdirSync(dir)) {
    if (['.git', 'node_modules', 'out', 'target', 'vendor', 'dist'].includes(name)) continue
    const full = path.join(dir, name)
    const st = lstatSync(full)
    if (st.isSymbolicLink()) continue
    if (st.isDirectory()) out.push(...sources(full))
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
    ['packages/editor-ui/src/infrastructure/side-work/engine-probe.ts', 'const f: VideoFrame = x\n', 0],
    ['packages/editor-ui/src/infrastructure/side-work/engine-probe.ts', 'const f: VideoFrame = x; host.frames.subscribe(f)\n', 1],
    // AST-specific cases added in PR-07
    ['packages/editor-ui/src/Panel.tsx', "const label = 'VideoFrame ipcRenderer sharedTexture'\n", 0],
    ['packages/editor-ui/src/Panel.tsx', '// @ts-ignore\nconst x = 1\n', 1],
    ['packages/editor-ui/src/Panel.tsx', 'const x = value as any\n', 1],
    ['packages/editor-ui/src/Panel.tsx', "await fetch('https://example.com')\n", 1],
    ['packages/editor-ui/src/Panel.tsx', 'const ws = new WebSocket("ws://localhost:1234")\n', 1],
    ['packages/editor-ui/src/Panel.tsx', 'const el = <button onClick={() => { /* TODO */ }} />\n', 1],
    // Local TS keyframe interpolation ban (#18)
    ['packages/editor-ui/src/Panel.tsx', "import { interpolatePropertyValue } from '@/features/keyframes/utils/interpolation'\n", 2],
    ['packages/editor-ui/src/features/keyframes/utils/interpolation.ts', 'export function interpolatePropertyValue() { return 0 }\n', 2],
    ['packages/editor-ui/src/features/keyframes/utils/helper.ts', "import { x } from './interpolation'\n", 1],
    ['packages/editor-ui/src/Panel.tsx', 'const v = interpolatePropertyValue(kfs, 10, 0)\n', 1],
    ['packages/editor-ui/src/Panel.tsx', 'function interpolateBetweenKeyframes(a, b, f) { return a }\n', 1],
    ['packages/editor-ui/src/Panel.tsx', "const note = 'interpolatePropertyValue keyframes/utils/interpolation'\n", 0],
    // Authoritative Rust editorial boundary guardrail (banned everywhere in editor-ui/src)
    ['packages/editor-ui/src/features/timeline/hooks/use-foo.ts', "import { splitItemSync } from '../stores/actions'\nsplitItemSync('a', 10)\n", 1],
    ['packages/editor-ui/src/features/timeline/hooks/use-foo.ts', 'store._trimItemStart(id, 5)\n', 1],
    ['packages/editor-ui/src/studio/sdk/namespaces/clips.ts', "import { splitItemSync } from '@/features/timeline/stores/actions'\nsplitItemSync('a', 10)\n", 1],
    ['packages/editor-ui/src/features/timeline/stores/actions/edit/split-actions.ts', 'store._splitItem(id, 10)\n', 1],
    ['packages/editor-ui/src/features/timeline/stores/items-store.ts', '_rateStretchItem(id, 0, 10, 1)\n', 1],
    // Retired commitDocDiff / applyJsonPatch guardrail (Level 3 Rust-authoritative architecture)
    ['packages/editor-ui/src/features/timeline/stores/session-store.ts', 'commitDocDiff(cmd, beforeDoc)\n', 1],
    ['packages/editor-ui/src/features/timeline/stores/session-patch.ts', 'export function buildTypedCommandFromDiff() {}\n', 1],
    ['packages/editor-ui/src/features/timeline/stores/session-projection.ts', 'export function buildTypedEditorCommand() {}\n', 1],
    ['packages/editor-ui/src/features/editor/utils/foo.ts', "dispatchCommand({ op: 'applyJsonPatch', patch_json: '{}' })\n", 1],
    ['packages/editor-ui/src/features/editor/utils/foo.ts', 'executeTimelineCommand("FOO", () => {})\n', 1],
    ['packages/editor-ui/src/features/timeline/stores/session-store.test.ts', "const op = 'applyJsonPatch'\n", 0],
    ['packages/editor-ui/src/features/media-library/services/media-library-service.ts', "import { opfsService } from './opfs-service'\nopfsService.getFile('a')\n", 2],
    ['packages/editor-ui/src/features/timeline/services/reverse-conform-service.ts', 'const root = await navigator.storage.getDirectory()\n', 1],
    ['packages/editor-ui/src/features/timeline/services/filmstrip-storage.ts', 'const ok = typeof navigator.storage?.getDirectory === "function"\n', 1],
    ['packages/editor-ui/src/features/media-library/workers/render-support.ts', 'const root = await navigator.storage.getDirectory()\n', 0],
    ['packages/editor-ui/src/features/timeline/services/gif-frame-cache.ts', 'const req = indexedDB.open("freecut")\n', 1],
    ['packages/editor-ui/src/features/timeline/services/waveform-cache.ts', 'const db = window.indexedDB\n', 1],
    ['packages/editor-ui/src/features/timeline/services/waveform-cache.ts', 'const x = await getLegacyWaveformFromIndexedDB(id)\n', 1],
    ['packages/editor-ui/src/features/timeline/services/waveform-cache.test.ts', 'const req = indexedDB.open("test"); const root = await navigator.storage.getDirectory()\n', 0],
    ['packages/editor-ui/src/features/timeline/services/waveform-cache.ts', 'const label = "indexedDB opfsService navigator.storage.getDirectory"\n', 0],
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

  const acyclic = new Map([
    ['a.ts', ['b.ts']],
    ['b.ts', ['c.ts']],
  ])
  const cyclic = new Map([
    ['a.ts', ['b.ts']],
    ['b.ts', ['a.ts']],
  ])
  if (findCycles(acyclic).length !== 0 || findCycles(cyclic).length !== 1 || LEGACY_FILE_CAP !== 0) {
    failed++
    console.error('self-test: cycle/cap check failed')
  }

  const totalCases = cases.length + isolationCases.length + 1
  if (failed) {
    console.error(`check-boundaries self-test: ${failed} of ${totalCases} cases wrong`)
    process.exit(1)
  }
  console.log(`check-boundaries self-test: ${totalCases} cases ok (TS AST + scanner)`)
}

const isEntrypoint =
  Boolean(process.argv[1]) && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)

if (isEntrypoint && process.argv.includes('--self-test')) {
  selfTest()
} else if (isEntrypoint) {
  const files = sources(path.join(root, 'packages'))
  const problems = files.flatMap((file) =>
    problemsIn(path.relative(root, file).split(path.sep).join('/'), readFileSync(file, 'utf8')),
  )
  problems.push(...checkTypeScriptAstGraph())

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
  if (legacyCount > LEGACY_FILE_CAP || existsSync(legacyDir)) {
    problems.push(`packages/editor-ui/src/_legacy/ must be deleted (${legacyCount} files, cap ${LEGACY_FILE_CAP})`)
  }
  for (const p of problems) console.error(p)
  if (problems.length) {
    console.error(`check-boundaries: ${problems.length} problem(s) in ${files.length} files`)
    process.exit(1)
  }
  console.log(
    `check-boundaries (TS AST): ${files.length} files, UI boundaries hold (0 cycles, 0 feature bypasses); ${product.length} product files isolated; _legacy ${legacyCount}/${LEGACY_FILE_CAP}`,
  )
}
