import { createRootRoute, Outlet } from '@tanstack/react-router'
import { RenderQueuePersistence } from '@/features/export/components/render-queue-persistence'
import { RenderQueueRunner } from '@/features/export/components/render-queue-runner'
import { useProjectStore } from '@/features/projects/stores/project-store'

function AppRoot() {
  const projectId = useProjectStore((state) => state.currentProject?.id)
  return (
    <>
      <Outlet />
      {projectId !== undefined && <RenderQueuePersistence projectId={projectId} />}
      <RenderQueueRunner />
    </>
  )
}

export const Route = createRootRoute({
  component: AppRoot,
})
