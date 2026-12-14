const LAST_EDITOR_PROJECT_ID_KEY = 'freecut-last-editor-project-id'

function safeDecodeURIComponent(value: string): string {
  try {
    return decodeURIComponent(value)
  } catch {
    return value
  }
}

export function getEditorProjectIdFromPathname(pathname: string): string | undefined {
  const projectId = pathname.match(/^\/editor\/([^/]+)/)?.[1]
  return projectId ? safeDecodeURIComponent(projectId) : undefined
}

export function rememberLastEditorProjectId(projectId: string): void {
  try {
    window.localStorage.setItem(LAST_EDITOR_PROJECT_ID_KEY, projectId)
  } catch {
    // Ignore restricted-storage failures so bootstrap/reload flows do not crash.
  }
}

