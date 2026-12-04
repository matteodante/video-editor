#!/usr/bin/env node
/**
 * Packages `desktop/apps/standalone/out/Video Editor.app` into a drag-and-drop macOS disk image
 * (`desktop/apps/standalone/out/Video-Editor-arm64.dmg`) containing both the app bundle and an
 * `/Applications` symlink.
 *
 * Usage:
 *   node scripts/make-dmg.mjs
 */
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, rmSync, statSync, symlinkSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { assertBundledVersion } from './app-version.mjs'
import { writeInstallerManifest } from './build-info.mjs'

if (process.platform !== 'darwin') {
  console.error('package:dmg only runs on macOS')
  process.exit(1)
}

const scriptDir = path.dirname(fileURLToPath(import.meta.url))
const standaloneDir = path.resolve(scriptDir, '..')
const outDir = path.join(standaloneDir, 'out')
const appBundle = path.join(outDir, 'Video Editor.app')
const stageDir = path.join(outDir, '.dmg-stage')
const dmgPath = path.join(outDir, 'Video-Editor-arm64.dmg')

if (!existsSync(appBundle)) {
  console.error(`Missing app bundle: ${appBundle}\nRun "npm --prefix desktop run package:mac" first.`)
  process.exit(1)
}
assertBundledVersion(
  execFileSync('plutil', ['-extract', 'CFBundleShortVersionString', 'raw', '-o', '-', path.join(appBundle, 'Contents', 'Info.plist')], {
    encoding: 'utf8',
  }).trim(),
  appBundle,
)

rmSync(stageDir, { recursive: true, force: true })
rmSync(dmgPath, { force: true })
mkdirSync(stageDir, { recursive: true })

try {
  execFileSync('ditto', [appBundle, path.join(stageDir, 'Video Editor.app')], {
    stdio: 'inherit',
  })
  symlinkSync('/Applications', path.join(stageDir, 'Applications'))
  execFileSync(
    'hdiutil',
    ['create', '-volname', 'Video Editor', '-srcfolder', stageDir, '-ov', '-format', 'UDZO', dmgPath],
    { stdio: 'inherit' },
  )
} finally {
  rmSync(stageDir, { recursive: true, force: true })
}

const { size } = statSync(dmgPath)
writeInstallerManifest(dmgPath, path.join(appBundle, 'Contents', 'Resources', 'app', 'build-info.json'))
console.log(`Built ${dmgPath} (${(size / (1024 * 1024)).toFixed(1)} MB)`)
