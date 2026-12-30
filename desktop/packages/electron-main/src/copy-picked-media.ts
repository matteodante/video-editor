import { randomUUID } from 'node:crypto'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import { mediaSourceFileName, type NativeFileInfo, type PickedMedia } from '@editor/host-bridge'
import { retryOnBusy, sameFsPath, type WorkspaceFs } from './workspace-fs'

export async function copyPickedMedia(
  workspace: WorkspaceFs, root: string | null, files: readonly PickedMedia[],
): Promise<PickedMedia[]> {
  const results: PickedMedia[] = []
  const rollback = async (): Promise<PickedMedia[]> => {
    await Promise.all(results.map(async (file) => {
      if (file.workspaceMediaId) await discardCopy(file.path)
    }))
    return files.map((file) => file.importError ? file : { ...file, importError: 'copy' })
  }
  const isActive = () => {
    try {
      return root !== null && sameFsPath(root, workspace.resolveInside('.'))
    } catch {
      return false
    }
  }

  for (const file of files) {
    if (file.importError) {
      results.push(file)
      continue
    }
    if (!root || !isActive()) return rollback()
    try {
      results.push(await copyFile(workspace, root, file))
    } catch {
      results.push({ ...file, importError: 'copy' })
    }
    if (!isActive()) return rollback()
  }
  return results
}

async function discardCopy(file: string): Promise<void> {
  await retryOnBusy(() => fs.rm(file, { force: true }))
  await retryOnBusy(() => fs.rmdir(path.dirname(file)))
}

async function copyFile(workspace: WorkspaceFs, root: string, file: NativeFileInfo): Promise<PickedMedia> {
  const media = path.join(root, 'media')
  await fs.mkdir(media, { recursive: true })
  if (!sameFsPath(await fs.realpath(media), path.join(await fs.realpath(root), 'media'))) {
    throw new Error('Redirected workspace media directory')
  }

  const workspaceMediaId = randomUUID()
  const directory = path.join(media, workspaceMediaId)
  const destination = path.join(directory, mediaSourceFileName(file.name))
  const partial = path.join(directory, `.${randomUUID()}.partial`)
  await fs.mkdir(directory)
  try {
    await fs.copyFile(file.path, partial, fs.constants.COPYFILE_EXCL | fs.constants.COPYFILE_FICLONE)
    const source = await fs.stat(file.path)
    const copy = await fs.stat(partial)
    if (!copy.isFile() || copy.size !== file.size || source.size !== file.size ||
        source.mtimeMs !== file.mtimeMs || !sameFsPath(root, workspace.resolveInside('.'))) {
      throw new Error('Source or workspace changed during import')
    }
    await retryOnBusy(() => fs.rename(partial, destination))
    return { ...file, path: destination, workspaceMediaId }
  } catch (error) {
    await discardCopy(partial)
    throw error
  }
}
