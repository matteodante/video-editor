export type { FixtureType } from '@/features/project-bundle/services/test-fixtures'
export {
  getBundleExtension,
  getSnapshotJsonExtension,
} from '@/features/project-bundle/types/bundle'

export const importBundleExportDialog = () =>
  import('@/features/project-bundle/components/bundle-export-dialog')
export const importCollectProjectDialog = () =>
  import('@/features/project-bundle/components/collect-project-dialog')
export const importTestFixtures = () => import('@/features/project-bundle/services/test-fixtures')
export const importJsonExportService = () =>
  import('@/features/project-bundle/services/json-export-service')
export const importJsonImportService = () =>
  import('@/features/project-bundle/services/json-import-service')
