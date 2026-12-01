/**
 * Workspace write guard on native desktop.
 *
 * All workspace writes go through the single main-process `WorkspaceFs`
 * instance with atomic `tmp -> fsync -> rename`, so multi-tab browser ownership
 * locks and `.droneclean/owner.json` polling are not needed.
 */

export class WorkspaceNotOwnedError extends Error {
  constructor(message = 'Workspace is not owned by this window') {
    super(message)
    this.name = 'WorkspaceNotOwnedError'
  }
}

export async function requireWorkspaceOwnership(): Promise<void> {
  // Single main-process WorkspaceFs coordinates all disk writes atomically.
}
