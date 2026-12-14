export type WorkspaceRoot = string

let activeRoot: WorkspaceRoot | null = null

export function setWorkspaceRoot(root: WorkspaceRoot | null): void {
  activeRoot = root ? root : null
}

export function getWorkspaceRoot(): WorkspaceRoot | null {
  return activeRoot
}

export function requireWorkspaceRoot(): WorkspaceRoot {
  if (!activeRoot) {
    throw new Error(
      'Workspace root is not set. The app must render <WorkspaceGate> before any storage operation runs.',
    )
  }
  return activeRoot
}

