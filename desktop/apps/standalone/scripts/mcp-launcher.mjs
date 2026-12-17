#!/usr/bin/env node
import { spawn } from 'node:child_process'
import { existsSync, statSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const bundledServerEntry = path.resolve(here, 'server/src/index.mjs')
const workspaceServerEntry = path.resolve(here, '../../../packages/mcp-server/src/index.mjs')
const serverEntry = existsSync(bundledServerEntry) ? bundledServerEntry : workspaceServerEntry

function firstExisting(candidates) {
  return candidates.find((p) => p && existsSync(p))
}

const cargoTargetDir = process.env.CARGO_TARGET_DIR ? path.resolve(process.env.CARGO_TARGET_DIR) : null

function newestExisting(candidates) {
  let best
  let bestMtime = -1
  for (const p of candidates) {
    if (!p || !existsSync(p)) continue
    const mtime = statSync(p).mtimeMs
    if (mtime > bestMtime) {
      best = p
      bestMtime = mtime
    }
  }
  return best
}

function findEditorCli() {
  if (process.env.EDITOR_CLI_BIN) return process.env.EDITOR_CLI_BIN
  const exe = process.platform === 'win32' ? 'editor.exe' : 'editor'
  const bundled = path.resolve(here, '../bin', exe)
  if (existsSync(bundled)) return bundled
  return newestExisting([
    ...(cargoTargetDir ? [path.join(cargoTargetDir, 'release', exe), path.join(cargoTargetDir, 'debug', exe)] : []),
    path.resolve(here, '../../../../target/release', exe),
    path.resolve(here, '../../../../target/debug', exe),
    path.resolve(here, '../../../../../target/release', exe),
    path.resolve(here, '../../../../../target/debug', exe),
  ])
}

function findAddon() {
  if (process.env.EDITOR_ADDON_PATH) return process.env.EDITOR_ADDON_PATH
  const libName = process.platform === 'win32' ? 'editor_addon.dll' : 'libeditor_addon.dylib'
  return firstExisting([
    path.resolve(here, '../dist/editor_bridge.node'),
    ...(cargoTargetDir ? [path.join(cargoTargetDir, 'release', libName), path.join(cargoTargetDir, 'debug', libName)] : []),
    path.resolve(here, '../../../../target/release', libName),
    path.resolve(here, '../../../../target/debug', libName),
    path.resolve(here, '../../../../../target/release', libName),
    path.resolve(here, '../../../../../target/debug', libName),
  ])
}

function findFfmpegDir() {
  if (process.env.EDITOR_FFMPEG_LIBDIR) return process.env.EDITOR_FFMPEG_LIBDIR
  const marker = process.platform === 'win32' ? 'avcodec-63.dll' : 'libavcodec.63.dylib'
  const candidates =
    process.platform === 'win32'
      ? [
          path.resolve(here, '../bin'),
          path.resolve(here, '../../../'),
          path.resolve(here, '../../../../vendor/ffmpeg/windows-x86_64/bin'),
          path.resolve(here, '../../../../../vendor/ffmpeg/windows-x86_64/bin'),
        ]
      : [
          path.resolve(here, '../ffmpeg'),
          path.resolve(here, '../../../../vendor/ffmpeg/macos-arm64/lib'),
          path.resolve(here, '../../../../../vendor/ffmpeg/macos-arm64/lib'),
        ]
  return candidates.find((dir) => existsSync(path.join(dir, marker)))
}

function findDxcDll() {
  if (process.env.EDITOR_DXC_DLL) return process.env.EDITOR_DXC_DLL
  if (process.platform !== 'win32') return undefined
  return firstExisting([
    path.resolve(here, '../bin/dxcompiler.dll'),
    path.resolve(here, '../../../dxcompiler.dll'),
    path.resolve(here, '../../../../vendor/dxc/windows-x86_64/dxcompiler.dll'),
    path.resolve(here, '../../../../../vendor/dxc/windows-x86_64/dxcompiler.dll'),
  ])
}

function findFontsDir() {
  if (process.env.EDITOR_FONTS_DIR) return process.env.EDITOR_FONTS_DIR
  return firstExisting([
    path.resolve(here, '../../fonts/@fontsource'),
    path.resolve(here, '../../../node_modules/@fontsource'),
  ].filter((dir) => existsSync(path.join(dir, 'inter/files'))))
}

function findSdkReferencePath() {
  if (process.env.EDITOR_SDK_REFERENCE_PATH) return process.env.EDITOR_SDK_REFERENCE_PATH
  return firstExisting([
    path.resolve(here, 'server/sdk-reference.json'),
    path.resolve(here, '../../../packages/editor-ui/src/studio/sdk/reference/sdk-reference.json'),
  ])
}

const env = { ...process.env }
env.MCP_SERVER_NAME = env.MCP_SERVER_NAME || 'video-editor'
env.EDITOR_COMMAND_NAME = 'video-editor'
env.EDITOR_APP_TITLE = 'Video Editor'

const cli = findEditorCli()
if (cli) env.EDITOR_CLI_BIN = cli

const addon = findAddon()
if (addon) env.EDITOR_ADDON_PATH = addon

const fontsDir = findFontsDir()
if (fontsDir) env.EDITOR_FONTS_DIR = fontsDir

const sdkRef = findSdkReferencePath()
if (sdkRef) env.EDITOR_SDK_REFERENCE_PATH = sdkRef

const ffmpegDir = findFfmpegDir()
if (ffmpegDir) {
  env.EDITOR_FFMPEG_LIBDIR = ffmpegDir
  if (process.platform === 'win32') {
    env.PATH = `${ffmpegDir};${env.PATH ?? ''}`
  }
}

const dxcDll = findDxcDll()
if (dxcDll) {
  env.EDITOR_DXC_DLL = dxcDll
}

const child = spawn(process.execPath, [serverEntry, ...process.argv.slice(2)], {
  stdio: 'inherit',
  env,
})

for (const sig of ['SIGINT', 'SIGTERM']) {
  process.on(sig, () => {
    if (!child.killed) child.kill(sig)
  })
}

child.on('exit', (code, signal) => {
  if (signal) process.kill(process.pid, signal)
  process.exit(code ?? 0)
})
