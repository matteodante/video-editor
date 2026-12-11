import { describe, expect, it } from 'vitest'
import type { Display, WebFrameMain } from 'electron'
import type { ProjectCollectRequest, ProjectCollectSummary, SecondMonitorState, ViewportKey } from '@editor/host-bridge'
import {
  chooseTargetDisplay,
  formatTransmitDisplays,
  registerSecondMonitorIpc,
  SecondMonitorController,
  type ScreenLike,
  type SecondMonitorHost,
  type TransmitWindowLike,
  type TransmitWindowOptions,
} from './second-monitor'
import {
  PROJECT_COLLECT_CHANNEL,
  SECOND_MONITOR_CLOSE_CHANNEL,
  SECOND_MONITOR_GET_STATE_CHANNEL,
  SECOND_MONITOR_LIST_DISPLAYS_CHANNEL,
  SECOND_MONITOR_OPEN_CHANNEL,
  SECOND_MONITOR_TOGGLE_CHANNEL,
} from './channels'
import { registerProjectCollectIpc, validateCollectRequest } from './project-collect-ipc'

function makeDisplay(id: number, width: number, height: number, x = 0, label = ''): Display {
  return {
    id,
    label,
    bounds: { x, y: 0, width, height },
    workArea: { x, y: 0, width, height },
    scaleFactor: 1,
    internal: x === 0,
  } as unknown as Display
}

class FakeScreen implements ScreenLike {
  displays: Display[]
  primaryId: number
  listeners = new Map<string, Set<(...args: unknown[]) => void>>()

  constructor(displays: Display[], primaryId: number) {
    this.displays = [...displays]
    this.primaryId = primaryId
  }

  getAllDisplays(): Display[] {
    return [...this.displays]
  }

  getPrimaryDisplay(): Display {
    return this.displays.find((d) => d.id === this.primaryId) ?? this.displays[0]!
  }

  on(event: 'display-added' | 'display-removed' | 'display-metrics-changed', listener: (...args: unknown[]) => void): void {
    const set = this.listeners.get(event) ?? new Set()
    set.add(listener)
    this.listeners.set(event, set)
  }

  removeListener(
    event: 'display-added' | 'display-removed' | 'display-metrics-changed',
    listener: (...args: unknown[]) => void,
  ): void {
    this.listeners.get(event)?.delete(listener)
  }

  emit(event: string, ...args: unknown[]): void {
    for (const fn of this.listeners.get(event) ?? []) {
      fn(...args)
    }
  }
}

class FakeTransmitWindow implements TransmitWindowLike {
  readonly createdOptions: TransmitWindowOptions
  destroyed = false
  closedCount = 0
  destroyedCount = 0
  loadedUrls: string[] = []
  boundsHistory: Array<{ x: number; y: number; width: number; height: number }> = []
  fullscreenHistory: boolean[] = []
  closedListeners: Array<() => void> = []
  webContents = { mainFrame: { frameId: 99 } as unknown as WebFrameMain }

  constructor(options: TransmitWindowOptions) {
    this.createdOptions = options
  }

  isDestroyed(): boolean {
    return this.destroyed
  }

  close(): void {
    if (this.destroyed) return
    this.closedCount += 1
    this.destroyed = true
    for (const fn of [...this.closedListeners]) fn()
  }

  destroy(): void {
    if (this.destroyed) return
    this.destroyedCount += 1
    this.destroyed = true
    for (const fn of [...this.closedListeners]) fn()
  }

  setBounds(bounds: { x: number; y: number; width: number; height: number }): void {
    this.boundsHistory.push(bounds)
  }

  setFullScreen(flag: boolean): void {
    this.fullscreenHistory.push(flag)
  }

  focus(): void {}

  async loadURL(url: string): Promise<void> {
    this.loadedUrls.push(url)
  }

  on(_event: 'closed', listener: () => void): void {
    this.closedListeners.push(listener)
  }
}

