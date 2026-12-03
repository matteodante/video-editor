import { requireWorkspaceRoot } from './root'
import { readJson, writeJsonAtomic } from './fs-primitives'
import { projectRenderQueuePath } from './paths'

export function loadRenderQueue<T>(projectId: string): Promise<T | null> {
  return readJson<T>(requireWorkspaceRoot(), projectRenderQueuePath(projectId))
}

export async function saveRenderQueue(projectId: string, data: unknown): Promise<void> {
  await writeJsonAtomic(requireWorkspaceRoot(), projectRenderQueuePath(projectId), data)
}
