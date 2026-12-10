import { createFileRoute } from '@tanstack/react-router'
import { ProjectNotFoundError } from '@/app/route-error-cause'

export const Route = createFileRoute('/editor/$projectId')({
  gcTime: 0,
  preloadGcTime: 0,
  loader: async ({ params }) => {
    const [{ CANONICAL_SCHEMA_VERSION, requiresLegacyUpgrade }, { getProject }] = await Promise.all([
      import('@/shared/projects/migrations'),
      import('@/infrastructure/storage'),
    ])
    const project = await getProject(params.projectId)

    if (!project) {
      throw new ProjectNotFoundError(params.projectId)
    }

    const storedSchemaVersion = project.schemaVersion ?? 1

    return {
      project: {
        id: project.id,
        name: project.name,
        width: project.metadata.width,
        height: project.metadata.height,
        fps: project.metadata.fps,
        backgroundColor: project.metadata.backgroundColor,
        workingFormat: project.metadata.workingFormat,
        colorManagement: project.metadata.colorManagement,
      },
      migration: {
        storedSchemaVersion,
        currentSchemaVersion: CANONICAL_SCHEMA_VERSION,
        requiresUpgrade: requiresLegacyUpgrade(project.schemaVersion),
      },
    }
  },
})
