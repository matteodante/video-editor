#!/usr/bin/env node
/**
 * Builds an unsigned self-contained Windows portable bundle for Video Editor in
 * `desktop/apps/standalone/out/Video Editor/`.
 *
 * Usage:
 *   node scripts/package-win.mjs [--reuse-ui]
 */
import { execFileSync, spawnSync } from 'node:child_process'
import {
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { appVersion } from './app-version.mjs'
import { writeBuildInfo } from './build-info.mjs'
import { releaseCargoEnv } from './release-cargo-env.mjs'
import { scanPackagedBundle } from './scan-bundle.mjs'

if (process.platform !== 'win32') {
  console.error('package:win only runs on Windows')
  process.exit(1)
}

const here = path.dirname(fileURLToPath(import.meta.url))
const standaloneDir = path.resolve(here, '..')
const desktopDir = path.resolve(standaloneDir, '../..')
const repoRoot = path.resolve(standaloneDir, '../../..')
const outDir = path.join(standaloneDir, 'out')
const appBundle = path.join(outDir, 'Video Editor')
const reuseUi = process.argv.includes('--reuse-ui')

function run(cmd, args, opts = {}) {
  const res = spawnSync(cmd, args, { stdio: 'inherit', ...opts })
  if (res.status !== 0) {
    throw new Error(`${cmd} ${args.join(' ')} exited with status ${res.status}`)
  }
}

function runNpm(args, cwd) {
  run('cmd', ['/C', 'npm', ...args], { cwd })
}

function dirSizeBytes(dir) {
  let total = 0
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, entry.name)
    if (entry.isDirectory()) total += dirSizeBytes(p)
    else total += statSync(p).size
  }
  return total
}

const ONNXRUNTIME_FILES = ['onnxruntime.dll', 'LICENSE', 'ThirdPartyNotices.txt']
const onnxRuntimeDir = resolveVendorDir('onnxruntime/windows-x64', 'onnxruntime.dll')
if (!ONNXRUNTIME_FILES.every((name) => existsSync(path.join(onnxRuntimeDir, name)))) {
  throw new Error(
    `Missing ONNX Runtime for local transcription in ${onnxRuntimeDir}; run sh video-editor/scripts/fetch-onnxruntime.sh`,
  )
}

const BEAT_MODEL_FILES = ['beat_this_small.onnx', 'mel_spectrogram.onnx', 'LICENSE']
const beatModelCandidates = ['.', '..'].map((up) => path.resolve(repoRoot, up, 'vendor/models/beat-this-small'))
const beatModelDir = beatModelCandidates.find((dir) => BEAT_MODEL_FILES.every((name) => existsSync(path.join(dir, name))))
if (!beatModelDir) {
  throw new Error(`Missing the beat model (checked: ${beatModelCandidates.join(', ')}); run sh video-editor/scripts/fetch-beat-model.sh`)
}

const ocioCandidates = [
  ...(process.env.EDITOR_OCIO_DIR ? [path.resolve(process.env.EDITOR_OCIO_DIR)] : []),
  path.join(repoRoot, 'vendor/ocio/windows-x64'),
  path.resolve(repoRoot, '..', 'vendor/ocio/windows-x64'),
]
const ocioDir = ocioCandidates.find(
  (dir) =>
    existsSync(path.join(dir, 'NOTICE.txt')) &&
    existsSync(path.join(dir, 'LICENSES')) &&
    statSync(path.join(dir, 'LICENSES')).isDirectory() &&
    readdirSync(path.join(dir, 'LICENSES')).length > 0 &&
    existsSync(path.join(dir, 'LICENSES/OpenColorIO.txt')),
)
if (!ocioDir) {
  throw new Error(
    `Missing OpenColorIO licence notices (NOTICE.txt and LICENSES/) (checked: ${ocioCandidates.join(', ')}); run sh video-editor/scripts/build-ocio-static-win.sh`,
  )
}

console.log('1/6 Building release editor-addon, editor-surface-table, editor-cli, editor-audio-worker, and editor-ofx-worker...')
run('cargo', ['build', '--release', '-p', 'editor-addon', '-p', 'editor-surface-table', '-p', 'editor-cli'], {
  cwd: repoRoot,
  env: releaseCargoEnv(repoRoot),
})
run('cargo', ['build', '--release', '-p', 'editor-audio-host', '--bin', 'editor-audio-worker'], {
  cwd: repoRoot,
  env: releaseCargoEnv(repoRoot),
})
run('cargo', ['build', '--release', '-p', 'editor-plugins', '--bin', 'editor-ofx-worker'], {
  cwd: repoRoot,
  env: releaseCargoEnv(repoRoot),
})

