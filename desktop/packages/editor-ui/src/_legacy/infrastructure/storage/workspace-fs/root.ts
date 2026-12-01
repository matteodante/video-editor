/**
 * Active workspace folder root (native disk path).
 *
 * `setWorkspaceRoot` is called once by WorkspaceGate from the native
 * Electron host bridge (`window.editorHost.workspace.getState()`), and
 * again when the user switches workspace folder.
 */

export type WorkspaceRoot = string

let activeRoot: WorkspaceRoot | null = null
let activeCachePath: string | null = null

export function setWorkspaceRoot(root: WorkspaceRoot | null): void {
  activeRoot = root ? root : null
}

export function getWorkspaceRoot(): WorkspaceRoot | null {
  return activeRoot
}

export function setWorkspaceCachePath(cachePath: string | null): void {
  activeCachePath = cachePath ? cachePath : null
}

export function getWorkspaceCachePath(): string | null {
  return activeCachePath
}

export function requireWorkspaceRoot(): WorkspaceRoot {
  if (!activeRoot) {
    throw new Error(
      'Workspace root is not set. The app must render <WorkspaceGate> before any storage operation runs.',
    )
  }
  return activeRoot
}

type PermissionLostListener = () => void
const permissionLostListeners = new Set<PermissionLostListener>()

export function onPermissionLost(listener: PermissionLostListener): () => void {
  permissionLostListeners.add(listener)
  return () => permissionLostListeners.delete(listener)
}

export function notifyPermissionLost(): void {
  for (const listener of permissionLostListeners) {
    listener()
  }
}
