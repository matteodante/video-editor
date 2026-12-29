#!/usr/bin/env node
/**
 * Builds an unsigned self-contained macOS `.app` bundle for Video Editor in
 * `desktop/apps/standalone/out/Video Editor.app`.
 *
 * Usage:
 *   node scripts/package-mac.mjs [--reuse-ui]
 */
import { execFileSync, spawnSync } from 'node:child_process'
import {
  chmodSync,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { appVersion } from './app-version.mjs'
import { writeBuildInfo } from './build-info.mjs'
import { releaseCargoEnv } from './release-cargo-env.mjs'
import { scanPackagedBundle } from './scan-bundle.mjs'

if (process.platform !== 'darwin') {
  console.error('package:mac only runs on macOS')
  process.exit(1)
}

const here = path.dirname(fileURLToPath(import.meta.url))
const standaloneDir = path.resolve(here, '..')
const desktopDir = path.resolve(standaloneDir, '../..')
const repoRoot = path.resolve(standaloneDir, '../../..')
const outDir = path.join(standaloneDir, 'out')
const appBundle = path.join(outDir, 'Video Editor.app')
const reuseUi = process.argv.includes('--reuse-ui')

function run(cmd, args, opts = {}) {
  const res = spawnSync(cmd, args, { stdio: 'inherit', ...opts })
  if (res.status !== 0) {
    throw new Error(`${cmd} ${args.join(' ')} exited with status ${res.status}`)
  }
}

function rpathsOf(binaryPath) {
  const stdout = execFileSync('otool', ['-l', binaryPath], { encoding: 'utf8' })
  const lines = stdout.split('\n')
  const rpaths = []
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].includes('cmd LC_RPATH')) {
      for (let j = i + 1; j < Math.min(i + 5, lines.length); j++) {
        const m = /^\s*path\s+(.+?)\s+\(offset/.exec(lines[j])
        if (m) rpaths.push(m[1])
      }
    }
  }
  return rpaths
}

