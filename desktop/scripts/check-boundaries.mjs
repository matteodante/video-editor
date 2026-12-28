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
import { agentParityProblems, agentParityProblemsIn } from './agent-parity.mjs'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')

export const LEGACY_FILE_CAP = 0
export const MAX_TS_FILE_LINES = 800
export const AS_ANY_ALLOWLIST_CAP = 2
export const RAW_NETWORK_ALLOWLIST_CAP = 10
export const OPFS_WORKER_SCRATCH_ALLOWLIST_CAP = 4
export const DIRECT_MUTATOR_UI_ALLOWLIST_CAP = 16
export const DIRECT_MUTATOR_EXTENSION_ALLOWLIST_CAP = 0
export const FREECUT_LEGACY_IMPORT_ALLOWLIST_CAP = 2
export const LARGE_TS_FILE_CAPS_CAP = 68
export const LARGE_EXTENSION_FILE_CAPS_CAP = 0

const NON_ENGINE_FRAME_API_ALLOWLIST = new Map([
  ['packages/editor-ui/src/infrastructure/gpu-effects/effects-pipeline.ts', new Set(["the canvas's webgpu context"])],
  ['packages/editor-ui/src/infrastructure/gpu-transitions/transition-pipeline.ts', new Set(["the canvas's webgpu context"])],
  ['packages/editor-ui/src/infrastructure/side-work/engine-probe.ts', new Set(['VideoFrame'])],
])

const AS_ANY_ALLOWLIST = new Set([
  'packages/editor-ui/src/routeTree.gen.ts',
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
  'packages/editor-ui/src/shared/utils/moss-cache.ts',
])

const DIRECT_TIMELINE_MUTATORS = new Set(['_updateItem', '_addItems', '_removeItems', '_setItems'])

const DIRECT_MUTATOR_UI_ALLOWLIST = new Set([
  'packages/editor-ui/src/features/media-library/deps/timeline-actions-contract.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/composition-dissolve-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/composition-precomp-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/item-duplicate-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/item-link-reverse-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/item-move-delete-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/item-mutation-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/item-parenting-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/layer-style-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/motion-modifier-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/preset-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/text-motion-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/track-actions.ts',
  'packages/editor-ui/src/features/timeline/stores/actions/transform-actions.ts',
  'packages/editor-ui/src/studio/motion-blur/ui/actions.ts',
  'packages/editor-ui/src/studio/presets/batch-update.ts',
])

const DIRECT_MUTATOR_EXTENSION_ALLOWLIST = new Set([])

const FREECUT_LEGACY_IMPORT_ALLOWLIST = new Set([
  'packages/editor-ui/src/features/project-bundle/services/json-import-service.ts',
  'packages/editor-ui/src/features/project-bundle/types/bundle.ts',
])

const STALE_SDK_MCP_TERM_RE = /\b(?:costCredits|followCredits|ShadowQuote|gyroflow)\b/i

const LARGE_TS_FILE_CAPS = new Map([
  ['packages/editor-ui/src/config/hotkeys.ts', 906],
  ['packages/editor-ui/src/features/editor/components/ai-panel.tsx', 1360],
  ['packages/editor-ui/src/features/editor/components/animate-workspace/animation-preset-library.tsx', 998],
  ['packages/editor-ui/src/features/editor/components/audio-meter-panel.tsx', 1363],
  ['packages/editor-ui/src/features/editor/components/audio-meter-utils.ts', 1207],
  ['packages/editor-ui/src/features/editor/components/audio-mixer-view.tsx', 1163],
  ['packages/editor-ui/src/features/editor/components/compose-workspace/compositing-timeline.tsx', 2205],
  ['packages/editor-ui/src/features/editor/components/compose-workspace/motion-dopesheet-content.tsx', 1953],
  ['packages/editor-ui/src/features/editor/components/editor.tsx', 1108],
  ['packages/editor-ui/src/features/editor/components/media-sidebar.tsx', 1416],
  ['packages/editor-ui/src/features/editor/components/particles/particle-emitter-inspector.tsx', 851],
  ['packages/editor-ui/src/features/editor/components/preview-area.tsx', 907],
  ['packages/editor-ui/src/features/editor/components/properties-sidebar/clip-panel/index.tsx', 1271],
  ['packages/editor-ui/src/features/editor/components/properties-sidebar/clip-panel/layout-section.tsx', 897],
  ['packages/editor-ui/src/features/editor/components/properties-sidebar/transition-panel/index.tsx', 839],
  ['packages/editor-ui/src/features/editor/components/settings-dialog.tsx', 1122],
  ['packages/editor-ui/src/features/editor/components/toolbar-feature-dialogs.tsx', 1013],
  ['packages/editor-ui/src/features/editor/services/supertonic-tts-service.ts', 1134],
  ['packages/editor-ui/src/features/effects/components/effects-section.tsx', 953],
  ['packages/editor-ui/src/features/effects/components/panels/gpu-wheels-panel.tsx', 988],
  ['packages/editor-ui/src/features/export/components/export-dialog.tsx', 950],
  ['packages/editor-ui/src/features/keyframes/components/dopesheet-editor/index.tsx', 1043],
  ['packages/editor-ui/src/features/keyframes/components/value-graph-editor/index.tsx', 1312],
  ['packages/editor-ui/src/features/media-library/components/media-card.tsx', 1740],
  ['packages/editor-ui/src/features/media-library/components/media-library.tsx', 1577],
  ['packages/editor-ui/src/features/media-library/services/media-library-service.ts', 2046],
  ['packages/editor-ui/src/features/media-library/services/media-transcription-service.ts', 1168],
  ['packages/editor-ui/src/features/media-library/utils/caption-items.ts', 1001],
  ['packages/editor-ui/src/features/preview/components/gizmo-overlay.tsx', 1389],
  ['packages/editor-ui/src/features/preview/components/mask-editor-overlay.tsx', 1828],
  ['packages/editor-ui/src/features/preview/components/source-monitor.tsx', 1910],
  ['packages/editor-ui/src/features/preview/components/video-preview.tsx', 1353],
  ['packages/editor-ui/src/features/project-bundle/schemas/project-schema.ts', 845],
  ['packages/editor-ui/src/features/settings/components/hotkey-editor.tsx', 1599],
  ['packages/editor-ui/src/features/timeline/components/filler-removal-dialog.tsx', 986],
  ['packages/editor-ui/src/features/timeline/components/silence-removal-dialog.tsx', 841],
  ['packages/editor-ui/src/features/timeline/components/timeline-content.tsx', 2077],
  ['packages/editor-ui/src/features/timeline/components/timeline-header.tsx', 867],
  ['packages/editor-ui/src/features/timeline/components/timeline-item/clip-content.tsx', 968],
  ['packages/editor-ui/src/features/timeline/components/timeline-item/index.tsx', 870],
  ['packages/editor-ui/src/features/timeline/components/timeline-item/use-fade-editors.ts', 911],
  ['packages/editor-ui/src/features/timeline/components/timeline-media-drop-zone.tsx', 1122],
  ['packages/editor-ui/src/features/timeline/components/timeline-track.tsx', 1264],
  ['packages/editor-ui/src/features/timeline/components/timeline.tsx', 1036],
  ['packages/editor-ui/src/features/timeline/components/transcript-editor/transcript-editor-panel.tsx', 1349],
  ['packages/editor-ui/src/features/timeline/hooks/use-timeline-drag.ts', 1831],
  ['packages/editor-ui/src/features/timeline/hooks/use-timeline-slip-slide.ts', 1571],
  ['packages/editor-ui/src/features/timeline/hooks/use-timeline-trim.ts', 1417],
  ['packages/editor-ui/src/features/timeline/services/filmstrip-cache.ts', 2290],
  ['packages/editor-ui/src/features/timeline/services/waveform-cache.ts', 1396],
  ['packages/editor-ui/src/features/timeline/stores/keyframes-store.ts', 1339],
  ['packages/editor-ui/src/features/timeline/stores/timeline-persistence-save.ts', 886],
  ['packages/editor-ui/src/infrastructure/audio/audio-decode-cache.ts', 1214],
  ['packages/editor-ui/src/infrastructure/audio/audio-scene.ts', 806],
  ['packages/editor-ui/src/infrastructure/gpu-effects/effects-pipeline.ts', 1229],
  ['packages/editor-ui/src/infrastructure/gpu-effects/effects/color.ts', 1528],
  ['packages/editor-ui/src/infrastructure/gpu-effects/effects/distort.ts', 1713],
  ['packages/editor-ui/src/infrastructure/gpu-effects/effects/stylize.ts', 2853],
  ['packages/editor-ui/src/shared/projects/migrations/migrations.ts', 876],
  ['packages/editor-ui/src/shared/timeline/transitions/renderers/gpu.ts', 1241],
  ['packages/editor-ui/src/shared/typography/text-style-presets.ts', 849],
  ['packages/editor-ui/src/shared/utils/audio-eq.ts', 1369],
  ['packages/editor-ui/src/studio/sdk/namespaces/clips.ts', 1212],
  ['packages/editor-ui/src/studio/sdk/types.ts', 3278],
  ['packages/electron-main/src/app-shell.ts', 878],
  ['packages/electron-main/src/preload.ts', 1198],
  ['packages/electron-main/src/workspace-ipc.ts', 888],
  ['packages/host-bridge/src/index.ts', 1573],
])

