import { createRootRoute, Outlet } from '@tanstack/react-router'
import { RenderQueuePersistence } from '@/features/export/components/render-queue-persistence'
import { RenderQueueRunner } from '@/features/export/components/render-queue-runner'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { AgentActivityNotice } from '@/studio/agent/notice/agent-activity-notice'

function AppRoot() {
  const projectId = useProjectStore((state) => state.currentProject?.id)
  return (
    <>
      <Outlet />
      {projectId !== undefined && <RenderQueuePersistence projectId={projectId} />}
      <RenderQueueRunner />
      <AgentActivityNotice />
    </>
  )
}

export const Route = createRootRoute({
  component: AppRoot,
})
