import type { Display, IpcMain, Screen, WebFrameMain } from 'electron'
import type {
  SecondMonitorOpenOptions,
  SecondMonitorState,
  TransmitDisplayInfo,
  ViewportKey,
} from '@editor/host-bridge'
import {
  SECOND_MONITOR_CLOSE_CHANNEL,
  SECOND_MONITOR_GET_STATE_CHANNEL,
  SECOND_MONITOR_LIST_DISPLAYS_CHANNEL,
  SECOND_MONITOR_OPEN_CHANNEL,
  SECOND_MONITOR_STATE_EVENT_CHANNEL,
  SECOND_MONITOR_TOGGLE_CHANNEL,
} from './channels'

export interface TransmitWindowLike {
  isDestroyed(): boolean
  close(): void
  destroy(): void
  setBounds(bounds: { x: number; y: number; width: number; height: number }): void
  setFullScreen(flag: boolean): void
  focus(): void
  loadURL(url: string): Promise<void>
  on(event: 'closed', listener: () => void): void
  webContents: {
    mainFrame: WebFrameMain
    setWindowOpenHandler?: (handler: () => { action: 'deny' }) => void
  }
}

export interface TransmitWindowOptions {
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
  readonly fullscreen: boolean
  readonly frame: boolean
  readonly backgroundColor: string
  readonly title: string
  readonly autoHideMenuBar: boolean
  readonly preloadPath: string
}

export interface SecondMonitorHost {
  attachViewport(viewportKey: ViewportKey, width: number, height: number, ring?: number): Promise<unknown>
  detachViewport(viewportKey: ViewportKey): Promise<boolean>
}

export interface ScreenLike {
  getAllDisplays(): Display[]
  getPrimaryDisplay(): Display
  on(event: 'display-added' | 'display-removed' | 'display-metrics-changed', listener: (...args: unknown[]) => void): void
  removeListener(
    event: 'display-added' | 'display-removed' | 'display-metrics-changed',
    listener: (...args: unknown[]) => void,
  ): void
}

export interface SecondMonitorControllerDeps {
  readonly screen: ScreenLike
  readonly createWindow: (options: TransmitWindowOptions) => TransmitWindowLike
  readonly transmitUrl: string
  readonly preloadPath: string
  readonly title?: string
  readonly getHost: () => SecondMonitorHost | null
  readonly setFrameTarget: (getter: (() => WebFrameMain | null) | null) => void
  readonly onStateChange?: (state: SecondMonitorState) => void
}

export function formatTransmitDisplays(
  displays: readonly Display[],
  primaryId: number,
): TransmitDisplayInfo[] {
  return displays.map((display, index) => {
    const primary = display.id === primaryId
    const width = Math.max(1, Math.round(display.bounds.width))
    const height = Math.max(1, Math.round(display.bounds.height))
    const rawLabel = typeof display.label === 'string' ? display.label.trim() : ''
    const baseName = rawLabel.length > 0 ? rawLabel : `Display ${index + 1}`
    return {
      id: display.id,
      label: primary ? `${baseName} (${width}×${height})` : `${baseName} (${width}×${height})`,
      primary,
      bounds: {
        x: Math.round(display.bounds.x),
        y: Math.round(display.bounds.y),
        width,
        height,
      },
      scaleFactor: Number.isFinite(display.scaleFactor) && display.scaleFactor > 0 ? display.scaleFactor : 1,
      internal: Boolean(display.internal),
    }
  })
}

export function chooseTargetDisplay(
  displays: readonly TransmitDisplayInfo[],
  requestedDisplayId?: number,
): TransmitDisplayInfo | null {
  if (displays.length === 0) return null
  if (typeof requestedDisplayId === 'number') {
    const exact = displays.find((d) => d.id === requestedDisplayId)
    if (exact) return exact
  }
  const external = displays.find((d) => !d.primary)
  return external ?? displays[0] ?? null
}