const LARGE_EXTENSION_FILE_CAPS = new Map()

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

const REGEX_DISALLOWED_PREV_TOKENS = new Set([
  SyntaxKind.Identifier,
  SyntaxKind.PrivateIdentifier,
  SyntaxKind.NumericLiteral,
  SyntaxKind.BigIntLiteral,
  SyntaxKind.StringLiteral,
  SyntaxKind.NoSubstitutionTemplateLiteral,
  SyntaxKind.TemplateTail,
  SyntaxKind.RegularExpressionLiteral,
  SyntaxKind.CloseParenToken,
  SyntaxKind.CloseBracketToken,
  SyntaxKind.CloseBraceToken,
  SyntaxKind.PlusPlusToken,
  SyntaxKind.MinusMinusToken,
  SyntaxKind.ThisKeyword,
  SyntaxKind.SuperKeyword,
  SyntaxKind.TrueKeyword,
  SyntaxKind.FalseKeyword,
  SyntaxKind.NullKeyword,
])

function scanSourceTokens(rel, source, onToken) {
  const variant = /\.(tsx|jsx)$/.test(rel) ? LanguageVariant.JSX : LanguageVariant.Standard
  const scanner = createScanner(true, variant, source)
  const templateBraceDepths = []
  let prevPos = -1
  let prevKind = null
  let prevPrevKind = null
  let tok
  while ((tok = scanner.scan()) !== SyntaxKind.EndOfFile) {
    if (tok === SyntaxKind.TemplateHead) {
      templateBraceDepths.push(0)
    } else if (tok === SyntaxKind.OpenBraceToken && templateBraceDepths.length > 0) {
      templateBraceDepths[templateBraceDepths.length - 1]++
    } else if (tok === SyntaxKind.CloseBraceToken && templateBraceDepths.length > 0) {
      if (templateBraceDepths[templateBraceDepths.length - 1] === 0) {
        tok = scanner.reScanTemplateToken(false)
        if (tok === SyntaxKind.TemplateTail) templateBraceDepths.pop()
      } else {
        templateBraceDepths[templateBraceDepths.length - 1]--
      }
    } else if (
      (tok === SyntaxKind.SlashToken || tok === SyntaxKind.SlashEqualsToken) &&
      (prevKind === null ||
        (!REGEX_DISALLOWED_PREV_TOKENS.has(prevKind) &&
          !(
            prevKind === SyntaxKind.ExclamationToken &&
            prevPrevKind !== null &&
            REGEX_DISALLOWED_PREV_TOKENS.has(prevPrevKind)
          ))) &&
      !(variant === LanguageVariant.JSX && tok === SyntaxKind.SlashToken && source[scanner.getTokenStart() + 1] === '>')
    ) {
      const regexTok = scanner.tryScan(() => {
        const scanned = scanner.reScanSlashToken()
        return scanner.isUnterminated() ? null : scanned
      })
      if (regexTok !== null) tok = regexTok
    }
    const start = scanner.getTokenStart()
    const end = scanner.getTokenEnd()
    if (end <= prevPos) {
      scanner.resetTokenState(++prevPos)
      continue
    }
    prevPos = end
    prevPrevKind = prevKind
    prevKind = tok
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

const isStringOrTemplateTok = (t) =>
  isStringTok(t) ||
  (t &&
    (t.kind === SyntaxKind.TemplateHead ||
      t.kind === SyntaxKind.TemplateMiddle ||
      t.kind === SyntaxKind.TemplateTail))

export function staleSdkMcpTermProblemsIn(rel, source) {
  if (isTestSourcePath(rel)) return []
  if (
    !rel.startsWith('packages/editor-ui/src/studio/sdk/reference/') &&
    !rel.startsWith('packages/mcp-server/src/')
  ) {
    return []
  }
  const staleMatch = STALE_SDK_MCP_TERM_RE.exec(source)
  if (!staleMatch) return []
  return [
    `${rel}: contains retired SDK/MCP term '${staleMatch[0]}' (remove legacy cloud-credit/stabilizer names)`,
  ]
}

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

function isTestSourcePath(rel) {
  return /\.(test|spec)\.[cm]?[jt]sx?$/.test(rel) || rel.includes('/test-') || rel.includes('test-helpers')
}

export function countSourceLines(source) {
  if (source.length === 0) return 0
  const normalized = source.endsWith('\n') ? source.slice(0, -1) : source
  return normalized.split('\n').length
}

function hasAsAny(tokens) {
  for (let i = 0; i < tokens.length; i++) {
    if (tokens[i].kind === SyntaxKind.AsKeyword && tokens[i + 1]?.kind === SyntaxKind.AnyKeyword) {
      return true
    }
  }
  return false
}

function findRawNetworkProblem(rel, tokens) {
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i]
    const prev = tokens[i - 1]
    if (
      t.kind === SyntaxKind.Identifier &&
      t.value === 'fetch' &&
      prev?.kind !== SyntaxKind.DotToken &&
      tokens[i + 1]?.kind === SyntaxKind.OpenParenToken
    ) {
      return `${rel}: calls raw fetch(): route HTTP calls through the dedicated UI/host client`
    }
    if (
      t.kind === SyntaxKind.NewKeyword &&
      tokens[i + 1]?.kind === SyntaxKind.Identifier &&
      (tokens[i + 1].value === 'WebSocket' || tokens[i + 1].value === 'XMLHttpRequest')
    ) {
      return `${rel}: constructs ${tokens[i + 1].value}: use HostBridge instead of raw sockets/XHR`
    }
  }
  return null
}