console.log('2/6 Building standalone desktop UI and Electron shell...')
if (!reuseUi || !existsSync(path.join(standaloneDir, 'dist/ui/index.html'))) {
  runNpm(['run', 'build:ui'], standaloneDir)
}
runNpm(['run', 'build:electron'], standaloneDir)

function resolveVendorDir(relPath, marker) {
  const candidates = [
    path.join(repoRoot, 'vendor', relPath),
    path.resolve(repoRoot, '..', 'vendor', relPath),
  ]
  return candidates.find((dir) => existsSync(path.join(dir, marker))) ?? candidates[0]
}

const cargoTargetDir = process.env.CARGO_TARGET_DIR
  ? path.resolve(process.env.CARGO_TARGET_DIR)
  : path.join(repoRoot, 'target')
const addonBin = path.join(cargoTargetDir, 'release/editor_addon.dll')
const surfaceAddonBin = path.join(cargoTargetDir, 'release/editor_surface_table.dll')
const editorBin = path.join(cargoTargetDir, 'release/editor.exe')
const audioWorkerBin = path.join(cargoTargetDir, 'release/editor-audio-worker.exe')
const ofxWorkerBin = path.join(cargoTargetDir, 'release/editor-ofx-worker.exe')
const ffmpegRootDir = resolveVendorDir('ffmpeg/windows-x86_64', 'bin/avcodec-63.dll')
const ffmpegBinDir = path.join(ffmpegRootDir, 'bin')
const dxcDir = resolveVendorDir('dxc/windows-x86_64', 'dxcompiler.dll')

const FFMPEG_DLLS = ['avcodec-63.dll', 'avformat-63.dll', 'avutil-61.dll', 'swresample-7.dll']
for (const dll of FFMPEG_DLLS) {
  if (!existsSync(path.join(ffmpegBinDir, dll))) {
    throw new Error(`Missing vendored Windows FFmpeg DLL: ${path.join(ffmpegBinDir, dll)}`)
  }
}
if (!existsSync(path.join(dxcDir, 'dxcompiler.dll'))) {
  throw new Error(`Missing vendored Windows DXC DLL: ${path.join(dxcDir, 'dxcompiler.dll')}`)
}

console.log('3/6 Staging Electron portable folder in out/Video Editor/...')
const electronDist = path.join(desktopDir, 'node_modules/electron/dist')
// Electron 45 has no postinstall: `npm ci` leaves dist/ empty until something asks for the binary. Its own installer
// fetches it (checksum-verified, from @electron/get's cache when present) and exits at once when it is already there.
run(process.execPath, [path.join(desktopDir, 'node_modules/electron/install.js')], { cwd: desktopDir })
if (!existsSync(electronDist)) {
  throw new Error(`Electron dist missing at ${electronDist}`)
}
rmSync(appBundle, { recursive: true, force: true })
mkdirSync(outDir, { recursive: true })
cpSync(electronDist, appBundle, { recursive: true })

const oldExe = path.join(appBundle, 'electron.exe')
const finalExe = path.join(appBundle, 'Video Editor.exe')
if (existsSync(oldExe)) {
  renameSync(oldExe, finalExe)
}
// The renamed Electron binary still carries Electron's own icon and version strings, which is what Start, Settings and
// shortcuts show; the window icon the app sets at run time does not reach them.
const exeIcon = path.join(standaloneDir, 'assets/app-icon.ico')
if (!existsSync(exeIcon)) {
  throw new Error(`Missing application icon: ${exeIcon}`)
}
const { rcedit } = await import(pathToFileURL(path.join(desktopDir, 'node_modules/rcedit/lib/index.js')).href)
await rcedit(finalExe, {
  icon: exeIcon,
  'file-version': `${appVersion}.0`,
  'product-version': `${appVersion}.0`,
  'version-string': {
    ProductName: 'Video Editor',
    FileDescription: 'Video Editor',
    InternalName: 'Video Editor',
    OriginalFilename: 'Video Editor.exe',
    CompanyName: 'Matteo Dante',
    LegalCopyright: 'Copyright (C) 2026 Matteo Dante',
  },
})
const electronLicense = path.join(appBundle, 'LICENSE')
if (existsSync(electronLicense)) {
  renameSync(electronLicense, path.join(appBundle, 'LICENSE.electron.txt'))
}
copyFileSync(path.join(repoRoot, 'LICENSE'), path.join(appBundle, 'LICENSE.AGPL-3.0.txt'))
copyFileSync(path.join(repoRoot, 'LICENSE-COMMERCIAL.md'), path.join(appBundle, 'LICENSE-COMMERCIAL.md'))
copyFileSync(path.join(repoRoot, 'NOTICE'), path.join(appBundle, 'NOTICE'))

