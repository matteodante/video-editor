import { createFileRoute } from '@tanstack/react-router'
import { blobUrlManager } from '@/infrastructure/browser/blob-url-manager'
import { clearPendingMediaRequests } from '@/features/media-library/utils/media-resolver-requests'
import { useProjectStore } from '@/features/projects/stores/project-store'

export const Route = createFileRoute('/projects/')({
  beforeLoad: async () => {
    blobUrlManager.releaseAll()
    clearPendingMediaRequests()
    await useProjectStore.getState().loadProjects()
  },
})