function hasOpfsDirectoryAccess(tokens) {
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
      return true
    }
  }
  return false
}

export function findDirectTimelineMutatorCalls(tokens) {
  const hits = new Set()
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i]
    if (
      (t.kind === SyntaxKind.DotToken || t.kind === SyntaxKind.QuestionDotToken) &&
      tokens[i + 1]?.kind === SyntaxKind.Identifier &&
      DIRECT_TIMELINE_MUTATORS.has(tokens[i + 1].value) &&
      tokens[i + 2]?.kind === SyntaxKind.OpenParenToken
    ) {
      hits.add(tokens[i + 1].value)
    } else if (
      t.kind === SyntaxKind.OpenBracketToken &&
      isStringTok(tokens[i + 1]) &&
      DIRECT_TIMELINE_MUTATORS.has(tokens[i + 1].value) &&
      tokens[i + 2]?.kind === SyntaxKind.CloseBracketToken &&
      tokens[i + 3]?.kind === SyntaxKind.OpenParenToken
    ) {
      hits.add(tokens[i + 1].value)
    }
  }
  return [...hits]
}

export function lineCountProblemsIn(rel, source, caps = LARGE_TS_FILE_CAPS, maxLines = MAX_TS_FILE_LINES) {
  if (!/\.(ts|tsx)$/.test(rel) || rel.endsWith('.d.ts') || isTestSourcePath(rel) || rel.endsWith('/routeTree.gen.ts')) {
    return []
  }
  const lines = countSourceLines(source)
  const limit = caps.get(rel) ?? maxLines
  if (lines > limit) {
    return [`${rel}: ${lines} lines exceeds cap ${limit} (max ${maxLines} for new files; split into smaller modules)`]
  }
  return []
}

export function staleLineCapProblems(
  caps,
  capLimit,
  fileLineCounts,
  label,
  maxLines = MAX_TS_FILE_LINES,
  { checkShrunk = true } = {},
) {
  const problems = []
  if (caps.size > capLimit) {
    problems.push(`${label}: has ${caps.size} entries, exceeding frozen cap ${capLimit}`)
  }
  for (const [rel, recordedLimit] of caps) {
    if (recordedLimit <= maxLines) {
      problems.push(`${label}: entry ${rel} has cap ${recordedLimit} <= ${maxLines}; remove it`)
      continue
    }
    const actual = fileLineCounts.get(rel)
    if (actual === undefined) {
      problems.push(`${label}: stale entry ${rel} no longer exists; remove it and lower ${label}_CAP`)
    } else if (checkShrunk && actual <= maxLines) {
      problems.push(`${label}: stale entry ${rel} is now ${actual} lines (<= ${maxLines}); remove it and lower ${label}_CAP`)
    }
  }
  return problems
}

export function checkAllowlistCapAndEntries(allowlist, cap, label, fileSources, triggersGuard) {
  const problems = []
  if (allowlist.size > cap) {
    problems.push(`${label}: has ${allowlist.size} entries, exceeding frozen cap ${cap}`)
  }
  if (!fileSources) return problems
  for (const rel of allowlist) {
    const source = fileSources.get(rel)
    if (source === undefined) {
      problems.push(`${label}: stale entry ${rel} no longer exists; remove it and lower ${label}_CAP`)
    } else if (triggersGuard && !triggersGuard(rel, source)) {
      problems.push(`${label}: stale entry ${rel} no longer triggers guard; remove it and lower ${label}_CAP`)
    }
  }
  return problems
}

