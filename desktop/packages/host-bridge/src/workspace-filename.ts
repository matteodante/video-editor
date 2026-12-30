// eslint-disable-next-line no-control-regex -- control chars are exactly what we want to strip
const INVALID_FILENAME_CHARS = /[<>:"/\\|?*\u0000-\u001F]/g

const WINDOWS_RESERVED_NAMES = new Set([
  'CON',
  'PRN',
  'AUX',
  'NUL',
  'COM1',
  'COM2',
  'COM3',
  'COM4',
  'COM5',
  'COM6',
  'COM7',
  'COM8',
  'COM9',
  'LPT1',
  'LPT2',
  'LPT3',
  'LPT4',
  'LPT5',
  'LPT6',
  'LPT7',
  'LPT8',
  'LPT9',
])

const MAX_FILENAME_LENGTH = 200

export function sanitizeWorkspaceFileName(fileName: string, fallback = 'source.bin'): string {
  const trimmed = (fileName ?? '').replace(/^\s+|[\s.]+$/g, '')
  if (!trimmed) return fallback

  let cleaned = trimmed.replace(INVALID_FILENAME_CHARS, '_')

  const dot = cleaned.lastIndexOf('.')
  const hasExt = dot > 0 && dot < cleaned.length - 1
  const stem = hasExt ? cleaned.slice(0, dot) : cleaned
  const ext = hasExt ? cleaned.slice(dot) : ''

  const stemBudget = Math.max(1, MAX_FILENAME_LENGTH - ext.length)
  const bounded = stem.length > stemBudget ? stem.slice(0, stemBudget) : stem

  // Windows reserves the name before the first dot, so "CON.1.mp4" is as forbidden as "CON".
  const device = bounded.split('.', 1)[0]!
  const isReserved = WINDOWS_RESERVED_NAMES.has(device.trimEnd().toUpperCase())
  cleaned = `${isReserved ? `${device}_${bounded.slice(device.length)}` : bounded}${ext}`

  return cleaned || fallback
}

export function mediaSourceFileName(fileName: string): string {
  const name = sanitizeWorkspaceFileName(fileName)
  return /^(metadata\.json|thumbnail\.jpg|thumbnail\.meta\.json|source\.link\.json|cache)$/i.test(name)
    ? `source-${name}`
    : name
}
