import { createLogger } from '@/shared/logging/logger'
import { requireWorkspaceRoot, type WorkspaceRoot } from './root'
import { listDirectory } from './fs-primitives'
import { MEDIA_DIR } from './paths'

const logger = createLogger('WorkspaceFS:OrphanSweep')

export interface OrphanSweepReport {
  liveMediaCount: number
  totalRemoved: number
  dryRun: boolean
  durationMs: number
}

export interface OrphanSweepOptions {
  dryRun?: boolean
}

async function countLiveMedia(root: WorkspaceRoot): Promise<number> {
  const entries = await listDirectory(root, [MEDIA_DIR])
  return entries.filter((e) => e.kind === 'directory').length
}

export async function sweepWorkspaceOrphans(
  options: OrphanSweepOptions = {},
): Promise<OrphanSweepReport> {
  const dryRun = options.dryRun ?? false
  const started = Date.now()
  const root = requireWorkspaceRoot()

  const liveMediaCount = await countLiveMedia(root)

  const report: OrphanSweepReport = {
    liveMediaCount,
    totalRemoved: 0,
    dryRun,
    durationMs: Date.now() - started,
  }

  logger.info('Orphan sweep: v2 layout has no orphaned per-media caches')
  return report
}
