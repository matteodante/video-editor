export class ProjectNotFoundError extends Error {
  readonly projectId: string

  constructor(projectId: string) {
    super(`Project not found: ${projectId}`)
    this.name = 'ProjectNotFoundError'
    this.projectId = projectId
  }
}

export function getProjectNotFoundError(error: unknown): ProjectNotFoundError | null {
  return error instanceof ProjectNotFoundError ? error : null
}

export function getStorageFailureName(error: unknown): string | null {
  if (error instanceof DOMException) return error.name
  if (error instanceof Error && error.cause instanceof DOMException) {
    return error.cause.name
  }
  return null
}

export function formatRouteErrorDetails(error: unknown, pageUrl: string): string {
  if (!(error instanceof Error)) {
    return [`Page: ${pageUrl}`, `Error: ${String(error)}`].join('\n')
  }

  const lines = [`Page: ${pageUrl}`, `Error: ${error.name}: ${error.message}`]
  if (error.stack) lines.push('', 'Stack:', error.stack)
  return lines.join('\n')
}
