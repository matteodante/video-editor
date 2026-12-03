import { createFileRoute } from '@tanstack/react-router'
import { blobUrlManager } from '@/_legacy/infrastructure/browser/blob-url-manager'
import { clearPendingMediaRequests } from '@/features/media-library/utils/media-resolver-requests'

export const Route = createFileRoute('/projects/')({
  beforeLoad: async () => {
    blobUrlManager.releaseAll()
    clearPendingMediaRequests()
    const { useProjectStore } = await import('@/features/projects/stores/project-store')
    await useProjectStore.getState().loadProjects()
  },
})
