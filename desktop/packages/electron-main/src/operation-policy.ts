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

// Gate every mutating workspace write; project.json uses wrapSave when provided.
export async function workspaceWrite<T>(policy: OperationPolicy, file: string, write: () => Promise<T>) {
  const segments = path.posix
    .normalize(file.replaceAll('\\', '/'))
    .replace(/^\/+/, '')
    .toLowerCase()
    .split('/')
    .filter(Boolean)
  const [root, id, entry] = segments
  if (root === 'projects' && id && entry === 'project.json' && segments.length === 3) {
    return saveProject(policy, write)
  }
  if (root === 'exports' || (root === 'projects' && id && entry === 'exports')) {
    await authorize(policy, 'export')
    return write()
  }
  await authorize(policy, 'edit')
  return write()
}
