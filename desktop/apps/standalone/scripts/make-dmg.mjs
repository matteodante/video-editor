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
import { fileURLToPath, pathToFileURL } from 'node:url'
import { assertBundledVersion } from './app-version.mjs'
import { writeInstallerManifest } from './build-info.mjs'

export function makeDmg({
  appName,
  outDir,
  dmgFileName,
  packageHint,
  beforePackage,
  checkBundledVersion,
  writeManifest,
}) {
  if (process.platform !== 'darwin') {
    console.error('package:dmg only runs on macOS')
    process.exit(1)
  }

  const appBundle = path.join(outDir, `${appName}.app`)
  const stageDir = path.join(outDir, '.dmg-stage')
  const dmgPath = path.join(outDir, dmgFileName)

  if (!existsSync(appBundle)) {
    console.error(`Missing app bundle: ${appBundle}\nRun "${packageHint}" first.`)
    process.exit(1)
  }
  if (typeof beforePackage === 'function') beforePackage(appBundle)
  checkBundledVersion(
    execFileSync(
      'plutil',
      ['-extract', 'CFBundleShortVersionString', 'raw', '-o', '-', path.join(appBundle, 'Contents', 'Info.plist')],
      { encoding: 'utf8' },
    ).trim(),
    appBundle,
  )

  rmSync(stageDir, { recursive: true, force: true })
  rmSync(dmgPath, { force: true })
  mkdirSync(stageDir, { recursive: true })

  try {
    execFileSync('ditto', [appBundle, path.join(stageDir, `${appName}.app`)], {
      stdio: 'inherit',
    })
    symlinkSync('/Applications', path.join(stageDir, 'Applications'))
    execFileSync(
      'hdiutil',
      ['create', '-volname', appName, '-srcfolder', stageDir, '-ov', '-format', 'UDZO', dmgPath],
      { stdio: 'inherit' },
    )
  } finally {
    rmSync(stageDir, { recursive: true, force: true })
  }

  const { size } = statSync(dmgPath)
  writeManifest(dmgPath, appBundle)
  console.log(`Built ${dmgPath} (${(size / (1024 * 1024)).toFixed(1)} MB)`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  const scriptDir = path.dirname(fileURLToPath(import.meta.url))
  const outDir = path.join(path.resolve(scriptDir, '..'), 'out')
  makeDmg({
    appName: 'Video Editor',
    outDir,
    dmgFileName: 'Video-Editor-arm64.dmg',
    packageHint: 'npm --prefix desktop run package:mac',
    checkBundledVersion: assertBundledVersion,
    writeManifest: (dmgPath, appBundle) =>
      writeInstallerManifest(dmgPath, path.join(appBundle, 'Contents', 'Resources', 'app', 'build-info.json')),
  })
}
