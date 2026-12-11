import type { IpcMain } from 'electron'

/**
 * IPC channel constants for coordinating native Win32 (`HWND`) and macOS Cocoa (`NSView`) audio
 * plugin editor windows between the Electron main process, renderer mixer UI, and Rust plugin host.
 */
export const PLUGIN_WINDOW_CHANNELS = {
  open: 'editor:audio-plugin-window:open',
  close: 'editor:audio-plugin-window:close',
  closeAll: 'editor:audio-plugin-window:close-all',
  resize: 'editor:audio-plugin-window:resize',
  list: 'editor:audio-plugin-window:list',
  closedEvent: 'editor:audio-plugin-window:closed',
} as const

export type NativePluginWindowPlatform = 'win32Hwnd' | 'cocoaNsView'

export interface PluginWindowOpenRequest {
  readonly stripId: string
  readonly slotId: string
  readonly pluginId: string
  readonly pluginName: string
  readonly width?: number
  readonly height?: number
  readonly resizable?: boolean
}

export interface PluginWindowState {
  readonly windowId: string
  readonly stripId: string
  readonly slotId: string
  readonly pluginId: string
  readonly pluginName: string
  readonly platform: NativePluginWindowPlatform
  readonly nativeHandle: string
  readonly width: number
  readonly height: number
  readonly resizable: boolean
}

export interface PluginContainerWindowOptions {
  readonly width: number
  readonly height: number
  readonly title: string
  readonly resizable: boolean
  readonly minimizable: boolean
  readonly maximizable: boolean
  readonly autoHideMenuBar: boolean
  readonly backgroundColor: string
}

export interface PluginContainerWindowLike {
  isDestroyed(): boolean
  focus(): void
  close(): void
  destroy(): void
  setContentSize(width: number, height: number): void
  getContentSize(): number[]
  getNativeWindowHandle(): Buffer
  on(event: 'closed' | 'resize', listener: () => void): void
}

export interface NativePluginHostAdapter {
  attachPluginGui(params: {
    readonly stripId: string
    readonly slotId: string
    readonly pluginName: string
    readonly platform: NativePluginWindowPlatform
    readonly nativeHandle: string
    readonly width: number
    readonly height: number
    readonly resizable: boolean
  }): Promise<{ width: number; height: number; resizable: boolean } | void>
  resizePluginGui(params: {
    readonly stripId: string
    readonly slotId: string
    readonly width: number
    readonly height: number
  }): Promise<void>
  detachPluginGui(params: { readonly stripId: string; readonly slotId: string }): Promise<void>
}

export interface PluginWindowManagerDeps {
  readonly platform?: NodeJS.Platform
  readonly createWindow: (options: PluginContainerWindowOptions) => PluginContainerWindowLike
  readonly hostAdapter: NativePluginHostAdapter
  readonly onWindowClosed?: (info: { readonly stripId: string; readonly slotId: string }) => void
}

const DEFAULT_WIDTH = 800
const DEFAULT_HEIGHT = 520
const MIN_WIDTH = 240
const MIN_HEIGHT = 160
const MAX_WIDTH = 3840
const MAX_HEIGHT = 2160

function clampDimension(value: number | undefined, fallback: number, min: number, max: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback
  return Math.max(min, Math.min(max, Math.round(value)))
}

/**
 * Decodes Electron's `BrowserWindow.getNativeWindowHandle()` buffer into a platform-tagged 64-bit
 * native window pointer string (`HWND` on Windows, `NSView*` on macOS).
 */
export function decodeNativeWindowHandle(
  handleBuf: Buffer,
  platform: NodeJS.Platform = process.platform,
): { platform: NativePluginWindowPlatform; nativeHandle: string } {
  const nativePlatform: NativePluginWindowPlatform =
    platform === 'darwin' ? 'cocoaNsView' : 'win32Hwnd'
  if (handleBuf.byteLength >= 8) {
    return {
      platform: nativePlatform,
      nativeHandle: handleBuf.readBigUInt64LE(0).toString(),
    }
  }
  if (handleBuf.byteLength >= 4) {
    return {
      platform: nativePlatform,
      nativeHandle: BigInt(handleBuf.readUInt32LE(0)).toString(),
    }
  }
  throw new Error(`Invalid native window handle buffer length (${handleBuf.byteLength} bytes)`)
}

