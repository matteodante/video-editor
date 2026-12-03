import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('CacheVersion')

const VERSION_PREFIX = 'cache-version-'

const CACHE_VERSIONS = {
  filmstrip: 9,
  waveform: 4,
  thumbnail: 1,
  media: 1,
} as const

type CacheType = keyof typeof CACHE_VERSIONS

interface CacheMigration {
  needsMigration: boolean
  oldVersion: number | null
  newVersion: number
  markComplete: () => void
}

export function getCacheMigration(cacheType: CacheType): CacheMigration {
  const key = `${VERSION_PREFIX}${cacheType}`
  const stored = localStorage.getItem(key)
  const oldVersion = stored ? parseInt(stored, 10) : null
  const newVersion = CACHE_VERSIONS[cacheType]

  const needsMigration = oldVersion !== newVersion

  return {
    needsMigration,
    oldVersion,
    newVersion,
    markComplete: () => {
      localStorage.setItem(key, newVersion.toString())
      if (needsMigration) {
        const from = oldVersion ?? 'none'
        logger.debug(`${cacheType} cache migrated: v${from} → v${newVersion}`)
      }
    },
  }
}
