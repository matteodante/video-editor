// Access only the existing model store. Inspection never creates directories or starts the TTS worker.
const STORE = 'nano-reader-browser-model-store'
const PACK = 'freecut-moss-tts'

export function supportsMossCache(): boolean {
  return typeof navigator !== 'undefined' && typeof navigator.storage?.getDirectory === 'function'
}

async function visitFiles(directory: FileSystemDirectoryHandle, result: { entryCount: number; totalBytes: number }) {
  for await (const entry of directory.values()) {
    if (entry.kind === 'directory') await visitFiles(entry as FileSystemDirectoryHandle, result)
    else {
      result.totalBytes += (await (entry as FileSystemFileHandle).getFile()).size
      result.entryCount++
    }
  }
}

export async function inspectMossCache() {
  const result = { entryCount: 0, totalBytes: 0 }
  try {
    const root = await navigator.storage.getDirectory()
    const store = await root.getDirectoryHandle(STORE)
    await visitFiles(await store.getDirectoryHandle(PACK), result)
  } catch (error) {
    if (!(error instanceof DOMException && error.name === 'NotFoundError')) throw error
  }
  return result
}

export async function clearMossCache(): Promise<boolean> {
  if (!supportsMossCache()) return false
  try {
    const root = await navigator.storage.getDirectory()
    const store = await root.getDirectoryHandle(STORE)
    await store.removeEntry(PACK, { recursive: true })
    return true
  } catch (error) {
    if (error instanceof DOMException && error.name === 'NotFoundError') return false
    throw error
  }
}
