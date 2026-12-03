import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const standaloneDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const { version } = JSON.parse(readFileSync(path.join(standaloneDir, 'package.json'), 'utf8'))

if (typeof version !== 'string' || !/^\d+\.\d+\.\d+$/.test(version)) {
  throw new Error(`desktop/apps/standalone/package.json: "version" must be MAJOR.MINOR.PATCH, got ${JSON.stringify(version)}`)
}

/** Video Editor's version: `desktop/apps/standalone/package.json` is its one source, for the app bundles and the installer. */
export const appVersion = version

/** Refuses to build an installer from a bundle that a packager staged for another version. */
export function assertBundledVersion(bundled, bundle) {
  if (bundled !== appVersion) {
    throw new Error(`${bundle} was packaged as ${JSON.stringify(bundled)}, but package.json says ${appVersion}: package it again`)
  }
}
