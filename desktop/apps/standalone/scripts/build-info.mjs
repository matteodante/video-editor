import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'

/**
 * Where a build came from. `build-info.json` goes inside the packaged app; `<installer>.build.json` goes beside the
 * installer with the installer's own SHA-256, so a release upload can check that every file of a release was built from
 * one commit of a clean tree.
 */
/**
 * A source archive has no .git, and may be unpacked inside some other checkout, so its own SOURCE-COMMIT file (written by
 * scripts/make-source-archive.mjs) wins over whatever git would say. Without either, the build goes ahead and records an
 * unknown commit as dirty, which the release upload refuses.
 */
function provenance(repoRoot) {
  if (existsSync(path.join(repoRoot, '.git'))) {
    try {
      const git = (...args) => execFileSync('git', args, { cwd: repoRoot, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
      return { commit: git('rev-parse', 'HEAD'), dirty: git('status', '--porcelain', '--untracked-files=no') !== '' }
    } catch {
      console.warn('build-info: git checkout unreadable; recording an unknown commit')
      return { commit: 'unknown', dirty: true }
    }
  }
  for (const dir of [repoRoot, path.dirname(repoRoot)]) {
    const file = path.join(dir, 'SOURCE-COMMIT')
    if (existsSync(file)) {
      const commit = readFileSync(file, 'utf8').trim()
      if (/^[0-9a-f]{40}$/.test(commit)) return { commit, dirty: false }
    }
  }
  console.warn('build-info: no git checkout and no SOURCE-COMMIT file; recording an unknown commit')
  return { commit: 'unknown', dirty: true }
}

export function writeBuildInfo(repoRoot, appDir, version, extra = {}) {
  const info = { ...extra, version, ...provenance(repoRoot) }
  if (info.dirty) {
    console.warn('build-info: the commit is unknown or the working tree has uncommitted changes; the release upload will refuse this build')
  }
  writeFileSync(path.join(appDir, 'build-info.json'), `${JSON.stringify(info, null, 2)}\n`)
  return info
}

export function writeInstallerManifest(installerPath, appBuildInfoPath, validate) {
  const info = JSON.parse(readFileSync(appBuildInfoPath, 'utf8'))
  if (typeof validate === 'function') validate(info)
  const sha256 = createHash('sha256').update(readFileSync(installerPath)).digest('hex')
  const manifest = { file: path.basename(installerPath), sha256, ...info }
  writeFileSync(`${installerPath}.build.json`, `${JSON.stringify(manifest, null, 2)}\n`)
  return manifest
}
