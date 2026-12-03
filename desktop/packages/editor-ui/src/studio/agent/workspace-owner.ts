export class WorkspaceNotOwnedError extends Error {
  constructor(message = 'Workspace is not owned by this window') {
    super(message)
    this.name = 'WorkspaceNotOwnedError'
  }
}

export async function requireWorkspaceOwnership(): Promise<void> {
  // Single main-process WorkspaceFs coordinates all disk writes atomically.
}
