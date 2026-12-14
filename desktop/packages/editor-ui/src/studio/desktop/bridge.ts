import type {
  HostBridge,
  NativeFilesBridge,
  WorkspaceBridge,
} from '@editor/host-bridge'

export interface DesktopBridge {
  readonly version: 1
  readonly platform: 'darwin' | 'win32' | 'linux'
  getPathForFile(file: File): string
}

declare global {
  interface Window {
    editorHost?: HostBridge
  }
}

export function getHostBridge(): HostBridge | undefined {
  if (typeof window === 'undefined') return undefined
  return window.editorHost
}

export function requireHostBridge(): HostBridge {
  const host = getHostBridge()
  if (!host) {
    throw new Error('Desktop HostBridge (window.editorHost) is not available')
  }
  return host
}

export function requireWorkspaceHost(): WorkspaceBridge {
  const workspace = requireHostBridge().workspace
  if (!workspace) {
    throw new Error('Desktop HostBridge.workspace is not available')
  }
  return workspace
}

export function requireNativeFilesHost(): NativeFilesBridge {
  const files = requireHostBridge().files
  if (!files) {
    throw new Error('Desktop HostBridge.files is not available')
  }
  return files
}

/** Reads UTF-8 text from an absolute local file path returned by a native file picker via the local media protocol. */
export async function readNativeTextFile(absPath: string): Promise<string> {
  const files = requireNativeFilesHost()
  const url = await files.mediaUrl(absPath)
  const response = await fetch(url)
  if (!response.ok) {
    throw new Error(`Failed to read native file (${response.status})`)
  }
  return response.text()
}

/** Reads raw bytes as a Blob from an absolute local file path via the local media protocol. */
export async function readNativeFileBlob(absPath: string): Promise<Blob> {
  const files = requireNativeFilesHost()
  const url = await files.mediaUrl(absPath)
  const response = await fetch(url)
  if (!response.ok) {
    throw new Error(`Failed to read native file (${response.status})`)
  }
  return response.blob()
}

export function getDesktopBridge(): DesktopBridge | undefined {
  if (typeof window === 'undefined') return undefined
  const files = window.editorHost?.files
  if (files) {
    const ua = typeof navigator !== 'undefined' ? navigator.userAgent : ''
    const platform: DesktopBridge['platform'] = ua.includes('Windows')
      ? 'win32'
      : ua.includes('Linux')
        ? 'linux'
        : 'darwin'
    return {
      version: 1,
      platform,
      getPathForFile: (file: File) => files.getPathForFile(file),
    }
  }
  return undefined
}