export function problemsIn(rel, source) {
  const { tokens, hasTsIgnore } = scanSource(rel, source)
  const problems = []
  const inUi = rel.startsWith('packages/editor-ui/')
  const inUiSrc = rel.startsWith('packages/editor-ui/src/')
  const inExtensions = /^[^/]+\/desktop\/extensions\//.test(rel)
  const inBridge = rel.startsWith('packages/host-bridge/')
  const inShell = rel.startsWith('packages/electron-main/') || rel.includes('/electron/')
  const inMcpServer = rel.startsWith('packages/mcp-server/')
  const inViewport =
    rel === 'packages/editor-ui/src/VideoViewport.tsx' ||
    rel.startsWith('packages/editor-ui/src/viewport/')
  const isTestFile = isTestSourcePath(rel)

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

  if (inUiSrc && !isTestFile && !AS_ANY_ALLOWLIST.has(rel) && hasAsAny(tokens)) {
    problems.push(`${rel}: uses 'as any': strengthen types instead of casting to any`)
  }

  if (inUiSrc && !isTestFile && !RAW_NETWORK_ALLOWLIST.has(rel)) {
    const netProblem = findRawNetworkProblem(rel, tokens)
    if (netProblem) problems.push(netProblem)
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
      if (isStringTok(t) && (t.value === 'applyJsonPatch' || t.value === 'upsertItems')) {
        problems.push(
          `${rel}: emits retired '${t.value}': emit typed Rust EditorCommands (insertItems/patchItems) via submitTyped / dispatchCommand instead`,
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
    if (!OPFS_WORKER_SCRATCH_ALLOWLIST.has(rel) && hasOpfsDirectoryAccess(tokens)) {
      problems.push(
        `${rel}: accesses browser OPFS via storage.getDirectory: persist desktop data in workspace-fs instead`,
      )
    }
    if (
      !FREECUT_LEGACY_IMPORT_ALLOWLIST.has(rel) &&
      tokens.some((t) => isStringOrTemplateTok(t) && t.value.toLowerCase().includes('.freecut.'))
    ) {
      problems.push(
        `${rel}: leaks '.freecut.' filename literal outside FREECUT_LEGACY_IMPORT_ALLOWLIST`,
      )
    }
  }

  problems.push(...staleSdkMcpTermProblemsIn(rel, source))

  if ((inUiSrc || inExtensions) && !isTestFile) {
    const allowed = inUiSrc ? DIRECT_MUTATOR_UI_ALLOWLIST : DIRECT_MUTATOR_EXTENSION_ALLOWLIST
    if (!allowed.has(rel)) {
      for (const mutator of findDirectTimelineMutatorCalls(tokens)) {
        problems.push(
          `${rel}: calls direct timeline store mutator .${mutator}(): dispatch a typed Rust EditorCommand instead`,
        )
      }
    }
  }

  return problems
}

export function productIsolationProblemsIn(rel, source, hosts = ['host-app']) {
  const inVideoEditor = rel.startsWith('video-editor/')
  if (!inVideoEditor && !hosts.includes(rel.split('/')[0])) return []
  if (!source.includes('studio') && !source.includes('@dc') && !hosts.some(name => source.includes(name))) return []
  const { tokens } = scanSource(rel, source)
  const problems = []
  for (const spec of extractSpecifiers(tokens)) {
    if (/(^|\/)\.\.\/.*studio\//.test(spec) || spec.startsWith('studio/')) {
      problems.push(`${rel}: imports ${spec}: 0.1.11's root studio/ sources stay out of the v2 product (rule 3)`)
    }
    if (inVideoEditor && (spec.startsWith('@dc/') || hosts.some(name =>
      spec.split('/').includes(name) || spec.startsWith(`@${name}/`)))) {
      problems.push(`${rel}: imports ${spec}: the editor may never import host application code (rule 3)`)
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

export function globToRegex(glob) {
  let re = '^'
  for (let i = 0; i < glob.length; i++) {
    const ch = glob[i]
    if (ch === '*') {
      if (glob[i + 1] === '*') {
        if (glob[i + 2] === '/') {
          re += '(?:.*/)?'
          i += 2
        } else {
          re += '.*'
          i += 1
        }
      } else {
        re += '[^/]*'
      }
    } else if ('\\^$.|+?()[]{}'.includes(ch)) {
      re += `\\${ch}`
    } else {
      re += ch
    }
  }
  return new RegExp(`${re}$`)
}

export function resolveImportMetaGlobPatterns(fromRel, patterns, allRelFiles) {
  const positive = []
  const negative = []
  for (const raw of patterns) {
    const isNeg = raw.startsWith('!')
    const pat = isNeg ? raw.slice(1) : raw
    let normalized = null
    if (pat.startsWith('@/')) {
      normalized = path.posix.normalize(pat.slice(2))
    } else if (pat.startsWith('./') || pat.startsWith('../')) {
      normalized = path.posix.normalize(path.posix.join(path.posix.dirname(fromRel), pat))
    }
    if (!normalized || normalized.startsWith('..')) continue
    const re = globToRegex(normalized)
    if (isNeg) negative.push(re)
    else positive.push(re)
  }
  if (positive.length === 0) return []
  return allRelFiles.filter((rel) => positive.some((re) => re.test(rel)) && !negative.some((re) => re.test(rel)))
}

export function findOrphanFiles(candidates, edgeMap, roots) {
  const visited = new Set()
  const queue = []
  for (const r of roots) {
    if (!visited.has(r)) {
      visited.add(r)
      queue.push(r)
    }
  }
  for (let i = 0; i < queue.length; i++) {
    const cur = queue[i]
    for (const next of edgeMap.get(cur) ?? []) {
      if (!visited.has(next)) {
        visited.add(next)
        queue.push(next)
      }
    }
  }
  const orphans = []
  for (const file of candidates) {
    if (!visited.has(file)) orphans.push(file)
  }
  orphans.sort()
  return orphans
}

export function checkKnipConfigData(knip, pathExists, knownDeps) {
  const problems = []
  for (const entry of knip.ignore ?? []) {
    if (entry.includes('*')) {
      const base = entry.split('*')[0].replace(/\/+$/, '')
      if (base && !pathExists(base)) {
        problems.push(`knip.json: ignore glob '${entry}' points to missing directory '${base}'`)
      }
    } else if (!pathExists(entry)) {
      problems.push(`knip.json: stale ignore entry '${entry}' does not exist`)
    }
  }
  for (const dep of knip.ignoreDependencies ?? []) {
    if (!knownDeps.has(dep)) {
      problems.push(`knip.json: stale ignoreDependencies entry '${dep}' is not declared in any workspace package.json`)
    }
  }
  return problems
}

function collectWorkspaceDeps(desktopRoot) {
  const deps = new Set()
  const readPkg = (pkgPath) => {
    if (!existsSync(pkgPath)) return
    const pkg = JSON.parse(readFileSync(pkgPath, 'utf8'))
    for (const field of ['dependencies', 'devDependencies', 'peerDependencies', 'overrides']) {
      for (const name of Object.keys(pkg[field] ?? {})) deps.add(name)
    }
  }
  readPkg(path.join(desktopRoot, 'package.json'))
  for (const group of ['packages', 'apps']) {
    const dir = path.join(desktopRoot, group)
    if (!existsSync(dir)) continue
    for (const name of readdirSync(dir)) {
      readPkg(path.join(dir, name, 'package.json'))
    }
  }
  return deps
}

function loadKnipConfig(desktopRoot) {
  const knipPath = path.join(desktopRoot, 'knip.json')
  if (!existsSync(knipPath)) return { ignore: [], ignoreDependencies: [] }
  return JSON.parse(readFileSync(knipPath, 'utf8'))
}

function resolveUiImport(uiSrc, fromFile, spec) {
  const cleanSpec = spec.replace(/\?.*$/, '')
  let base = null
  if (cleanSpec.startsWith('@/')) {
    base = path.join(uiSrc, cleanSpec.slice(2))
  } else if (cleanSpec.startsWith('./') || cleanSpec.startsWith('../')) {
    base = path.resolve(path.dirname(fromFile), cleanSpec)
  } else {
    return null
  }
  const bases = [base]
  if (/\.jsx?$/.test(base)) bases.push(base.replace(/\.jsx?$/, ''))
  for (const b of bases) {
    for (const ext of ['', '.ts', '.tsx', '.js', '.jsx', '/index.ts', '/index.tsx']) {
      const cand = path.normalize(b + ext)
      if (existsSync(cand) && statSync(cand).isFile()) return cand.replace(/\\/g, '/')
    }
  }
  return null
}

function relWithin(baseDir, filePath) {
  const rel = path.relative(baseDir, filePath).replace(/\\/g, '/')
  if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) return null
  return rel
}

function checkTypeScriptAstGraph(knip) {
  const problems = []
  const uiSrc = path.join(root, 'packages/editor-ui/src')
  const api = new API({ cwd: root })
  try {
    const snapshot = api.updateSnapshot({ openProject: path.join(root, 'tsconfig.ui.json') })
    const prog = snapshot.getProjects()[0]?.program
    if (!prog) return ['check-boundaries: failed to open tsconfig.ui.json program']
    problems.push(...agentParityProblemsIn(prog, root))
    const entries = prog
      .getSourceFileNames()
      .map((orig) => ({ orig, norm: orig.replace(/\\/g, '/'), relFromUi: relWithin(uiSrc, orig) }))
      .filter((entry) => entry.relFromUi !== null)
    const allUiTsRel = entries
      .filter((e) => /\.(ts|tsx)$/.test(e.relFromUi) && !e.relFromUi.endsWith('.d.ts'))
      .map((e) => e.relFromUi)

    const runtimeEdges = new Map()
    const reachEdges = new Map()
    const nonTestCandidates = new Set()
    const testUiFiles = new Set()
    const featOf = (relFromUi) => {
      const m = /^features\/([^/]+)\//.exec(relFromUi)
      return m ? m[1] : null
    }

    for (const { orig, norm, relFromUi } of entries) {
      const sf = prog.getSourceFile(orig)
      if (!sf) continue
      const fromFeat = featOf(relFromUi)
      const isTestFile = isTestSourcePath(relFromUi)
      const isDepsFile = /^features\/[^/]+\/(?:deps|contracts)\//.test(relFromUi)
      const isTsSource = /\.(ts|tsx)$/.test(relFromUi) && !relFromUi.endsWith('.d.ts')
      if (isTsSource) {
        if (isTestFile) testUiFiles.add(relFromUi)
        else nonTestCandidates.add(relFromUi)
      }
      const rtEdges = new Set()
      const allEdges = new Set()
      runtimeEdges.set(relFromUi, rtEdges)
      reachEdges.set(relFromUi, allEdges)

      const addResolvedEdge = (spec, isRuntimeImport, checkFeatureBoundary) => {
        const resolved = resolveUiImport(uiSrc, norm, spec)
        if (!resolved) return
        const resolvedRel = relWithin(uiSrc, resolved)
        if (!resolvedRel) return
        allEdges.add(resolvedRel)
        if (isRuntimeImport) rtEdges.add(resolvedRel)
        if (checkFeatureBoundary) {
          const toFeat = featOf(resolvedRel)
          if (
            !isTestFile &&
            !isDepsFile &&
            fromFeat &&
            toFeat &&
            toFeat !== fromFeat &&
            resolvedRel !== `features/${toFeat}/index.ts`
          ) {
            problems.push(`packages/editor-ui/src/${relFromUi}: imports ${spec} bypassing deps/ or index.ts`)
          }
        }
      }

      const stack = [sf]
      while (stack.length) {
        const n = stack.pop()
        if (!n) continue
        if (n.kind === SyntaxKind.ImportDeclaration || n.kind === SyntaxKind.ExportDeclaration) {
          const spec = n.moduleSpecifier?.text
          const isTypeOnly = Boolean(n.importClause?.isTypeOnly || n.isTypeOnly)
          if (spec) addResolvedEdge(spec, !isTypeOnly, true)
        } else if (n.kind === SyntaxKind.CallExpression) {
          if (
            n.expression?.kind === SyntaxKind.ImportKeyword &&
            (n.arguments?.[0]?.kind === SyntaxKind.StringLiteral ||
              n.arguments?.[0]?.kind === SyntaxKind.NoSubstitutionTemplateLiteral)
          ) {
            addResolvedEdge(n.arguments[0].text, false, false)
          } else if (
            n.expression?.kind === SyntaxKind.PropertyAccessExpression &&
            n.expression.name?.text === 'glob' &&
            n.expression.expression?.kind === SyntaxKind.MetaProperty
          ) {
            const arg0 = n.arguments?.[0]
            const patterns = []
            if (arg0?.kind === SyntaxKind.StringLiteral || arg0?.kind === SyntaxKind.NoSubstitutionTemplateLiteral) {
              patterns.push(arg0.text)
            } else if (arg0?.kind === SyntaxKind.ArrayLiteralExpression) {
              for (const el of arg0.elements ?? []) {
                if (el.kind === SyntaxKind.StringLiteral || el.kind === SyntaxKind.NoSubstitutionTemplateLiteral) {
                  patterns.push(el.text)
                }
              }
            }
            for (const matched of resolveImportMetaGlobPatterns(relFromUi, patterns, allUiTsRel)) {
              allEdges.add(matched)
            }
          }
        } else if (n.kind === SyntaxKind.NewExpression) {
          if (
            n.expression?.kind === SyntaxKind.Identifier &&
            n.expression.text === 'URL' &&
            (n.arguments?.[0]?.kind === SyntaxKind.StringLiteral ||
              n.arguments?.[0]?.kind === SyntaxKind.NoSubstitutionTemplateLiteral)
          ) {
            addResolvedEdge(n.arguments[0].text, false, false)
          }
        } else if (n.kind === SyntaxKind.ImportType) {
          const spec = n.argument?.literal?.text
          if (spec) addResolvedEdge(spec, false, false)
        }
        n.forEachChild((c) => {
          stack.push(c)
        })
      }
    }

    const cycles = findCycles(runtimeEdges)
    for (const cycle of cycles) {
      problems.push(`runtime import cycle detected: ${cycle.join(' -> ')}`)
    }

    const knipIgnoreRegexes = (knip.ignore ?? []).map((entry) => globToRegex(entry))
    const isKnipIgnored = (relFromUi) => {
      const fullRel = `packages/editor-ui/src/${relFromUi}`
      return knipIgnoreRegexes.some((re) => re.test(fullRel))
    }
    const orphanRoots = new Set(testUiFiles)
    for (const relFromUi of allUiTsRel) {
      if (
        relFromUi === 'main.tsx' ||
        relFromUi === 'bootstrap.ts' ||
        relFromUi === 'index.ts' ||
        relFromUi.startsWith('studio/') ||
        isKnipIgnored(relFromUi)
      ) {
        orphanRoots.add(relFromUi)
      }
    }
    for (const orphanRel of findOrphanFiles(nonTestCandidates, reachEdges, orphanRoots)) {
      problems.push(
        `packages/editor-ui/src/${orphanRel}: unreachable orphan source file (not imported from main.tsx, bootstrap.ts, index.ts, studio/**, tests, or knip.json ignore)`,
      )
    }
  } finally {
    api.close()
  }
  return problems
}

function allFiles(dir) {
  if (!existsSync(dir)) return []
  const out = []
  for (const name of readdirSync(dir)) {
    if (['.git', 'node_modules', 'out', 'target', 'vendor', 'dist'].includes(name)) continue
    const full = path.join(dir, name)
    const st = lstatSync(full)
    if (st.isSymbolicLink()) continue
    if (st.isDirectory()) out.push(...allFiles(full))
    else out.push(full)
  }
  return out
}

function sources(dir) {
  return allFiles(dir).filter((full) => /\.(ts|tsx|js|jsx|mjs|cjs)$/.test(full))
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
    ['packages/editor-ui/src/features/editor/utils/foo.ts', "dispatchCommand({ op: 'upsertItems', items_json: '[]' })\n", 1],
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
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', 'useItemsStore.getState()._updateItem(id, { label: "x" })\n', 1],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', 'store._addItems([item])\n', 1],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', 'store._removeItems([id])\n', 1],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', 'store._setItems(items)\n', 1],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', 'store?._updateItem(id, { label: "x" })\n', 1],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', "store['_updateItem'](id, { label: 'x' })\n", 1],
    ['host-app/desktop/extensions/presets/bad.ts', 'useItemsStore.getState()._updateItem(id, { label: "x" })\n', 1],
    ['host-app/desktop/extensions/presets/bad.ts', 'store._setItems([])\n', 1],
    ['packages/editor-ui/src/studio/presets/batch-update.ts', 'useItemsStore.getState()._updateItem(id, updates)\n', 0],
    ['host-app/desktop/extensions/shadow/run.ts', 'useItemsStore.getState()._updateItem(itemId, { shadowRemoval: rec })\n', 1],
    ['packages/editor-ui/src/features/timeline/stores/items-store.ts', 'const actions = { _addItems: (x) => x, _updateItem: (a, b) => a, _removeItems: (ids) => ids }\n', 0],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.test.ts', 'store._updateItem(id, {}); store._setItems([])\n', 0],
    ['host-app/desktop/extensions/shadow/shadow.test.ts', 'store._updateItem(id, {})\n', 0],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', '// store._updateItem(id, {})\nconst msg = "store._addItems([x])"\n', 0],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.ts', 'const s = `hi ${id} bye`; const re = /[\'"`]/; store._updateItem(id, {})\n', 1],
    ['packages/editor-ui/src/features/editor/utils/direct-mutator.tsx', 'export const F = () => <div><Comp a={1} />{store._updateItem(id, {})}<Comp b={2} /></div>\n', 1],
    ['packages/editor-ui/src/Panel.tsx', "if (!/foo'bar/.test(x)) { const y = z as any }\n", 1],
    ['packages/editor-ui/src/Panel.tsx', 'const ratio = a! / w + b / i\n', 0],
    ['packages/editor-ui/src/Panel.tsx', 'const ratio = a! / (z as any) + b / i\n', 1],
    ['packages/editor-ui/src/features/export/export-name.ts', "export const out = 'clip.freecut.zip'\n", 1],
    ['packages/editor-ui/src/features/export/export-name.ts', 'a.download = `${safeName}.freecut.json`\n', 1],
    ['packages/editor-ui/src/features/export/export-name.ts', 'const f = `backup.freecut.${ext}`\n', 1],
    ['packages/editor-ui/src/features/export/export-name.ts', 'const f = `${dir}.freecut.${ext}`\n', 1],
    ['packages/editor-ui/src/features/export/export-name.ts', 'a.download = `${safeName}.veproj.json`\n', 0],
    ['packages/editor-ui/src/features/project-bundle/types/bundle.ts', "export const LEGACY_BUNDLE_EXTENSION = '.freecut.zip'\n", 0],
    ['packages/editor-ui/src/features/export/export-name.test.ts', "expect(out).toBe('clip.freecut.zip')\n", 0],
    ['packages/mcp-server/src/tools.mjs', "export const note = 'uses costCredits and gyroflow'\n", 1],
    ['packages/mcp-server/src/mcp-server.test.mjs', "assert.doesNotMatch(out, /costCredits|followCredits|ShadowQuote|gyroflow/i)\n", 0],
    ['packages/editor-ui/src/studio/sdk/reference/sdk-reference.ts', 'export interface ShadowQuote { followCredits: number }\n', 1],
    ['packages/mcp-server/src/tools.mjs', "export const tools = ['project', 'timeline']\n", 0],
  ]
  const isolationCases = [
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { x } from '../../../../../../studio/src/types/timeline'\n", 1],
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { x } from '@dc/shadow/model'\n", 1],
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { x } from '../../../../host-app/desktop/extensions/index'\n", 1],
    ['host-app/addon/scripts/build.mjs', "const m = await import('../../../studio/src/studio/sdk/index.ts')\n", 1],
    ['host-app/desktop/extensions/index.tsx', "import { mountEditor } from '@editor/ui'\n", 0],
    ['video-editor/desktop/packages/editor-ui/src/Panel.tsx', "import { useItemsStore } from '@/features/timeline/stores/items-store'\n", 0],
    ['tools/plan-fixture.ts', "import { plan } from '../../studio/src/studio/motion-blur/plan'\n", 0],
  ]

  let failed = 0
  let extraChecks = 0
  const check = (ok, label) => {
    extraChecks++
    if (!ok) {
      failed++
      console.error(`self-test: ${label}`)
    }
  }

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
  check(findCycles(acyclic).length === 0 && findCycles(cyclic).length === 1 && LEGACY_FILE_CAP === 0, 'cycle/legacy-cap check failed')

  check(
    AS_ANY_ALLOWLIST.size <= AS_ANY_ALLOWLIST_CAP &&
      RAW_NETWORK_ALLOWLIST.size <= RAW_NETWORK_ALLOWLIST_CAP &&
      OPFS_WORKER_SCRATCH_ALLOWLIST.size <= OPFS_WORKER_SCRATCH_ALLOWLIST_CAP &&
      DIRECT_MUTATOR_UI_ALLOWLIST.size <= DIRECT_MUTATOR_UI_ALLOWLIST_CAP &&
      DIRECT_MUTATOR_EXTENSION_ALLOWLIST.size <= DIRECT_MUTATOR_EXTENSION_ALLOWLIST_CAP &&
      FREECUT_LEGACY_IMPORT_ALLOWLIST.size <= FREECUT_LEGACY_IMPORT_ALLOWLIST_CAP &&
      LARGE_TS_FILE_CAPS.size <= LARGE_TS_FILE_CAPS_CAP &&
      LARGE_EXTENSION_FILE_CAPS.size <= LARGE_EXTENSION_FILE_CAPS_CAP,
    'frozen allowlist caps exceeded',
  )

  const linesOf = (n) => Array.from({ length: n }, () => 'const x = 1').join('\n') + '\n'
  const syntheticCaps = new Map([['packages/editor-ui/src/legacy.ts', 950]])
  check(lineCountProblemsIn('packages/editor-ui/src/fresh.ts', linesOf(800), syntheticCaps).length === 0, '800-line new file should pass')
  check(lineCountProblemsIn('packages/editor-ui/src/fresh.ts', linesOf(801), syntheticCaps).length === 1, '801-line new file should fail')
  check(lineCountProblemsIn('packages/editor-ui/src/legacy.ts', linesOf(950), syntheticCaps).length === 0, 'legacy file at cap should pass')
  check(lineCountProblemsIn('packages/editor-ui/src/legacy.ts', linesOf(951), syntheticCaps).length === 1, 'legacy file above cap should fail')
  check(lineCountProblemsIn('packages/editor-ui/src/routeTree.gen.ts', linesOf(1200), syntheticCaps).length === 0, 'generated routeTree should be exempt')
  check(lineCountProblemsIn('packages/editor-ui/src/big.test.ts', linesOf(1200), syntheticCaps).length === 0, 'test file should be exempt')
  check(lineCountProblemsIn('packages/editor-ui/src/types.d.ts', linesOf(1200), syntheticCaps).length === 0, 'd.ts file should be exempt')

  check(
    staleLineCapProblems(syntheticCaps, 1, new Map([['packages/editor-ui/src/legacy.ts', 900]]), 'SYN').length === 0,
    'valid line cap should pass',
  )
  check(
    staleLineCapProblems(syntheticCaps, 0, new Map([['packages/editor-ui/src/legacy.ts', 900]]), 'SYN').length === 1,
    'line cap overflow should fail',
  )
  check(
    staleLineCapProblems(syntheticCaps, 1, new Map(), 'SYN').length === 1,
    'deleted file in line cap should fail',
  )
  check(
    staleLineCapProblems(syntheticCaps, 1, new Map([['packages/editor-ui/src/legacy.ts', 700]]), 'SYN').length === 1,
    'shrunk file in strict line cap should fail',
  )
  check(
    staleLineCapProblems(syntheticCaps, 1, new Map([['packages/editor-ui/src/legacy.ts', 700]]), 'SYN', MAX_TS_FILE_LINES, { checkShrunk: false }).length === 0,
    'shrunk file with checkShrunk=false should pass',
  )

  const syntheticAllow = new Set(['a.ts'])
  const hasMutator = (rel, src) => findDirectTimelineMutatorCalls(scanSource(rel, src).tokens).length > 0
  check(
    checkAllowlistCapAndEntries(syntheticAllow, 1, 'ALLOW', new Map([['a.ts', 's._updateItem(1, {})']]), hasMutator).length === 0,
    'active allowlist entry should pass',
  )
  check(
    checkAllowlistCapAndEntries(syntheticAllow, 0, 'ALLOW', new Map([['a.ts', 's._updateItem(1, {})']]), hasMutator).length === 1,
    'allowlist cap overflow should fail',
  )
  check(
    checkAllowlistCapAndEntries(syntheticAllow, 1, 'ALLOW', new Map(), hasMutator).length === 1,
    'deleted allowlist entry should fail',
  )
  check(
    checkAllowlistCapAndEntries(syntheticAllow, 1, 'ALLOW', new Map([['a.ts', 'export const clean = 1']]), hasMutator).length === 1,
    'cleaned allowlist entry should fail',
  )

  const orphanEdges = new Map([
    ['main.tsx', new Set(['app.tsx'])],
    ['app.tsx', new Set(['used.ts'])],
    ['used.test.ts', new Set(['helper.ts'])],
    ['dead.ts', new Set(['dead-dep.ts'])],
  ])
  const orphanResult = findOrphanFiles(
    new Set(['main.tsx', 'app.tsx', 'used.ts', 'helper.ts', 'dead.ts', 'dead-dep.ts']),
    orphanEdges,
    new Set(['main.tsx', 'used.test.ts']),
  )
  check(
    orphanResult.length === 2 && orphanResult[0] === 'dead-dep.ts' && orphanResult[1] === 'dead.ts',
    `orphan detector expected [dead-dep.ts, dead.ts], got ${JSON.stringify(orphanResult)}`,
  )

  const globMatched = resolveImportMetaGlobPatterns(
    'features/docs/docs-content.ts',
    ['./pages/*.ts', '!./pages/skip.ts'],
    ['features/docs/pages/01.ts', 'features/docs/pages/skip.ts', 'features/docs/pages/de/01.ts'],
  )
  check(
    globMatched.length === 1 && globMatched[0] === 'features/docs/pages/01.ts',
    `import.meta.glob matcher expected [features/docs/pages/01.ts], got ${JSON.stringify(globMatched)}`,
  )

  const knipBad = checkKnipConfigData(
    { ignore: ['packages/editor-ui/src/missing.ts'], ignoreDependencies: ['idb', 'react'] },
    () => false,
    new Set(['react']),
  )
  check(knipBad.length === 2, `knip validator expected 2 problems, got ${knipBad.length}`)
  const knipGood = checkKnipConfigData(
    { ignore: ['packages/editor-ui/src/ok.ts', 'packages/editor-ui/public/**'], ignoreDependencies: ['react'] },
    (p) => p === 'packages/editor-ui/src/ok.ts' || p === 'packages/editor-ui/public',
    new Set(['react']),
  )
  check(knipGood.length === 0, `knip validator expected 0 problems, got ${knipGood.length}`)

  const contract = { ops: new Set(['addThing']), fields: new Set(['ThingPatch.size']) }
  const noWords = { literals: new Set(), written: new Set(), sent: new Set() }
  const allWords = { literals: new Set(['addThing']), written: new Set(['size']), sent: new Set(['addThing']) }
  const openEntries = { addThing: 'no control yet', 'ThingPatch.size': 'no control yet' }
  const parity = (words, table, cap) => agentParityProblems(contract, words, table, cap).length
  check(parity(allWords, {}, 0) === 0, 'an op and a field the UI writes should pass')
  check(parity(noWords, {}, 0) === 2, 'an op and a field missing from UI and table should fail')
  check(parity({ ...allWords, sent: new Set() }, {}, 0) === 1, 'an op that is only named, not sent, should fail')
  const withField = { ops: contract.ops, fields: new Set(['addThing.depth']) }
  const fieldParity = (words, table) => agentParityProblems(withField, words, table, 0).length
  check(fieldParity(allWords, {}) === 1, 'a field of a command the UI sends should need a control')
  check(fieldParity(noWords, { addThing: 'covered by setThings' }) === 0, 'the entry of an unsent op speaks for its fields')
  check(parity(noWords, openEntries, 2) === 0, 'explained entries at the cap should pass')
  check(parity(noWords, openEntries, 1) === 1, 'more open entries than the cap should fail')
  check(parity(allWords, openEntries, 2) === 2, 'entries the UI no longer needs should fail')
  check(parity(allWords, { gone: 'covered by addThing' }, 0) === 1, 'an entry for a removed op should fail')
  check(parity(noWords, { addThing: 'later', 'ThingPatch.size': 'covered by addThing' }, 0) === 1, 'a free-form reason should fail')

  check(
    staleSdkMcpTermProblemsIn('packages/editor-ui/src/studio/sdk/reference/sdk-reference.json', '{"types":[{"name":"ShadowQuote"}]}').length === 1,
    'sdk-reference.json with stale term should fail',
  )
  check(
    staleSdkMcpTermProblemsIn('packages/editor-ui/src/studio/sdk/reference/sdk-reference.md', 'Uses costCredits and gyroflow').length === 1,
    'sdk-reference.md with stale term should fail',
  )
  check(
    staleSdkMcpTermProblemsIn('packages/editor-ui/src/studio/sdk/reference/sdk-reference.json', '{"namespaces":[{"name":"project"}]}').length === 0,
    'clean sdk-reference.json should pass',
  )
  check(
    staleSdkMcpTermProblemsIn('packages/mcp-server/src/mcp-server.test.mjs', 'costCredits followCredits').length === 0,
    'test file under mcp-server/src should skip stale SDK/MCP term lint',
  )

  const totalCases = cases.length + isolationCases.length + extraChecks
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
  const pkgSources = new Map()
  const pkgLineCounts = new Map()
  const problems = []
  for (const file of files) {
    const rel = path.relative(root, file).split(path.sep).join('/')
    const source = readFileSync(file, 'utf8')
    pkgSources.set(rel, source)
    if (/\.(ts|tsx)$/.test(rel) && !rel.endsWith('.d.ts') && !isTestSourcePath(rel) && !rel.endsWith('/routeTree.gen.ts')) {
      pkgLineCounts.set(rel, countSourceLines(source))
    }
    problems.push(...problemsIn(rel, source))
    problems.push(...lineCountProblemsIn(rel, source, LARGE_TS_FILE_CAPS))
  }

  const sdkRefDir = path.join(root, 'packages/editor-ui/src/studio/sdk/reference')
  if (!existsSync(sdkRefDir)) {
    problems.push('packages/editor-ui/src/studio/sdk/reference: directory missing for stale SDK/MCP reference check')
  } else {
    for (const file of allFiles(sdkRefDir)) {
      const rel = path.relative(root, file).split(path.sep).join('/')
      if (pkgSources.has(rel)) continue
      problems.push(...staleSdkMcpTermProblemsIn(rel, readFileSync(file, 'utf8')))
    }
  }

  problems.push(
    ...checkAllowlistCapAndEntries(
      AS_ANY_ALLOWLIST,
      AS_ANY_ALLOWLIST_CAP,
      'AS_ANY_ALLOWLIST',
      pkgSources,
      (rel, src) => hasAsAny(scanSource(rel, src).tokens),
    ),
    ...checkAllowlistCapAndEntries(
      RAW_NETWORK_ALLOWLIST,
      RAW_NETWORK_ALLOWLIST_CAP,
      'RAW_NETWORK_ALLOWLIST',
      pkgSources,
      (rel, src) => findRawNetworkProblem(rel, scanSource(rel, src).tokens) !== null,
    ),
    ...checkAllowlistCapAndEntries(
      OPFS_WORKER_SCRATCH_ALLOWLIST,
      OPFS_WORKER_SCRATCH_ALLOWLIST_CAP,
      'OPFS_WORKER_SCRATCH_ALLOWLIST',
      pkgSources,
      (rel, src) => hasOpfsDirectoryAccess(scanSource(rel, src).tokens),
    ),
    ...checkAllowlistCapAndEntries(
      DIRECT_MUTATOR_UI_ALLOWLIST,
      DIRECT_MUTATOR_UI_ALLOWLIST_CAP,
      'DIRECT_MUTATOR_UI_ALLOWLIST',
      pkgSources,
      (rel, src) => findDirectTimelineMutatorCalls(scanSource(rel, src).tokens).length > 0,
    ),
    ...checkAllowlistCapAndEntries(
      FREECUT_LEGACY_IMPORT_ALLOWLIST,
      FREECUT_LEGACY_IMPORT_ALLOWLIST_CAP,
      'FREECUT_LEGACY_IMPORT_ALLOWLIST',
      pkgSources,
      (rel, src) =>
        scanSource(rel, src).tokens.some(
          (t) => isStringOrTemplateTok(t) && t.value.toLowerCase().includes('.freecut.'),
        ),
    ),
    ...staleLineCapProblems(LARGE_TS_FILE_CAPS, LARGE_TS_FILE_CAPS_CAP, pkgLineCounts, 'LARGE_TS_FILE_CAPS'),
  )

  const knip = loadKnipConfig(root)
  problems.push(
    ...checkKnipConfigData(
      knip,
      (rel) => existsSync(path.join(root, rel)),
      collectWorkspaceDeps(root),
    ),
  )
  problems.push(...checkTypeScriptAstGraph(knip))

  const repoRoot = path.resolve(root, '..')
  const v2 = path.resolve(repoRoot, '..')
  const self = fileURLToPath(import.meta.url)
  const hosts = !existsSync(path.join(repoRoot, '.git')) && existsSync(path.join(v2, 'Cargo.toml'))
    ? readdirSync(v2, { withFileTypes: true })
      .filter(entry => entry.isDirectory() && existsSync(path.join(v2, entry.name, 'desktop/extensions')))
      .map(entry => entry.name)
    : []
  const isMonorepo = hosts.length > 0

  if (isMonorepo) {
    const extFiles = hosts.flatMap(host => sources(path.join(v2, host, 'desktop/extensions')))
    const extSources = new Map()
    const extLineCounts = new Map()
    for (const file of extFiles) {
      const rel = path.relative(v2, file).split(path.sep).join('/')
      const source = readFileSync(file, 'utf8')
      extSources.set(rel, source)
      if (/\.(ts|tsx)$/.test(rel) && !rel.endsWith('.d.ts') && !isTestSourcePath(rel)) {
        extLineCounts.set(rel, countSourceLines(source))
      }
      problems.push(...problemsIn(rel, source))
      problems.push(...lineCountProblemsIn(rel, source, LARGE_EXTENSION_FILE_CAPS))
    }
    problems.push(
      ...checkAllowlistCapAndEntries(
        DIRECT_MUTATOR_EXTENSION_ALLOWLIST,
        DIRECT_MUTATOR_EXTENSION_ALLOWLIST_CAP,
        'DIRECT_MUTATOR_EXTENSION_ALLOWLIST',
        extSources,
        (rel, src) => findDirectTimelineMutatorCalls(scanSource(rel, src).tokens).length > 0,
      ),
      ...staleLineCapProblems(
        LARGE_EXTENSION_FILE_CAPS,
        LARGE_EXTENSION_FILE_CAPS_CAP,
        extLineCounts,
        'LARGE_EXTENSION_FILE_CAPS',
        MAX_TS_FILE_LINES,
        { checkShrunk: false },
      ),
    )
  } else {
    problems.push(
      ...checkAllowlistCapAndEntries(
        DIRECT_MUTATOR_EXTENSION_ALLOWLIST,
        DIRECT_MUTATOR_EXTENSION_ALLOWLIST_CAP,
        'DIRECT_MUTATOR_EXTENSION_ALLOWLIST',
        null,
        null,
      ),
    )
    if (LARGE_EXTENSION_FILE_CAPS.size > LARGE_EXTENSION_FILE_CAPS_CAP) {
      problems.push(
        `LARGE_EXTENSION_FILE_CAPS: has ${LARGE_EXTENSION_FILE_CAPS.size} entries, exceeding frozen cap ${LARGE_EXTENSION_FILE_CAPS_CAP}`,
      )
    }
  }

  const product = isMonorepo
    ? ['video-editor', ...hosts].flatMap((tree) => sources(path.join(v2, tree))).filter((file) => file !== self)
    : sources(repoRoot).filter((file) => file !== self)
  problems.push(
    ...product.flatMap((file) => {
      const rel = isMonorepo
        ? path.relative(v2, file).split(path.sep).join('/')
        : `video-editor/${path.relative(repoRoot, file).split(path.sep).join('/')}`
      return productIsolationProblemsIn(rel, readFileSync(file, 'utf8'), hosts)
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
    `check-boundaries (TS AST): ${files.length} files, UI boundaries hold (0 cycles, 0 feature bypasses, 0 orphans); ${product.length} product files isolated; _legacy ${legacyCount}/${LEGACY_FILE_CAP}`,
  )
}
