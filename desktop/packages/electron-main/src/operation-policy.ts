import path from 'node:path'
import type { IpcMain } from 'electron'
import type { WorkspaceFs } from './workspace-fs'

export interface OperationPolicy {
  authorizeOperation?: (action: 'edit' | 'export') => Promise<{ allowed: boolean; reason?: string }>
  wrapSave?: <T>(save: () => Promise<T>) => Promise<T>
  onReady?: (context: { ipcMain: IpcMain; workspaceFs: WorkspaceFs }) => void | Promise<void>
}

export async function authorize(policy: OperationPolicy, action: 'edit' | 'export') {
  if (!policy.authorizeOperation) return
  const result = await policy.authorizeOperation(action)
  if (result.allowed !== true) throw new Error(result.reason || 'Operation denied')
}

export async function saveProject<T>(policy: OperationPolicy, save: () => Promise<T>) {
  if (policy.wrapSave) return policy.wrapSave(save)
  await authorize(policy, 'edit')
  return save()
}

// Keep preview caches, backup copies and library indexing available in read-only mode.
export async function workspaceWrite<T>(policy: OperationPolicy, file: string, write: () => Promise<T>) {
  const [root, , entry] = path.posix.normalize(file.replaceAll('\\', '/')).toLowerCase().split('/')
  if (root === 'projects' && entry !== 'backups' && entry !== 'cache' && entry !== 'thumbnail.jpg') {
    if (entry === 'project.json') return saveProject(policy, write)
    await authorize(policy, 'edit')
  }
  return write()
}
