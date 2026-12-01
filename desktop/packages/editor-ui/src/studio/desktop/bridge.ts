/**
 * Access to the desktop shell's preload API.
 *
 * `@editor/electron-main` exposes `window.editorHost` from its preload script.
 */

import type {
  HostBridge,
  NativeFilesBridge,
  WorkspaceBridge,
} from '@editor/host-bridge'

export interface DesktopBridge {
  readonly version: 1
  readonly platform: 'darwin' | 'win32' | 'linux'
  /** Absolute path of a File that comes from the local disk, '' otherwise. */
  getPathForFile(file: File): string
}

declare global {
  interface Window {
    editorHost?: HostBridge
    dronecleanDesktop?: DesktopBridge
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

/** Compatibility helper returning desktop path resolution via either bridge. */
export function getDesktopBridge(): DesktopBridge | undefined {
  if (typeof window === 'undefined') return undefined
  const bridge = window.dronecleanDesktop
  if (bridge?.version === 1) return bridge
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
