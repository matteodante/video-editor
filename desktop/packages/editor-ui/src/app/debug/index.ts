import type { Project } from '@/types/project'
import { getProject } from '@/infrastructure/storage'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'

interface ProjectDebugAPI {
  getProject: (projectId: string) => Promise<Project | undefined>
  capturePreviewPng: () => Promise<string | null>
}

export function initializeDebugUtils(): void {
  const api: ProjectDebugAPI = {
    getProject: async (projectId) => getProject(projectId),
    capturePreviewPng: async () => {
      const capture = usePreviewBridgeStore.getState().captureFrame
      if (!capture) return null
      return capture({ format: 'image/png' })
    },
  }
  ;(window as unknown as { __DEBUG__: ProjectDebugAPI }).__DEBUG__ = api
}

declare global {
  interface Window {
    __DEBUG__?: ProjectDebugAPI
  }
}
