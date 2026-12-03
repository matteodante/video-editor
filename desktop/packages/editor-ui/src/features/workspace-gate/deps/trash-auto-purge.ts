import { createLogger } from '@/shared/logging/logger'
import { DEFAULT_TRASH_TTL_MS, sweepTrashOlderThan } from '@/_legacy/infrastructure/storage'
import { useProjectStore } from './projects-contract'

const logger = createLogger('TrashAutoPurge')

export async function autoPurgeExpiredTrash(ttlMs: number = DEFAULT_TRASH_TTL_MS): Promise<void> {
  try {
    const { permanentlyDeleteProject } = useProjectStore.getState()
    const purged = await sweepTrashOlderThan(ttlMs, async (id) => {
      await permanentlyDeleteProject(id)
    })
    if (purged.length > 0) {
      logger.info(`Auto-purge removed ${purged.length} trashed project(s) past TTL`)
      await useProjectStore.getState().loadProjects()
    }
  } catch (error) {
    logger.warn('autoPurgeExpiredTrash failed', error)
  }
}