const resourcesDir = path.join(appBundle, 'resources')
const appDir = path.join(resourcesDir, 'app')
const distDir = path.join(appDir, 'dist')
const binDir = path.join(appDir, 'bin')
const mcpDir = path.join(appDir, 'mcp')

rmSync(path.join(resourcesDir, 'default_app.asar'), { force: true })
mkdirSync(distDir, { recursive: true })
mkdirSync(binDir, { recursive: true })
mkdirSync(path.join(mcpDir, 'server'), { recursive: true })

writeFileSync(
  path.join(appDir, 'package.json'),
  JSON.stringify(
    {
      name: 'video-editor',
      version: appVersion,
      private: true,
      license: 'AGPL-3.0-or-later',
      main: 'dist/main.cjs',
    },
    null,
    2,
  ) + '\n',
)

writeBuildInfo(repoRoot, appDir, appVersion)

for (const file of ['main.cjs', 'preload.cjs', 'engine-worker.cjs']) {
  copyFileSync(path.join(standaloneDir, 'dist', file), path.join(distDir, file))
}
cpSync(path.join(standaloneDir, 'dist/ui'), path.join(distDir, 'ui'), { recursive: true })
const winIconSrc = path.join(standaloneDir, 'assets/app-icon.ico')
if (existsSync(winIconSrc)) {
  copyFileSync(winIconSrc, path.join(appDir, 'app-icon.ico'))
}

const packagedAddon = path.join(distDir, 'editor_bridge.node')
const packagedSurfaceAddon = path.join(distDir, 'editor_surface_table.node')
const packagedEditor = path.join(binDir, 'editor.exe')
const packagedAudioWorker = path.join(binDir, 'editor-audio-worker.exe')
const packagedOfxWorker = path.join(binDir, 'editor-ofx-worker.exe')
copyFileSync(addonBin, packagedAddon)
copyFileSync(surfaceAddonBin, packagedSurfaceAddon)
copyFileSync(editorBin, packagedEditor)
copyFileSync(audioWorkerBin, packagedAudioWorker)
copyFileSync(ofxWorkerBin, packagedOfxWorker)

copyFileSync(path.join(standaloneDir, 'scripts/mcp-launcher.mjs'), path.join(mcpDir, 'launcher.mjs'))
copyFileSync(path.join(standaloneDir, 'scripts/bin/video-editor.cmd'), path.join(binDir, 'video-editor.cmd'))
copyFileSync(path.join(repoRoot, 'scripts/setup-agent.mjs'), path.join(mcpDir, 'setup-agent.mjs'))
mkdirSync(path.join(mcpDir, 'skills/video-editor'), { recursive: true })
copyFileSync(
  path.join(repoRoot, 'skills/video-editor/SKILL.md'),
  path.join(mcpDir, 'skills/video-editor/SKILL.md'),
)
copyFileSync(
  path.join(desktopDir, 'packages/mcp-server/package.json'),
  path.join(mcpDir, 'server/package.json'),
)
cpSync(
  path.join(desktopDir, 'packages/mcp-server/src'),
  path.join(mcpDir, 'server/src'),
  { recursive: true },
)
const sdkRefSrc = path.join(desktopDir, 'packages/editor-ui/src/studio/sdk/reference/sdk-reference.json')
if (!existsSync(sdkRefSrc)) {
  throw new Error(`Missing MCP SDK reference JSON at ${sdkRefSrc}`)
}
copyFileSync(sdkRefSrc, path.join(mcpDir, 'server/sdk-reference.json'))
const exportProfilesSrc = path.join(desktopDir, 'packages/editor-ui/src/studio/export/export-profiles.json')
if (!existsSync(exportProfilesSrc)) {
  throw new Error(`Missing export profiles JSON at ${exportProfilesSrc}`)
}
copyFileSync(exportProfilesSrc, path.join(mcpDir, 'server/export-profiles.json'))

