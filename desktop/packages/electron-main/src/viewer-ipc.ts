import type { IpcMain, WebContents } from 'electron'
import type { MediaViewerInfo, MediaViewerKey, MediaViewerSpec, MediaViewerTelemetry, PlayOptions } from '@editor/host-bridge'
import {
  isMediaViewerKey,
  VIEWER_CLOSE_CHANNEL,
  VIEWER_INFO_CHANNEL,
  VIEWER_OPEN_CHANNEL,
  VIEWER_PLAY_CHANNEL,
  VIEWER_PLAY_REVERSE_CHANNEL,
  VIEWER_SEEK_CHANNEL,
  VIEWER_SET_MONITOR_CHANNEL,
  VIEWER_START_AUDIO_CHANNEL,
  VIEWER_STOP_CHANNEL,
  VIEWER_TELEMETRY_CHANNEL,
  VIEWER_WARM_CHANNEL,
  type ViewerCommand,
  type ViewerMonitorCommand,
  type ViewerOpenRequest,
} from './channels'

/** The part of `EngineHost` the media viewer channels drive. */
export interface ViewerHost {
  openViewer(key: MediaViewerKey, spec: MediaViewerSpec): Promise<MediaViewerInfo>
  closeViewer(key: MediaViewerKey): Promise<void>
  viewerInfo(key: MediaViewerKey): MediaViewerInfo | null
  viewerPlay(key: MediaViewerKey, from: number, options: PlayOptions, request: number): void
  viewerPlayReverse(key: MediaViewerKey, from: number, speed: number, request: number): void
  viewerStop(key: MediaViewerKey, request: number): void
  viewerSeek(key: MediaViewerKey, frame: number, request: number): void
  viewerWarm(key: MediaViewerKey, from: number, end: number, request: number): void
  viewerStartAudio(key: MediaViewerKey, request: number, fromFrame?: number): void
  viewerSetMonitor(key: MediaViewerKey, volume: number, muted: boolean): void
  viewerTelemetry(key: MediaViewerKey): Promise<MediaViewerTelemetry>
}

function requireKey(key: unknown): MediaViewerKey {
  if (!isMediaViewerKey(key)) throw new Error(`${String(key)} is not a media viewer key`)
  return key
}

/**
 * Closes every media viewer when the renderer that opened them goes: a reload or navigation of the main frame, or a
 * crash. Its decoders, surfaces and audio would otherwise run on with nobody to show them.
 */
export function closeViewersWithRenderer(deps: {
  webContents: Pick<WebContents, 'on'>
  getHost: () => { closeAllViewers(): Promise<void> } | null
  onError?: (message: string) => void
}): void {
  const { webContents, getHost, onError } = deps
  const closeAll = () => {
    void getHost()
      ?.closeAllViewers()
      .catch((error: unknown) => onError?.(error instanceof Error ? error.message : String(error)))
  }
  webContents.on('did-start-navigation', (details) => {
    if (details.isMainFrame && !details.isSameDocument) closeAll()
  })
  webContents.on('render-process-gone', closeAll)
}

/** Registers the `MediaViewerBridge` channels; a command naming anything but a viewer key is ignored. */
export function registerViewerIpc(deps: { ipcMain: Pick<IpcMain, 'handle' | 'on'>; getHost: () => ViewerHost | null }): void {
  const { ipcMain, getHost } = deps
  const command = (handler: (host: ViewerHost, c: ViewerCommand) => void) => (_e: unknown, c: ViewerCommand) => {
    const host = getHost()
    if (host && c && isMediaViewerKey(c.key)) handler(host, c)
  }
  ipcMain.handle(VIEWER_OPEN_CHANNEL, async (_e, req: ViewerOpenRequest) => {
    const host = getHost()
    if (!host) throw new Error('EngineHost is not initialized')
    return host.openViewer(requireKey(req?.key), req.spec)
  })
  ipcMain.handle(VIEWER_CLOSE_CHANNEL, async (_e, key: unknown) => {
    await getHost()?.closeViewer(requireKey(key))
  })
  ipcMain.handle(VIEWER_INFO_CHANNEL, (_e, key: unknown) => getHost()?.viewerInfo(requireKey(key)) ?? null)
  ipcMain.on(
    VIEWER_PLAY_CHANNEL,
    command((host, c) =>
      host.viewerPlay(c.key, c.frame, { end: c.end, rate: c.rate, loopFrom: c.loopFrom }, c.request),
    ),
  )
  ipcMain.on(
    VIEWER_PLAY_REVERSE_CHANNEL,
    command((host, c) => host.viewerPlayReverse(c.key, c.frame, Number(c.speed), c.request)),
  )
  ipcMain.on(VIEWER_STOP_CHANNEL, command((host, c) => host.viewerStop(c.key, c.request)))
  ipcMain.on(VIEWER_SEEK_CHANNEL, command((host, c) => host.viewerSeek(c.key, c.frame, c.request)))
  ipcMain.on(VIEWER_WARM_CHANNEL, command((host, c) => host.viewerWarm(c.key, c.frame, Number(c.end), c.request)))
  ipcMain.handle(VIEWER_START_AUDIO_CHANNEL, (_e, key: unknown, request: number, fromFrame?: number) => {
    getHost()?.viewerStartAudio(requireKey(key), Number(request), typeof fromFrame === 'number' ? fromFrame : undefined)
  })
  ipcMain.on(VIEWER_SET_MONITOR_CHANNEL, (_e, c: ViewerMonitorCommand) => {
    if (c && isMediaViewerKey(c.key)) getHost()?.viewerSetMonitor(c.key, Number(c.volume), Boolean(c.muted))
  })
  ipcMain.handle(VIEWER_TELEMETRY_CHANNEL, async (_e, key: unknown) => {
    const host = getHost()
    if (!host) throw new Error('EngineHost is not initialized')
    return host.viewerTelemetry(requireKey(key))
  })
}
