import { useRenderQueuePersistence } from '../hooks/use-render-queue-persistence'

export function RenderQueuePersistence({ projectId }: { projectId: string }): null {
  useRenderQueuePersistence(projectId)
  return null
}
