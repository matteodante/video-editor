import { createFileRoute, Navigate } from '@tanstack/react-router'

export const Route = createFileRoute('/projects/$projectId')({
  component: ProjectRouteRedirect,
})

function ProjectRouteRedirect() {
  const { projectId } = Route.useParams()

  return <Navigate to="/editor/$projectId" params={{ projectId }} replace />
}