describe('SecondMonitorController & IPC', () => {
  it('formats displays and prioritizes secondary display when available', () => {
    const primary = makeDisplay(10, 2560, 1440, 0, 'Studio Display')
    const external = makeDisplay(20, 1920, 1080, 2560, 'Reference Monitor')
    const formatted = formatTransmitDisplays([primary, external], 10)
    expect(formatted).toHaveLength(2)
    expect(formatted[0]?.primary).toBe(true)
    expect(formatted[1]?.primary).toBe(false)

    expect(chooseTargetDisplay(formatted)?.id).toBe(20)
    expect(chooseTargetDisplay(formatted, 10)?.id).toBe(10)
    expect(chooseTargetDisplay(formatted, 999)?.id).toBe(20)
  })

  it('handles open, display disconnect teardown, single-display fallback, and main-window dispose', async () => {
    const primary = makeDisplay(1, 2560, 1440, 0, 'Main')
    const external = makeDisplay(2, 1920, 1080, 2560, 'Client OLED')
    const screen = new FakeScreen([primary, external], 1)

    const attached: Array<{ key: ViewportKey; width: number; height: number }> = []
    const detached: ViewportKey[] = []
    const host: SecondMonitorHost = {
      async attachViewport(key, width, height) {
        attached.push({ key, width, height })
      },
      async detachViewport(key) {
        detached.push(key)
        return true
      },
    }

    const created: FakeTransmitWindow[] = []
    let activeFrameGetter: (() => WebFrameMain | null) | null = null
    const states: SecondMonitorState[] = []

    const controller = new SecondMonitorController({
      screen,
      transmitUrl: 'editor://app/transmit',
      preloadPath: '/tmp/preload.cjs',
      getHost: () => host,
      setFrameTarget: (getter) => {
        activeFrameGetter = getter
      },
      onStateChange: (state) => states.push(state),
      createWindow: (opts) => {
        const win = new FakeTransmitWindow(opts)
        created.push(win)
        return win
      },
    })

    const opened = await controller.open()
    expect(opened.open).toBe(true)
    expect(opened.displayId).toBe(2)
    expect(opened.fullscreen).toBe(true)
    expect(created).toHaveLength(1)
    expect(created[0]?.loadedUrls[0]).toBe('editor://app/transmit')
    // GPU-06: frames.ts fans out program frames zero-copy; no redundant second-monitor surface ring is allocated.
    expect(attached).toHaveLength(0)
    expect(activeFrameGetter).not.toBeNull()

    // Disconnecting the active secondary display tears down the window cleanly.
    screen.displays = [primary]
    screen.emit('display-removed', {}, external)
    await new Promise((r) => setTimeout(r, 0))
    expect(controller.getState().open).toBe(false)
    expect(activeFrameGetter).toBeNull()
    expect(detached).toHaveLength(0)
    expect(created[0]?.isDestroyed()).toBe(true)

    // Single-display graceful open defaults to windowed transmit.
    const singleOpen = await controller.open()
    expect(singleOpen.open).toBe(true)
    expect(singleOpen.displayId).toBe(1)
    expect(singleOpen.fullscreen).toBe(false)
    expect(created).toHaveLength(2)

    // Disposing on main-window close tears down transmit window with zero orphans.
    controller.dispose()
    expect(created[1]?.isDestroyed()).toBe(true)
    expect(activeFrameGetter).toBeNull()
    expect(screen.listeners.get('display-removed')?.size ?? 0).toBe(0)
    expect(states.length).toBeGreaterThanOrEqual(2)
  })

  it('wires full second-monitor IPC contract', async () => {
    const primary = makeDisplay(1, 1920, 1080, 0, 'Primary')
    const screen = new FakeScreen([primary], 1)
    const controller = new SecondMonitorController({
      screen,
      transmitUrl: 'editor://app/transmit',
      preloadPath: '/tmp/preload.cjs',
      getHost: () => null,
      setFrameTarget: () => {},
      createWindow: (opts) => new FakeTransmitWindow(opts),
    })

    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    registerSecondMonitorIpc({
      ipcMain: {
        handle: (channel: string, listener: (...args: unknown[]) => unknown) => {
          handlers.set(channel, listener)
        },
      } as never,
      controller,
    })

    const displays = (await handlers.get(SECOND_MONITOR_LIST_DISPLAYS_CHANNEL)?.({})) as unknown[]
    expect(displays).toHaveLength(1)

    const initial = (await handlers.get(SECOND_MONITOR_GET_STATE_CHANNEL)?.({})) as SecondMonitorState
    expect(initial.open).toBe(false)

    const toggledOn = (await handlers.get(SECOND_MONITOR_TOGGLE_CHANNEL)?.({}, { displayId: 1 })) as SecondMonitorState
    expect(toggledOn.open).toBe(true)
    expect(toggledOn.displayId).toBe(1)

    const reopened = (await handlers.get(SECOND_MONITOR_OPEN_CHANNEL)?.({}, { displayId: 1, fullscreen: true })) as SecondMonitorState
    expect(reopened.open).toBe(true)
    expect(reopened.fullscreen).toBe(true)

    const closed = (await handlers.get(SECOND_MONITOR_CLOSE_CHANNEL)?.({})) as SecondMonitorState
    expect(closed.open).toBe(false)

    controller.dispose()
  })

  it('validates and routes Collect Project Files IPC contract', async () => {
    expect(() =>
      validateCollectRequest({
        projectJson: '',
        destinationDir: '/tmp/out',
        mode: 'full',
      }),
    ).toThrow()
    expect(() =>
      validateCollectRequest({
        projectJson: '{}',
        destinationDir: '/tmp/out',
        mode: 'invalid' as 'full',
      }),
    ).toThrow()

    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const received: ProjectCollectRequest[] = []
    const fakeSummary: ProjectCollectSummary = {
      destinationDir: '/tmp/collected',
      projectPath: '/tmp/collected/project.json',
      manifestPath: '/tmp/collected/collect-manifest.json',
      mode: 'trimmed',
      handleFrames: 48,
      totalBytes: 1024,
      collectedCount: 2,
      trimmedCount: 1,
      entries: [],
    }

    registerProjectCollectIpc({
      ipcMain: {
        handle: (channel: string, listener: (...args: unknown[]) => unknown) => {
          handlers.set(channel, listener)
        },
      } as never,
      workerScript: '/tmp/worker.cjs',
      addonPath: '/tmp/addon.node',
      runCollect: async (req) => {
        received.push(req)
        return fakeSummary
      },
    })

    const res = (await handlers.get(PROJECT_COLLECT_CHANNEL)?.({}, {
      projectJson: '{"schemaVersion":"2.1"}',
      destinationDir: '/tmp/collected',
      mode: 'trimmed',
      handleFrames: 48,
    })) as ProjectCollectSummary

    expect(received).toHaveLength(1)
    expect(res.trimmedCount).toBe(1)
    expect(res.handleFrames).toBe(48)
  })
})