function computeWindowBounds(
  display: TransmitDisplayInfo,
  fullscreen: boolean,
): { x: number; y: number; width: number; height: number } {
  if (fullscreen) {
    return { ...display.bounds }
  }
  const width = Math.min(1280, Math.max(640, Math.round(display.bounds.width * 0.72)))
  const height = Math.min(720, Math.max(360, Math.round(display.bounds.height * 0.72)))
  const x = display.bounds.x + Math.round((display.bounds.width - width) / 2)
  const y = display.bounds.y + Math.round((display.bounds.height - height) / 2)
  return { x, y, width, height }
}

/**
 * Owns the dedicated second-monitor video transmit window, its `second-monitor` SurfaceTable
 * viewport attachment, display hotplug teardown, and clean shutdown with the main window.
 */
export class SecondMonitorController {
  private readonly deps: SecondMonitorControllerDeps
  private transmitWin: TransmitWindowLike | null = null
  private activeDisplayId: number | null = null
  private activeFullscreen = false
  private disposed = false

  private readonly handleDisplayAdded = () => {
    this.emitState()
  }

  private readonly handleDisplayMetricsChanged = () => {
    if (this.transmitWin && !this.transmitWin.isDestroyed() && this.activeDisplayId !== null) {
      const target = this.listDisplays().find((d) => d.id === this.activeDisplayId)
      if (target && this.activeFullscreen) {
        this.transmitWin.setBounds(computeWindowBounds(target, true))
      }
    }
    this.emitState()
  }

  private readonly handleDisplayRemoved = (_event?: unknown, oldDisplay?: unknown) => {
    const removedId =
      oldDisplay && typeof oldDisplay === 'object' && 'id' in oldDisplay
        ? Number((oldDisplay as { id: unknown }).id)
        : null
    const stillPresent =
      this.activeDisplayId !== null &&
      this.listDisplays().some((d) => d.id === this.activeDisplayId)
    if (
      this.transmitWin &&
      ((removedId !== null && removedId === this.activeDisplayId) || !stillPresent)
    ) {
      void this.close()
      return
    }
    this.emitState()
  }

  constructor(deps: SecondMonitorControllerDeps) {
    this.deps = deps
    this.deps.screen.on('display-added', this.handleDisplayAdded)
    this.deps.screen.on('display-removed', this.handleDisplayRemoved)
    this.deps.screen.on('display-metrics-changed', this.handleDisplayMetricsChanged)
  }

  listDisplays(): TransmitDisplayInfo[] {
    const all = this.deps.screen.getAllDisplays()
    const primary = this.deps.screen.getPrimaryDisplay()
    return formatTransmitDisplays(all, primary?.id ?? -1)
  }

  getState(): SecondMonitorState {
    const isOpen = this.transmitWin !== null && !this.transmitWin.isDestroyed()
    return {
      open: isOpen,
      displayId: isOpen ? this.activeDisplayId : null,
      fullscreen: isOpen ? this.activeFullscreen : false,
      displays: this.listDisplays(),
    }
  }

  private emitState(): SecondMonitorState {
    const state = this.getState()
    this.deps.onStateChange?.(state)
    return state
  }

  async open(options: SecondMonitorOpenOptions = {}): Promise<SecondMonitorState> {
    if (this.disposed) {
      return this.getState()
    }
    const displays = this.listDisplays()
    const target = chooseTargetDisplay(displays, options.displayId)
    if (!target) {
      throw new Error('No connected display is available for video transmit')
    }
    // On a single-display system default to a windowed preview transmit unless fullscreen is explicitly requested.
    const fullscreen =
      typeof options.fullscreen === 'boolean'
        ? options.fullscreen
        : !target.primary || displays.length > 1

    const bounds = computeWindowBounds(target, fullscreen)

    if (this.transmitWin && !this.transmitWin.isDestroyed()) {
      this.activeDisplayId = target.id
      this.activeFullscreen = fullscreen
      this.transmitWin.setFullScreen(fullscreen)
      this.transmitWin.setBounds(bounds)
      this.transmitWin.focus()
      await this.attachSecondMonitorViewport(target, bounds)
      return this.emitState()
    }

    const win = this.deps.createWindow({
      ...bounds,
      fullscreen,
      frame: !fullscreen,
      backgroundColor: '#000000',
      title: this.deps.title ?? 'Video Transmit',
      autoHideMenuBar: true,
      preloadPath: this.deps.preloadPath,
    })
    win.webContents.setWindowOpenHandler?.(() => ({ action: 'deny' }))

    this.transmitWin = win
    this.activeDisplayId = target.id
    this.activeFullscreen = fullscreen
    this.deps.setFrameTarget(() => (win.isDestroyed() ? null : win.webContents.mainFrame))

    win.on('closed', () => {
      if (this.transmitWin === win) {
        this.transmitWin = null
        this.activeDisplayId = null
        this.activeFullscreen = false
        this.deps.setFrameTarget(null)
        void this.detachSecondMonitorViewport()
        if (!this.disposed) {
          this.emitState()
        }
      }
    })

    await win.loadURL(this.deps.transmitUrl)
    await this.attachSecondMonitorViewport(target, bounds)
    return this.emitState()
  }

