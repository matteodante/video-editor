import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'

/**
 * Where a build came from. `build-info.json` goes inside the packaged app; `<installer>.build.json` goes beside the
 * installer with the installer's own SHA-256, so a release upload can check that every file of a release was built from
 * one commit of a clean tree.
 */
export function writeBuildInfo(repoRoot, appDir, version) {
  const git = (...args) => execFileSync('git', args, { cwd: repoRoot, encoding: 'utf8' }).trim()
  const info = {
    version,
    commit: git('rev-parse', 'HEAD'),
    dirty: git('status', '--porcelain', '--untracked-files=no') !== '',
  }
  if (info.dirty) {
    console.warn('build-info: the working tree has uncommitted changes; the release upload will refuse this build')
  }
  writeFileSync(path.join(appDir, 'build-info.json'), `${JSON.stringify(info, null, 2)}\n`)
  return info
}

export function writeInstallerManifest(installerPath, appBuildInfoPath) {
  const info = JSON.parse(readFileSync(appBuildInfoPath, 'utf8'))
  const sha256 = createHash('sha256').update(readFileSync(installerPath)).digest('hex')
  const manifest = { file: path.basename(installerPath), sha256, ...info }
  writeFileSync(`${installerPath}.build.json`, `${JSON.stringify(manifest, null, 2)}\n`)
  return manifest
}
