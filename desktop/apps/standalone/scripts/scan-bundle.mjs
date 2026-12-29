import { readdirSync, readFileSync, statSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { pathToFileURL } from 'node:url'

const OWN_BINARIES =
  /^(editor_bridge\.node|editor_surface_table\.node|editor(\.exe)?|editor-audio-worker(\.exe)?|editor-ofx-worker(\.exe)?|libeditor_addon\.dylib)$/

function buildNeedles(repoRoot, extra = []) {
  const needles = new Map()
  const add = (value) => {
    if (!value || value.length < 4) return
    for (const candidate of [value, value.replaceAll('\\', '/'), value.replaceAll('/', '\\')]) {
      const key = candidate.toLowerCase()
      if (!needles.has(key)) needles.set(key, candidate)
    }
  }
  const addVolume = (p) => {
    const volMatch = /^\/Volumes\/([^/]+)/.exec(p || '')
    if (volMatch?.[1]) add(`/Volumes/${volMatch[1]}`)
  }

  const home = os.homedir()
  add(home)
  add(repoRoot)
  addVolume(repoRoot)

  const cargoTarget = process.env.CARGO_TARGET_DIR
  if (cargoTarget) {
    add(cargoTarget)
    addVolume(cargoTarget)
  }

  const user = os.userInfo().username
  if (user && user.length >= 3) {
    add(`/Users/${user}`)
    add(`/home/${user}`)
    add(`C:\\Users\\${user}`)
    add(`C:/Users/${user}`)
  }

  const host = os.hostname().replace(/\.local$/i, '')
  if (
    host &&
    host.length >= 4 &&
    !/^(localhost|runner|mac|mac-?mini|macbook(-?(pro|air))?|imac|mac-?studio|win|pc)$/i.test(host)
  ) {
    add(host)
  }

  for (const item of extra) add(item)
  if (process.env.BUNDLE_SCAN_EXTRA_NEEDLES) {
    for (const item of process.env.BUNDLE_SCAN_EXTRA_NEEDLES.split(',')) {
      add(item.trim())
    }
  }
  return [...needles.values()]
}

function walkFiles(dir, { excludedFileNamePattern = null, excludedErrorLabel = 'bundle-scan: excluded payload' } = {}, out = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (excludedFileNamePattern && excludedFileNamePattern.test(entry.name)) {
      throw new Error(`${excludedErrorLabel}: ${path.join(dir, entry.name)}`)
    }
    if (entry.isSymbolicLink()) continue
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) walkFiles(full, { excludedFileNamePattern, excludedErrorLabel }, out)
    else if (entry.isFile()) out.push(full)
  }
  return out
}

function findHits(buf, asciiLower, needle) {
  const lower = needle.toLowerCase()
  const utf8 = Buffer.from(lower, 'utf8')
  const utf16 = Buffer.from(lower, 'utf16le')
  const hits = []
  for (const pat of [utf8, utf16]) {
    let pos = 0
    while (pos <= asciiLower.length - pat.length) {
      const idx = asciiLower.indexOf(pat, pos)
      if (idx === -1) break
      let start = Math.max(0, idx - 48)
      if (pat === utf16 && (idx - start) % 2 !== 0) start++
      const end = Math.min(buf.length, idx + pat.length + 72)
      const slice = buf.subarray(start, end)
      const sample =
        pat === utf16
          ? slice.toString('utf16le').replace(/\0/g, '.')
          : slice.toString('latin1').replace(/\0/g, '.')
      hits.push(sample)
      if (hits.length >= 3) break
      pos = idx + pat.length
    }
    if (hits.length >= 3) break
  }
  return hits
}

export function scanPackagedBundle(
  appRoot,
  {
    repoRoot,
    extraNeedles = [],
    ownBinaries = OWN_BINARIES,
    excludedFileNamePattern = null,
    excludedContentNeedles = [],
    isExcludedTextTarget = null,
    excludedErrorLabel = 'bundle-scan: excluded payload',
  } = {},
) {
  const hasExcludedChecks = Boolean(excludedFileNamePattern || excludedContentNeedles.length > 0)
  const skipPrivate = process.env.SKIP_BUNDLE_SCAN === '1'
  if (skipPrivate && !hasExcludedChecks) {
    console.log('bundle-scan: skipped (SKIP_BUNDLE_SCAN=1)')
    return
  }
  const files = walkFiles(appRoot, { excludedFileNamePattern, excludedErrorLabel })
  if (skipPrivate) console.log('bundle-scan: private path scan skipped (SKIP_BUNDLE_SCAN=1)')
  const needles = skipPrivate ? [] : buildNeedles(repoRoot, extraNeedles)
  let ownBinariesCount = 0
  let unexpected = 0

  for (const file of files) {
    const name = path.basename(file)
    const rel = path.relative(appRoot, file)
    const isOwnBinary = ownBinaries.test(name)
    const scanExcluded =
      excludedContentNeedles.length > 0 &&
      (isOwnBinary || (typeof isExcludedTextTarget === 'function' && isExcludedTextTarget(rel, name)))
    if (isOwnBinary) ownBinariesCount++
    if (skipPrivate && !scanExcluded) continue
    const size = statSync(file).size
    if (!isOwnBinary && size > 40 * 1024 * 1024) continue
    const buf = readFileSync(file)
    const asciiLower = Buffer.allocUnsafe(buf.length)
    for (let i = 0; i < buf.length; i++) {
      const b = buf[i]
      asciiLower[i] = b >= 65 && b <= 90 ? b + 32 : b
    }
    for (const needle of scanExcluded ? excludedContentNeedles : []) {
      if (findHits(buf, asciiLower, needle).length) {
        throw new Error(`${excludedErrorLabel}: ${needle} in ${rel}`)
      }
    }
    for (const needle of needles) {
      const hits = findHits(buf, asciiLower, needle)
      if (hits.length) {
        unexpected += hits.length
        console.error(`bundle-scan HIT [${needle}] in ${rel}: ${JSON.stringify(hits[0])}`)
      }
    }
  }

  if (ownBinariesCount === 0) {
    throw new Error(`bundle-scan: no native binaries of ours found under ${appRoot}`)
  }
  if (unexpected > 0) {
    throw new Error(`bundle-scan: FAILED (${unexpected} unexpected host/private path hits in ${appRoot})`)
  }
  console.log(`bundle-scan: OK (${files.length} files, ${ownBinariesCount} native binaries, 0 leaks)`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  const appRoot = process.argv[2]
  const repoRoot = process.argv[3] || process.cwd()
  if (!appRoot) {
    console.error('Usage: node scan-bundle.mjs <app-bundle-dir> [repo-root]')
    process.exit(2)
  }
  scanPackagedBundle(path.resolve(appRoot), { repoRoot: path.resolve(repoRoot) })
}