export function pluginWindowKey(stripId: string, slotId: string): string {
  return `${stripId}::${slotId}`
}

interface ManagedPluginWindow {
  readonly key: string
  readonly stripId: string
  readonly slotId: string
  readonly pluginId: string
  readonly pluginName: string
  readonly platform: NativePluginWindowPlatform
  readonly nativeHandle: string
  readonly win: PluginContainerWindowLike
  width: number
  height: number
  resizable: boolean
}

/**
 * Owns dedicated native OS container windows (`HWND` on Windows, `NSView` on macOS) for third-party
 * CLAP, AU, and VST3 plugin editors. Enforces one window per `(stripId, slotId)`, forwards resize
 * events to the isolated native host, tears down automatically on plugin crash, and guarantees zero
 * leaked windows on disposal.
 */
export class PluginWindowManager {
  private readonly deps: PluginWindowManagerDeps
  private readonly windows = new Map<string, ManagedPluginWindow>()
  private disposed = false

  constructor(deps: PluginWindowManagerDeps) {
    this.deps = deps
  }

  async open(request: PluginWindowOpenRequest): Promise<PluginWindowState> {
    if (this.disposed) {
      throw new Error('PluginWindowManager has been disposed')
    }
    const key = pluginWindowKey(request.stripId, request.slotId)
    const existing = this.windows.get(key)
    if (existing && !existing.win.isDestroyed()) {
      existing.win.focus()
      return this.toState(existing)
    }

    const width = clampDimension(request.width, DEFAULT_WIDTH, MIN_WIDTH, MAX_WIDTH)
    const height = clampDimension(request.height, DEFAULT_HEIGHT, MIN_HEIGHT, MAX_HEIGHT)
    const resizable = request.resizable ?? true

    const win = this.deps.createWindow({
      width,
      height,
      title: request.pluginName,
      resizable,
      minimizable: true,
      maximizable: false,
      autoHideMenuBar: true,
      backgroundColor: '#121216',
    })

    const { platform, nativeHandle } = decodeNativeWindowHandle(
      win.getNativeWindowHandle(),
      this.deps.platform,
    )

    const managed: ManagedPluginWindow = {
      key,
      stripId: request.stripId,
      slotId: request.slotId,
      pluginId: request.pluginId,
      pluginName: request.pluginName,
      platform,
      nativeHandle,
      win,
      width,
      height,
      resizable,
    }
    this.windows.set(key, managed)

    win.on('resize', () => {
      if (win.isDestroyed() || this.windows.get(key) !== managed) return
      const [nextW = managed.width, nextH = managed.height] = win.getContentSize()
      if (nextW === managed.width && nextH === managed.height) return
      managed.width = clampDimension(nextW, managed.width, MIN_WIDTH, MAX_WIDTH)
      managed.height = clampDimension(nextH, managed.height, MIN_HEIGHT, MAX_HEIGHT)
      void this.deps.hostAdapter.resizePluginGui({
        stripId: managed.stripId,
        slotId: managed.slotId,
        width: managed.width,
        height: managed.height,
      })
    })

    win.on('closed', () => {
      if (this.windows.get(key) === managed) {
        this.windows.delete(key)
        void this.deps.hostAdapter.detachPluginGui({
          stripId: managed.stripId,
          slotId: managed.slotId,
        })
        if (!this.disposed) {
          this.deps.onWindowClosed?.({ stripId: managed.stripId, slotId: managed.slotId })
        }
      }
    })

    try {
      const negotiated = await this.deps.hostAdapter.attachPluginGui({
        stripId: managed.stripId,
        slotId: managed.slotId,
        pluginName: managed.pluginName,
        platform,
        nativeHandle,
        width,
        height,
        resizable,
      })
      if (negotiated && !win.isDestroyed()) {
        const finalW = clampDimension(negotiated.width, width, MIN_WIDTH, MAX_WIDTH)
        const finalH = clampDimension(negotiated.height, height, MIN_HEIGHT, MAX_HEIGHT)
        managed.width = finalW
        managed.height = finalH
        managed.resizable = negotiated.resizable
        win.setContentSize(finalW, finalH)
      }
    } catch (error) {
      this.windows.delete(key)
      if (!win.isDestroyed()) {
        win.destroy()
      }
      throw error
    }

    return this.toState(managed)
  }