  async close(): Promise<SecondMonitorState> {
    const win = this.transmitWin
    this.transmitWin = null
    this.activeDisplayId = null
    this.activeFullscreen = false
    this.deps.setFrameTarget(null)
    if (win && !win.isDestroyed()) {
      win.close()
    }
    await this.detachSecondMonitorViewport()
    return this.emitState()
  }

  async toggle(options: SecondMonitorOpenOptions = {}): Promise<SecondMonitorState> {
    const currentlyOpen = this.transmitWin !== null && !this.transmitWin.isDestroyed()
    if (
      currentlyOpen &&
      (options.displayId === undefined || options.displayId === this.activeDisplayId) &&
      (options.fullscreen === undefined || options.fullscreen === this.activeFullscreen)
    ) {
      return this.close()
    }
    return this.open(options)
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    this.deps.screen.removeListener('display-added', this.handleDisplayAdded)
    this.deps.screen.removeListener('display-removed', this.handleDisplayRemoved)
    this.deps.screen.removeListener('display-metrics-changed', this.handleDisplayMetricsChanged)
    this.deps.setFrameTarget(null)
    const win = this.transmitWin
    this.transmitWin = null
    this.activeDisplayId = null
    this.activeFullscreen = false
    if (win && !win.isDestroyed()) {
      win.destroy()
    }
    void this.detachSecondMonitorViewport()
  }

  private async attachSecondMonitorViewport(
    display: TransmitDisplayInfo,
    bounds: { width: number; height: number },
  ): Promise<void> {
    const host = this.deps.getHost()
    if (!host) return
    const width = Math.max(2, Math.round(bounds.width * display.scaleFactor))
    const height = Math.max(2, Math.round(bounds.height * display.scaleFactor))
    try {
      await host.attachViewport('second-monitor', width, height)
    } catch {
      // Engine may not be open yet; frames will fan out as soon as playback starts.
    }
  }

  private async detachSecondMonitorViewport(): Promise<void> {
    const host = this.deps.getHost()
    if (!host) return
    try {
      await host.detachViewport('second-monitor')
    } catch {
      // Ignore if engine is already closed.
    }
  }
}

export function registerSecondMonitorIpc(deps: {
  readonly ipcMain: Pick<IpcMain, 'handle'>
  readonly controller: SecondMonitorController
}): void {
  const { ipcMain, controller } = deps
  ipcMain.handle(SECOND_MONITOR_LIST_DISPLAYS_CHANNEL, () => controller.listDisplays())
  ipcMain.handle(SECOND_MONITOR_GET_STATE_CHANNEL, () => controller.getState())
  ipcMain.handle(SECOND_MONITOR_OPEN_CHANNEL, (_e, options?: SecondMonitorOpenOptions) =>
    controller.open(options),
  )
  ipcMain.handle(SECOND_MONITOR_CLOSE_CHANNEL, () => controller.close())
  ipcMain.handle(SECOND_MONITOR_TOGGLE_CHANNEL, (_e, options?: SecondMonitorOpenOptions) =>
    controller.toggle(options),
  )
}

export function forwardSecondMonitorState(
  send: (channel: string, state: SecondMonitorState) => void,
): (state: SecondMonitorState) => void {
  return (state: SecondMonitorState) => {
    send(SECOND_MONITOR_STATE_EVENT_CHANNEL, state)
  }
}

export type { Screen }