function linkedLibsOf(binaryPath) {
  const stdout = execFileSync('otool', ['-L', binaryPath], { encoding: 'utf8' })
  return stdout
    .split('\n')
    .slice(1)
    .map((line) => /^\s*(.+?)\s+\(compatibility version/.exec(line)?.[1])
    .filter(Boolean)
}

function rewriteBinaryRpaths(binaryPath, newRpath, newId) {
  for (const oldRpath of rpathsOf(binaryPath)) {
    execFileSync('install_name_tool', ['-delete_rpath', oldRpath, binaryPath], { stdio: 'inherit' })
  }
  execFileSync('install_name_tool', ['-add_rpath', newRpath, binaryPath], { stdio: 'inherit' })
  if (newId) {
    execFileSync('install_name_tool', ['-id', newId, binaryPath], { stdio: 'inherit' })
  }
}

function assertSelfContainedMachO(binaryPath, label) {
  const rpaths = rpathsOf(binaryPath)
  const libs = linkedLibsOf(binaryPath)
  const bad = [...rpaths, ...libs].filter(
    (entry) =>
      entry.startsWith('/Volumes/') ||
      entry.startsWith('/Users/') ||
      entry.startsWith('/opt/homebrew/') ||
      entry.startsWith('/usr/local/'),
  )
  if (bad.length > 0) {
    throw new Error(`${label} still references non-portable paths:\n  ${bad.join('\n  ')}`)
  }
}

function generateIcns(targetIcns) {
  const chrome =
    process.env.CHROME_PATH ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
  const svgPath = path.join(standaloneDir, 'assets/app-icon.svg')
  if (!existsSync(chrome) || !existsSync(svgPath)) return false

  const work = mkdtempSync(path.join(tmpdir(), 've-icon-'))
  try {
    const svg = readFileSync(svgPath, 'utf8')
    const html = `<!doctype html><meta charset="utf-8"><style>html,body{margin:0;background:transparent}
.i{position:absolute;left:100px;top:100px;width:824px;height:824px;border-radius:185px;overflow:hidden}
.i svg{width:824px;height:824px;display:block}</style><div class="i">${svg}</div>`
    const htmlPath = path.join(work, 'icon.html')
    const master = path.join(work, 'master.png')
    writeFileSync(htmlPath, html)
    execFileSync(
      chrome,
      [
        '--headless=new',
        '--disable-gpu',
        '--hide-scrollbars',
        '--force-device-scale-factor=1',
        '--default-background-color=00000000',
        '--window-size=1024,1024',
        `--screenshot=${master}`,
        `file://${htmlPath}`,
      ],
      { stdio: 'ignore' },
    )
    const iconset = path.join(work, 'icon.iconset')
    mkdirSync(iconset)
    for (const size of [16, 32, 128, 256, 512]) {
      execFileSync('sips', ['-z', String(size), String(size), master, '--out', path.join(iconset, `icon_${size}x${size}.png`)], {
        stdio: 'ignore',
      })
      execFileSync(
        'sips',
        ['-z', String(size * 2), String(size * 2), master, '--out', path.join(iconset, `icon_${size}x${size}@2x.png`)],
        { stdio: 'ignore' },
      )
    }
    execFileSync('iconutil', ['-c', 'icns', iconset, '-o', targetIcns], { stdio: 'inherit' })
    return true
  } finally {
    rmSync(work, { recursive: true, force: true })
  }
}

const ONNXRUNTIME_FILES = ['libonnxruntime.dylib', 'LICENSE', 'ThirdPartyNotices.txt']
const onnxRuntimeCandidates = [
  path.join(repoRoot, 'vendor/onnxruntime/macos-arm64'),
  path.resolve(repoRoot, '..', 'vendor/onnxruntime/macos-arm64'),
]
const onnxRuntimeDir = onnxRuntimeCandidates.find((dir) =>
  ONNXRUNTIME_FILES.every((name) => existsSync(path.join(dir, name))),
)
if (!onnxRuntimeDir) {
  throw new Error(
    `Missing ONNX Runtime for local transcription (checked: ${onnxRuntimeCandidates.join(', ')}); run sh video-editor/scripts/fetch-onnxruntime.sh`,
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
  path.join(repoRoot, 'vendor/ocio/macos-arm64'),
  path.resolve(repoRoot, '..', 'vendor/ocio/macos-arm64'),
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
    `Missing OpenColorIO licence notices (NOTICE.txt and LICENSES/) (checked: ${ocioCandidates.join(', ')}); run sh video-editor/scripts/build-ocio-static.sh`,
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
  run('npm', ['run', 'build:ui'], { cwd: standaloneDir })
}
run('npm', ['run', 'build:electron'], { cwd: standaloneDir })

const cargoTargetDir = process.env.CARGO_TARGET_DIR
  ? path.resolve(process.env.CARGO_TARGET_DIR)
  : path.join(repoRoot, 'target')
const addonBin = path.join(cargoTargetDir, 'release/libeditor_addon.dylib')
const surfaceAddonBin = path.join(cargoTargetDir, 'release/libeditor_surface_table.dylib')
const editorBin = path.join(cargoTargetDir, 'release/editor')
const audioWorkerBin = path.join(cargoTargetDir, 'release/editor-audio-worker')
const ofxWorkerBin = path.join(cargoTargetDir, 'release/editor-ofx-worker')
const ffmpegLibCandidates = [
  ...rpathsOf(addonBin),
  path.join(repoRoot, 'vendor/ffmpeg/macos-arm64/lib'),
  path.resolve(repoRoot, '..', 'vendor/ffmpeg/macos-arm64/lib'),
]
const ffmpegLibDir = ffmpegLibCandidates.find((dir) => existsSync(path.join(dir, 'libavcodec.63.dylib')))
if (!ffmpegLibDir) {
  throw new Error(`Could not locate vendored macOS FFmpeg libs (checked: ${ffmpegLibCandidates.join(', ')})`)
}
const ffmpegRootDir = path.dirname(ffmpegLibDir)

console.log('3/6 Staging Electron.app bundle in out/Video Editor.app...')
const electronApp = path.join(desktopDir, 'node_modules/electron/dist/Electron.app')
// Electron 45 has no postinstall: `npm ci` leaves dist/ empty until something asks for the binary. Its own installer
// fetches it (checksum-verified, from @electron/get's cache when present) and exits at once when it is already there.
run(process.execPath, [path.join(desktopDir, 'node_modules/electron/install.js')], { cwd: desktopDir })
if (!existsSync(electronApp)) {
  throw new Error(`Electron.app missing at ${electronApp}`)
}
rmSync(appBundle, { recursive: true, force: true })
mkdirSync(outDir, { recursive: true })
cpSync(electronApp, appBundle, { recursive: true, verbatimSymlinks: true })

const contentsDir = path.join(appBundle, 'Contents')
const resourcesDir = path.join(contentsDir, 'Resources')
const appDir = path.join(resourcesDir, 'app')
const distDir = path.join(appDir, 'dist')
const binDir = path.join(appDir, 'bin')
const mcpDir = path.join(appDir, 'mcp')
const ffmpegBundleDir = path.join(appDir, 'ffmpeg')

rmSync(path.join(resourcesDir, 'default_app.asar'), { force: true })
mkdirSync(distDir, { recursive: true })
mkdirSync(binDir, { recursive: true })
mkdirSync(path.join(mcpDir, 'server'), { recursive: true })
mkdirSync(ffmpegBundleDir, { recursive: true })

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
  cpSync(path.join(standaloneDir, 'dist', file), path.join(distDir, file))
}
cpSync(path.join(standaloneDir, 'dist/ui'), path.join(distDir, 'ui'), { recursive: true })

const packagedAddon = path.join(distDir, 'editor_bridge.node')
const packagedSurfaceAddon = path.join(distDir, 'editor_surface_table.node')
const packagedEditor = path.join(binDir, 'editor')
const packagedAudioWorker = path.join(binDir, 'editor-audio-worker')
const packagedOfxWorker = path.join(binDir, 'editor-ofx-worker')
cpSync(addonBin, packagedAddon)
cpSync(surfaceAddonBin, packagedSurfaceAddon)
cpSync(editorBin, packagedEditor)
cpSync(audioWorkerBin, packagedAudioWorker)
cpSync(ofxWorkerBin, packagedOfxWorker)
chmodSync(packagedEditor, 0o755)
chmodSync(packagedAudioWorker, 0o755)
chmodSync(packagedOfxWorker, 0o755)

cpSync(path.join(standaloneDir, 'scripts/mcp-launcher.mjs'), path.join(mcpDir, 'launcher.mjs'))
chmodSync(path.join(mcpDir, 'launcher.mjs'), 0o755)
const packagedCommand = path.join(binDir, 'video-editor')
cpSync(path.join(standaloneDir, 'scripts/bin/video-editor'), packagedCommand)
chmodSync(packagedCommand, 0o755)
cpSync(path.join(repoRoot, 'scripts/setup-agent.mjs'), path.join(mcpDir, 'setup-agent.mjs'))
chmodSync(path.join(mcpDir, 'setup-agent.mjs'), 0o755)
mkdirSync(path.join(mcpDir, 'skills/video-editor'), { recursive: true })
copyFileSync(
  path.join(repoRoot, 'skills/video-editor/SKILL.md'),
  path.join(mcpDir, 'skills/video-editor/SKILL.md'),
)
cpSync(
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
const electronDistDir = path.join(desktopDir, 'node_modules/electron/dist')
for (const [srcName, dstName] of [
  ['LICENSE', 'LICENSE.electron.txt'],
  ['LICENSES.chromium.html', 'LICENSES.chromium.html'],
]) {
  const srcPath = path.join(electronDistDir, srcName)
  if (!existsSync(srcPath)) {
    throw new Error(`Missing required Electron notice file at ${srcPath}`)
  }
  copyFileSync(srcPath, path.join(resourcesDir, dstName))
}

console.log('4/6 Bundling vendored LGPL FFmpeg dylibs and ONNX Runtime & rewriting Mach-O rpaths...')
const FFMPEG_DYLIBS = [
  'libavformat.63.dylib',
  'libavcodec.63.dylib',
  'libavutil.61.dylib',
  'libswresample.7.dylib',
]
for (const dylib of FFMPEG_DYLIBS) {
  copyFileSync(realpathSync(path.join(ffmpegLibDir, dylib)), path.join(ffmpegBundleDir, dylib))
}
for (const notice of ['COPYING.LGPLv2.1', 'NOTICE.txt']) {
  const src = path.join(ffmpegRootDir, notice)
  if (!existsSync(src)) {
    throw new Error(`Missing required FFmpeg notice file at ${src}`)
  }
  copyFileSync(realpathSync(src), path.join(ffmpegBundleDir, notice))
}

rewriteBinaryRpaths(packagedAddon, '@loader_path/../ffmpeg', '@loader_path/editor_bridge.node')
execFileSync('install_name_tool', ['-id', '@loader_path/editor_surface_table.node', packagedSurfaceAddon], { stdio: 'inherit' })
rewriteBinaryRpaths(packagedEditor, '@loader_path/../ffmpeg')
rewriteBinaryRpaths(packagedAudioWorker, '@loader_path/../ffmpeg')
rewriteBinaryRpaths(packagedOfxWorker, '@loader_path/../ffmpeg')

assertSelfContainedMachO(packagedAddon, 'editor_bridge.node')
assertSelfContainedMachO(packagedSurfaceAddon, 'editor_surface_table.node')
assertSelfContainedMachO(packagedEditor, 'bin/editor')
assertSelfContainedMachO(packagedAudioWorker, 'bin/editor-audio-worker')
assertSelfContainedMachO(packagedOfxWorker, 'bin/editor-ofx-worker')
for (const dylib of FFMPEG_DYLIBS) {
  assertSelfContainedMachO(path.join(ffmpegBundleDir, dylib), dylib)
}

const onnxRuntimeBundleDir = path.join(resourcesDir, 'onnxruntime')
mkdirSync(onnxRuntimeBundleDir, { recursive: true })
for (const name of ONNXRUNTIME_FILES) {
  copyFileSync(path.join(onnxRuntimeDir, name), path.join(onnxRuntimeBundleDir, name))
}
const packagedOnnxRuntime = path.join(onnxRuntimeBundleDir, 'libonnxruntime.dylib')
execFileSync('codesign', ['--force', '--sign', '-', packagedOnnxRuntime], { stdio: 'inherit' })
assertSelfContainedMachO(packagedOnnxRuntime, 'onnxruntime/libonnxruntime.dylib')

const beatModelBundleDir = path.join(resourcesDir, 'models/beat-this-small')
mkdirSync(beatModelBundleDir, { recursive: true })
for (const name of BEAT_MODEL_FILES) {
  copyFileSync(path.join(beatModelDir, name), path.join(beatModelBundleDir, name))
}

// The app copies these into the user's projects on its first start.
cpSync(path.join(repoRoot, 'docs/examples/library'), path.join(resourcesDir, 'examples'), { recursive: true })

const ocioBundleDir = path.join(resourcesDir, 'ocio')
mkdirSync(ocioBundleDir, { recursive: true })
copyFileSync(realpathSync(path.join(ocioDir, 'NOTICE.txt')), path.join(ocioBundleDir, 'NOTICE.txt'))
cpSync(realpathSync(path.join(ocioDir, 'LICENSES')), path.join(ocioBundleDir, 'LICENSES'), {
  recursive: true,
})

const fixture = path.join(repoRoot, 'crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4')
const probeOut = execFileSync(packagedEditor, ['probe', fixture], { encoding: 'utf8' })
const probed = JSON.parse(probeOut)
if (probed.mediaType !== 'video' || !probed.width) {
  throw new Error(`Unexpected packaged probe output: ${probeOut}`)
}

console.log('5/6 Updating Info.plist metadata and generating app icon...')
const plist = path.join(contentsDir, 'Info.plist')
const plutilReplace = (key, value) =>
  execFileSync('plutil', ['-replace', key, '-string', value, plist], { stdio: 'inherit' })

const electronExe = path.join(contentsDir, 'MacOS', 'Electron')
const standaloneExe = path.join(contentsDir, 'MacOS', 'Video Editor')
if (existsSync(electronExe)) renameSync(electronExe, standaloneExe)

plutilReplace('CFBundleExecutable', 'Video Editor')
plutilReplace('CFBundleName', 'Video Editor')
plutilReplace('CFBundleDisplayName', 'Video Editor')
plutilReplace('CFBundleIdentifier', 'dev.matteodante.video-editor')
plutilReplace('CFBundleShortVersionString', appVersion)
plutilReplace('CFBundleVersion', appVersion)
plutilReplace('LSApplicationCategoryType', 'public.app-category.video')
plutilReplace('NSMicrophoneUsageDescription', 'Video Editor uses the microphone to record voiceover clips.')

if (!generateIcns(path.join(resourcesDir, 'electron.icns'))) {
  rmSync(appBundle, { recursive: true, force: true })
  throw new Error('Could not make the app icon: it needs Google Chrome (or CHROME_PATH) and the app-icon.svg, and would otherwise ship Electron\'s icon')
}
plutilReplace('CFBundleIconFile', 'electron.icns')

for (const unusedKey of [
  'ElectronAsarIntegrity',
  'NSAppTransportSecurity',
  'NSCameraUsageDescription',
  'NSBluetoothAlwaysUsageDescription',
  'NSBluetoothPeripheralUsageDescription',
  'NSAudioCaptureUsageDescription',
]) {
  spawnSync('plutil', ['-remove', unusedKey, plist], { stdio: 'ignore' })
}

console.log('6/6 Ad-hoc signing, verifying, and scanning bundle...')
execFileSync('codesign', ['--force', '--deep', '--sign', '-', appBundle], { stdio: 'inherit' })
execFileSync('codesign', ['--verify', '--deep', '--strict', appBundle], { stdio: 'inherit' })
const commandOut = execFileSync(packagedCommand, ['probe', fixture], { encoding: 'utf8' })
if (JSON.parse(commandOut).width !== probed.width) {
  throw new Error(`Unexpected output of the packaged command: ${commandOut}`)
}
scanPackagedBundle(appBundle, { repoRoot })

const bundleBytes = execFileSync('du', ['-sh', appBundle], { encoding: 'utf8' }).trim().split(/\s+/)[0]
console.log(
  `package:mac: OK (${appBundle}, size=${bundleBytes}, addon=${Math.round(statSync(packagedAddon).size / 1024)}KB)`,
)