  async resize(stripId: string, slotId: string, width: number, height: number): Promise<PluginWindowState | null> {
    const key = pluginWindowKey(stripId, slotId)
    const managed = this.windows.get(key)
    if (!managed || managed.win.isDestroyed()) {
      return null
    }
    const clampedW = clampDimension(width, managed.width, MIN_WIDTH, MAX_WIDTH)
    const clampedH = clampDimension(height, managed.height, MIN_HEIGHT, MAX_HEIGHT)
    managed.width = clampedW
    managed.height = clampedH
    managed.win.setContentSize(clampedW, clampedH)
    await this.deps.hostAdapter.resizePluginGui({
      stripId,
      slotId,
      width: clampedW,
      height: clampedH,
    })
    return this.toState(managed)
  }

  async close(stripId: string, slotId: string): Promise<boolean> {
    const key = pluginWindowKey(stripId, slotId)
    const managed = this.windows.get(key)
    if (!managed) return false
    this.windows.delete(key)
    await this.deps.hostAdapter.detachPluginGui({ stripId, slotId })
    if (!managed.win.isDestroyed()) {
      managed.win.close()
    }
    return true
  }

  /**
   * Immediately closes and detaches any open GUI window for a plugin slot that crashed out-of-process.
   */
  async handlePluginCrashed(stripId: string, slotId: string): Promise<boolean> {
    return this.close(stripId, slotId)
  }

  async closeAll(): Promise<number> {
    const entries = Array.from(this.windows.values())
    this.windows.clear()
    for (const entry of entries) {
      await this.deps.hostAdapter.detachPluginGui({
        stripId: entry.stripId,
        slotId: entry.slotId,
      })
      if (!entry.win.isDestroyed()) {
        entry.win.destroy()
      }
    }
    return entries.length
  }

  list(): PluginWindowState[] {
    const out: PluginWindowState[] = []
    for (const entry of this.windows.values()) {
      if (!entry.win.isDestroyed()) {
        out.push(this.toState(entry))
      }
    }
    return out
  }

  openCount(): number {
    return this.list().length
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    void this.closeAll()
  }

  private toState(entry: ManagedPluginWindow): PluginWindowState {
    return {
      windowId: entry.key,
      stripId: entry.stripId,
      slotId: entry.slotId,
      pluginId: entry.pluginId,
      pluginName: entry.pluginName,
      platform: entry.platform,
      nativeHandle: entry.nativeHandle,
      width: entry.width,
      height: entry.height,
      resizable: entry.resizable,
    }
  }
}

export function registerPluginWindowIpc(deps: {
  readonly ipcMain: Pick<IpcMain, 'handle'>
  readonly manager: PluginWindowManager
}): void {
  const { ipcMain, manager } = deps
  ipcMain.handle(PLUGIN_WINDOW_CHANNELS.open, (_event, request: PluginWindowOpenRequest) =>
    manager.open(request),
  )
  ipcMain.handle(
    PLUGIN_WINDOW_CHANNELS.close,
    (_event, args: { stripId: string; slotId: string }) => manager.close(args.stripId, args.slotId),
  )
  ipcMain.handle(PLUGIN_WINDOW_CHANNELS.closeAll, () => manager.closeAll())
  ipcMain.handle(
    PLUGIN_WINDOW_CHANNELS.resize,
    (_event, args: { stripId: string; slotId: string; width: number; height: number }) =>
      manager.resize(args.stripId, args.slotId, args.width, args.height),
  )
  ipcMain.handle(PLUGIN_WINDOW_CHANNELS.list, () => manager.list())
}