const fontsourceSrc = path.join(desktopDir, 'node_modules/@fontsource')
const fontsourceDst = path.join(resourcesDir, 'fonts/@fontsource')
for (const slug of readdirSync(fontsourceSrc)) {
  const srcFilesDir = path.join(fontsourceSrc, slug, 'files')
  if (!existsSync(srcFilesDir)) continue
  const woffs = readdirSync(srcFilesDir).filter((name) => /-normal\.woff$/.test(name))
  if (woffs.length === 0) continue
  const dstFilesDir = path.join(fontsourceDst, slug, 'files')
  mkdirSync(dstFilesDir, { recursive: true })
  for (const name of woffs) {
    copyFileSync(path.join(srcFilesDir, name), path.join(dstFilesDir, name))
  }
  const fontLicense = path.join(fontsourceSrc, slug, 'LICENSE')
  if (existsSync(fontLicense)) {
    copyFileSync(fontLicense, path.join(fontsourceDst, slug, 'LICENSE'))
  }
}
copyFileSync(
  path.join(standaloneDir, 'src/fonts/space-grotesk-OFL.txt'),
  path.join(resourcesDir, 'fonts/space-grotesk-OFL.txt'),
)
if (!existsSync(path.join(fontsourceDst, 'inter/files/inter-latin-400-normal.woff'))) {
  throw new Error(`Missing bundled Inter fallback font under ${fontsourceDst}`)
}

for (const docName of ['LICENSE', 'LICENSE-COMMERCIAL.md', 'NOTICE', 'THIRD_PARTY_NOTICES.md']) {
  copyFileSync(path.join(repoRoot, docName), path.join(appDir, docName))
}

console.log('4/6 Bundling vendored LGPL FFmpeg DLLs, DXC & notices...')
const targetRuntimeDirs = [appBundle, binDir]
for (const targetDir of targetRuntimeDirs) {
  for (const dll of FFMPEG_DLLS) {
    copyFileSync(path.join(ffmpegBinDir, dll), path.join(targetDir, dll))
  }
  copyFileSync(path.join(dxcDir, 'dxcompiler.dll'), path.join(targetDir, 'dxcompiler.dll'))
  for (const notice of ['COPYING.LGPLv2.1', 'NOTICE.txt']) {
    const src = path.join(ffmpegRootDir, notice)
    if (!existsSync(src)) {
      throw new Error(`Missing required FFmpeg notice file at ${src}`)
    }
    copyFileSync(src, path.join(targetDir, notice))
  }
  for (const notice of ['LICENCE-MIT.txt', 'LICENSE-LLVM.txt']) {
    const src = path.join(dxcDir, notice)
    if (!existsSync(src)) {
      throw new Error(`Missing required DXC notice file at ${src}`)
    }
    copyFileSync(src, path.join(targetDir, notice))
  }
}
const onnxRuntimeBundleDir = path.join(resourcesDir, 'onnxruntime')
mkdirSync(onnxRuntimeBundleDir, { recursive: true })
for (const name of ONNXRUNTIME_FILES) {
  copyFileSync(path.join(onnxRuntimeDir, name), path.join(onnxRuntimeBundleDir, name))
}

const beatModelBundleDir = path.join(resourcesDir, 'models/beat-this-small')
mkdirSync(beatModelBundleDir, { recursive: true })
for (const name of BEAT_MODEL_FILES) {
  copyFileSync(path.join(beatModelDir, name), path.join(beatModelBundleDir, name))
}

// The app copies these into the user's projects on its first start.
cpSync(path.join(repoRoot, 'docs/examples/library'), path.join(resourcesDir, 'examples'), { recursive: true })

const ocioBundleDir = path.join(resourcesDir, 'ocio')
mkdirSync(ocioBundleDir, { recursive: true })
copyFileSync(path.join(ocioDir, 'NOTICE.txt'), path.join(ocioBundleDir, 'NOTICE.txt'))
cpSync(path.join(ocioDir, 'LICENSES'), path.join(ocioBundleDir, 'LICENSES'), { recursive: true })

console.log('5/6 Verifying packaged editor.exe probe against vendored FFmpeg...')
const fixture = path.join(repoRoot, 'crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')
const probeOut = execFileSync(packagedEditor, ['probe', fixture], { encoding: 'utf8' })
const probed = JSON.parse(probeOut)
if (probed.mediaType !== 'video' || !probed.width) {
  throw new Error(`Unexpected packaged probe output: ${probeOut}`)
}

console.log('6/6 Scanning and summarizing packaged bundle...')
scanPackagedBundle(appBundle, { repoRoot })
const totalMb = (dirSizeBytes(appBundle) / (1024 * 1024)).toFixed(1)
const addonKb = Math.round(statSync(packagedAddon).size / 1024)
console.log(`package:win: OK (${appBundle}, size=${totalMb}MB, addon=${addonKb}KB)`)
