import { authorize, saveProject, type OperationPolicy } from './operation-policy'
import {
  app,
  BrowserWindow,
  dialog,
  ipcMain,
  Menu,
  protocol,
  safeStorage,
  screen,
  session,
  shell,
  systemPreferences,
  utilityProcess,
  type MenuItemConstructorOptions,
} from 'electron'
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { assertWorkspaceSessionPath } from './workspace-fs'
export { assertWorkspaceSessionPath } from './workspace-fs'
import {
  HOST_NETWORK_POLICY_CHANNEL,
  AUDIO_REQUEST_MICROPHONE_CHANNEL,
  AUDIO_SET_MONITOR_CHANNEL,
  AUDIO_TELEMETRY_CHANNEL,
  ENGINE_CACHE_STATUS_CHANNEL,
  ENGINE_CACHE_STATUS_EVENT_CHANNEL,
  ENGINE_CLEAR_RAM_CACHE_CHANNEL,
  ENGINE_CLOSE_CHANNEL,
  ENGINE_OPEN_CHANNEL,
  ENGINE_RAM_PREVIEW_CHANNEL,
  ENGINE_START_AUDIO_CHANNEL,
  FRAMES_INFO_CHANNEL,
  LIVE_LOG_CHANNEL,
  MEDIA_PROXY_PROGRESS_CHANNEL,
  PLAY_CHANNEL,
  PLAY_REVERSE_CHANNEL,
  RENDER_QUEUE_SNAPSHOT_EVENT_CHANNEL,
  SCOPES_CONFIGURE_CHANNEL,
  SEEK_CHANNEL,
  SESSION_APPLY_COMMAND_CHANNEL,
  SESSION_CHECK_JOURNAL_CHANNEL,
  SESSION_CLOSE_CHANNEL,
  SESSION_DELTA_EVENT_CHANNEL,
  SESSION_DISCARD_JOURNAL_CHANNEL,
  SESSION_OPEN_WITH_JOURNAL_CHANNEL,
  SESSION_PROJECT_JSON_CHANNEL,
  SESSION_QUERY_EXPRESSION_CHANNEL,
  SESSION_RECOVERED_EVENT_CHANNEL,
  SESSION_RECOVER_JOURNAL_CHANNEL,
  SESSION_RECOVER_JOURNAL_SNAPSHOT_CHANNEL,
  SESSION_REDO_CHANNEL,
  SESSION_REVISION_CHANNEL,
  SESSION_SAVE_PROJECT_CHANNEL,
  SESSION_SET_ITEM_EXTENSION_OVERLAY_CHANNEL,
  SESSION_SNAPSHOT_CHANNEL,
  SESSION_UNDO_CHANNEL,
  STOP_CHANNEL,
  VIEWPORT_ATTACH_CHANNEL,
  VIEWPORT_DETACH_CHANNEL,
  VIEWPORT_LIST_CHANNEL,
  AUDIO_RELEASE_MIXER_LIVE_CHANNEL,
  AUDIO_SET_MIXER_LIVE_CHANNEL,
  type AudioMonitorCommand,
  type MixerLiveCommand,
  type EngineOpenRequest,
  type LiveLogEventPayload,
  type PlaybackCommand,
  type ScopeConfigureCommand,
  type SessionApplyCommandRequest,
  type ViewportAttachRequest,
} from './channels'
import { createWindowOpenHandler, registerExtendedBridgeIpc } from './bridge-ipc'
import { registerDocumentIpc } from './document-ipc'
import { EngineHost } from './engine-host'
import { setSecondMonitorFrameTarget } from './frames'
import { PLUGIN_WINDOW_CHANNELS, PluginWindowManager, registerPluginWindowIpc } from './plugin-windows'
import { registerProjectCollectIpc } from './project-collect-ipc'
import { forwardSecondMonitorState, registerSecondMonitorIpc, SecondMonitorController } from './second-monitor'
import { closeViewersWithRenderer, registerViewerIpc } from './viewer-ipc'
import { registerAiIpc, registerCaptionsIpc, removeEarlierWhisperCache, resolveShippedAi } from './ai-host'
import { LiveLog } from './live-log'
import { openWorkspace } from './workspace-startup'
import {
  createAppProtocolHandler,
  registerMediaIpc,
  registerShellAndCloudAuthIpc,
  registerWorkspaceIpc,
} from './workspace-ipc'
import {
  EMPTY_AUDIO_TELEMETRY,
  type DesktopMicrophoneAccess,
  type StreamInfo,
  type ViewportKey,
} from '@editor/host-bridge'
import { withLocalModelPacks, type LocalPackOptions } from './local-model-packs'
import { acquireSingleInstanceLock } from './single-instance'

export interface DesktopShellOptions extends LocalPackOptions, OperationPolicy {
  readonly appTitle: string
  readonly backgroundColor?: string
  readonly developmentIcon?: string
  readonly scheme: string
  readonly uiDir: string
  readonly preloadPath: string
  readonly workerScript: string
  readonly cloudOrigin?: string
  readonly cloudForwardedHeaders?: readonly string[]
  readonly addonPath: string
  readonly surfaceAddonPath?: string
  readonly ring?: number
  readonly preroll?: number
  readonly mediaMap?: Record<string, string>
  readonly startRoute?: string
  readonly defaultWorkspace?: string
  /** Hosts may enforce compatibility before initialization, selection, example installation and journal I/O. */
  readonly openWorkspace?: typeof openWorkspace
  readonly validateSessionPath?: (root: string, file: string) => void
  /** The example library of a build that is not packaged; a packaged one has it in `resources/examples`. */
  readonly developmentExamples?: string
  readonly enableAgentSetupMenu?: boolean
  readonly windowsAppUserModelId?: string
  readonly onProcessCrash?: (info: { kind: 'engine' | 'renderer' | 'child'; reason: string; exitCode?: number; detail?: string }) => void
}

function findAgentSetupScript(uiDir: string): string | null {
  const candidates = [
    path.resolve(uiDir, '../../mcp/setup-agent.mjs'),
    path.resolve(uiDir, '../../../../../scripts/setup-agent.mjs'),
  ]
  return candidates.find((p) => existsSync(p)) ?? null
}

function installApplicationMenu(win: BrowserWindow, uiDir: string): void {
  if (process.env.EDITOR_SMOKE === '1') return
  const setupScript = findAgentSetupScript(uiDir)
  if (!setupScript) return

  const runAgentSetup = (uninstall: boolean) => {
    const args = uninstall ? [setupScript, '--uninstall'] : [setupScript]
    execFile(
      process.execPath,
      args,
      {
        env: { ...process.env, ELECTRON_RUN_AS_NODE: '1' },
        timeout: 15_000,
        windowsHide: true,
      },
      (error, stdout, stderr) => {
        const targetWin = win.isDestroyed() ? undefined : win
        if (error) {
          const detail = stderr?.trim() || error.message
          if (targetWin) {
            void dialog.showMessageBox(targetWin, {
              type: 'error',
              title: 'AI Agent Setup Failed',
              message: uninstall
                ? 'Could not disconnect AI agents cleanly.'
                : 'Could not configure AI agents cleanly.',
              detail,
            })
          }
          return
        }
        const summary = stdout.trim()
        const detail = uninstall
          ? summary || 'Removed Video Editor MCP entries and skill files.'
          : `${summary ? `${summary}\n\n` : ''}Restart Claude, Cursor, or Codex to load the video-editor tools.`
        if (targetWin) {
          void dialog.showMessageBox(targetWin, {
            type: 'info',
            title: uninstall ? 'AI Agents Disconnected' : 'AI Agents Connected',
            message: uninstall
              ? 'Video Editor MCP & Skill removed.'
              : 'Video Editor MCP & Skill are ready.',
            detail,
          })
        }
      },
    )
  }

  const template: MenuItemConstructorOptions[] = [
    ...(process.platform === 'darwin' ? [{ role: 'appMenu' as const }] : []),
    { role: 'fileMenu' },
    { role: 'editMenu' },
    { role: 'viewMenu' },
    { role: 'windowMenu' },
    {
      label: 'AI Agents',
      submenu: [
        {
          label: 'Connect Claude, Cursor & Codex (MCP + Skill)',
          click: () => runAgentSetup(false),
        },
        {
          label: 'Disconnect AI Agents',
          click: () => runAgentSetup(true),
        },
      ],
    },
  ]

  Menu.setApplicationMenu(Menu.buildFromTemplate(template))
}

export function launchDesktopShell(options: DesktopShellOptions): void {
  const ring = options.ring ?? 16
  const preroll = options.preroll ?? 8
  const baseMediaMap = options.mediaMap ?? {}

  const userDataOverride = process.env.EDITOR_USER_DATA
  if (userDataOverride) app.setPath('userData', path.resolve(userDataOverride))
  app.setName(options.appTitle)
  if (process.platform === 'win32' && options.windowsAppUserModelId) app.setAppUserModelId(options.windowsAppUserModelId)
  let mainWin: BrowserWindow | null = null
  if (!acquireSingleInstanceLock({ app, getMainWindow: () => mainWin })) return

  if (options.offlineOnly) app.commandLine.appendSwitch('disable-background-networking')
  app.commandLine.appendSwitch('force-high-performance-gpu')
  // Chromium blocks WebGL and WebGPU for an origin whose page was blamed for a GPU reset, until the app restarts: the
  // viewer is the app's one origin, so after any reset (a driver fault, a game) it would stay black
  app.disableDomainBlockingFor3DAPIs()
  protocol.registerSchemesAsPrivileged([
    {
      scheme: options.scheme,
      privileges: {
        standard: true,
        secure: true,
        supportFetchAPI: true,
        stream: true,
        corsEnabled: true,
        codeCache: true,
      },
    },
  ])

  let host: EngineHost | null = null
  let secondMonitor: SecondMonitorController | null = null
  let pluginWindows: PluginWindowManager | null = null
  let workspaceIpc: { dispose(): void } | null = null
  let liveLog: LiveLog | null = null
  let watchdogTimer: ReturnType<typeof setInterval> | null = null
  let appShuttingDown = false
  const reportCrash: NonNullable<DesktopShellOptions['onProcessCrash']> = (info) => {
    if (appShuttingDown) return
    try { options.onProcessCrash?.(info) } catch {}
  }
  const stopWatchdog = () => { if (watchdogTimer !== null) { clearInterval(watchdogTimer); watchdogTimer = null } }
  const disposeShellControllers = () => {
    stopWatchdog()
    workspaceIpc?.dispose(); workspaceIpc = null
    pluginWindows?.dispose(); pluginWindows = null
    secondMonitor?.dispose(); secondMonitor = null
  }

  app.on('before-quit', () => { appShuttingDown = true })
  app.on('will-quit', () => {
    appShuttingDown = true
    liveLog?.close()
  })
  app.on('child-process-gone', (_e, details) => {
    const released = details.type === 'GPU' ? host?.releaseFramesHeldByGpuProcess() ?? 0 : null
    if (released !== null) liveLog?.write('main', 'gpu_process_gone', { reason: details.reason, exitCode: details.exitCode, released }, 'warn')
    if (details.reason === 'clean-exit') return
    if (details.type === 'Utility' && details.serviceName === 'node.mojom.NodeService') return
    reportCrash({ kind: 'child', reason: details.reason, exitCode: details.exitCode, detail: details.serviceName ? `${details.type}:${details.serviceName}` : details.type })
  })

  app.on('window-all-closed', () => {
    appShuttingDown = true
    disposeShellControllers()
    liveLog?.write('main', 'session.closing')
    void Promise.resolve(host?.closeAndShutdown()).finally(async () => {
      liveLog?.write('main', 'session.closed')
      await liveLog?.flushAndClose()
      app.quit()
    })
  })

  void app.whenReady().then(async () => {
    const logsDir = path.join(app.getPath('userData'), 'logs')
    liveLog = new LiveLog({
      dir: logsDir,
      disabled: process.env.EDITOR_LIVE_LOG === '0',
    })
    liveLog.write('main', 'session.start', {
      version: app.getVersion(),
      platform: process.platform,
      arch: process.arch,
      pid: process.pid,
      userData: app.getPath('userData'),
      logFile: liveLog.filePath,
    })
    ipcMain.on(LIVE_LOG_CHANNEL, (_e, payload: LiveLogEventPayload) => {
      if (payload?.source && payload?.event) {
        liveLog?.write(payload.source, payload.event, payload.data, payload.level ?? 'info')
      }
    })
    const sendToMainWin = (channel: string, payload: unknown) => {
      if (mainWin && !mainWin.isDestroyed()) mainWin.webContents.send(channel, payload)
    }
    const renderQueueStorePath = path.join(app.getPath('userData'), 'render-queue.json')
    host = new EngineHost({
      workerScript: options.workerScript,
      addonPath: options.addonPath,
      surfaceAddonPath: options.surfaceAddonPath,
      renderQueueStorePath,
      getTargetFrame: () => (mainWin && !mainWin.isDestroyed() ? mainWin.webContents.mainFrame : null),
      onCommandError: (what, message) => {
        console.error(`[engine] ${what}: ${message}`)
        liveLog?.write('engine', 'command.error', { what, message }, 'error')
      },
      onSendError: () => liveLog?.write('engine', 'frame.send_error', undefined, 'error'),
      onClosedReport: (report) => {
        const hasIssue = Boolean(report.failure) || report.gpuErrors > 0 || report.releaseErrors > 0 || report.held > 0
        liveLog?.write('engine', 'playback.closed_report', { ...report }, hasIssue ? 'warn' : 'info')
      },
      onCrash: (info) => {
        liveLog?.write('worker', 'crash', { ...info }, 'error')
        reportCrash({ kind: 'engine', reason: 'worker-crashed', exitCode: info.exitCode, detail: 'engine-worker' })
      },
      onRecovered: (info) => liveLog?.write('worker', 'recovered', { ...info }, 'info'),
      onDiag: (source, event, data, level) => liveLog?.write(source, event, data, level),
      onProxyProgress: (mediaId, progress) => sendToMainWin(MEDIA_PROXY_PROGRESS_CHANNEL, { mediaId, progress }),
      onCacheStatus: (status) => sendToMainWin(ENGINE_CACHE_STATUS_EVENT_CHANNEL, status),
      onSessionDelta: (delta) => sendToMainWin(SESSION_DELTA_EVENT_CHANNEL, delta),
      onSessionRecovered: (event) => sendToMainWin(SESSION_RECOVERED_EVENT_CHANNEL, event),
      onRenderQueueSnapshot: (snapshot) => sendToMainWin(RENDER_QUEUE_SNAPSHOT_EVENT_CHANNEL, snapshot),
    })
    // Overlap engine worker fork, addon load and prewarm with workspace init, BrowserWindow creation and UI load.
    host.start()
    const workspacePromise = (options.openWorkspace ?? openWorkspace)(app, options, liveLog)

    const { offlineOnly = false, disabledOptionalFeatures = [] } = options
    ipcMain.on(HOST_NETWORK_POLICY_CHANNEL, (event) => {
      event.returnValue = { offlineOnly, disabledOptionalFeatures }
    })
    if (offlineOnly) session.defaultSession.webRequest.onBeforeRequest(
      { urls: ['http://*/*', 'https://*/*', 'ws://*/*', 'wss://*/*'] }, (_details, done) => done({ cancel: true }),
    )
    const modelsRoot = path.join(app.getPath('userData'), 'models')
    const shipped = resolveShippedAi({
      isPackaged: app.isPackaged, resourcesPath: process.resourcesPath, shellDir: path.dirname(options.workerScript),
    })
    const allowed = new Set([
      'fileSystem',
      'persistent-storage',
      'clipboard-read',
      'clipboard-sanitized-write',
      'fullscreen',
    ])
    session.defaultSession.setPermissionCheckHandler((_wc, permission, _origin, details) => {
      if (allowed.has(permission)) return true
      if (permission === 'media' && details?.mediaType === 'audio') return true
      return false
    })
    session.defaultSession.setPermissionRequestHandler((_wc, permission, callback, details) => {
      if (allowed.has(permission)) {
        callback(true)
        return
      }
      if (permission === 'media' && 'mediaTypes' in details && Array.isArray(details.mediaTypes)) {
        callback(details.mediaTypes.length > 0 && details.mediaTypes.every((t) => t === 'audio'))
        return
      }
      callback(false)
    })

    const winIcon =
      process.platform === 'win32'
        ? !app.isPackaged && options.developmentIcon
          ? options.developmentIcon
          : path.join(app.getAppPath(), 'app-icon.ico')
        : null
    const display = screen.getPrimaryDisplay()
    const win = new BrowserWindow({
      x: display.bounds.x + 40,
      y: display.bounds.y + 40,
      width: Math.min(1600, display.workAreaSize.width),
      height: Math.min(1000, display.workAreaSize.height),
      backgroundColor: options.backgroundColor ?? '#191916',
      title: options.appTitle,
      ...(winIcon && existsSync(winIcon) ? { icon: winIcon } : {}),
      webPreferences: {
        preload: options.preloadPath,
        contextIsolation: true,
        nodeIntegration: false,
        backgroundThrottling: false,
      },
    })
    mainWin = win
    const workspaceFs = await workspacePromise
    const serveUi = createAppProtocolHandler({ uiDir: options.uiDir, workspaceFs })
    protocol.handle(options.scheme, offlineOnly ? withLocalModelPacks({ ...options, ...shipped, modelsRoot }, serveUi) : serveUi)
    const windowOpenHandler = createWindowOpenHandler({
      appScheme: options.scheme,
      preloadPath: options.preloadPath,
      openExternal: (url) => offlineOnly ? Promise.resolve() : shell.openExternal(url),
      onExternalError: (url, error) => {
        liveLog?.write(
          'main',
          'window.open_external_error',
          { url, message: error instanceof Error ? error.message : String(error) },
          'warn',
        )
      },
    })
    win.webContents.setWindowOpenHandler(windowOpenHandler)
    win.webContents.on('did-create-window', (childWin) => {
      childWin.webContents.setWindowOpenHandler(windowOpenHandler)
    })
    if (options.enableAgentSetupMenu) {
      installApplicationMenu(win, options.uiDir)
    }

    await options.onReady?.({ ipcMain, workspaceFs })
    workspaceIpc = registerWorkspaceIpc({
      ipcMain, policy: options,
      dialog,
      workspaceFs,
      shell,
      getWindow: () => (win.isDestroyed() ? null : win),
      getHost: () => host,
      onWatchError: (projectId, error) => {
        liveLog?.write(
          'main',
          'workspace.watch.error',
          { projectId, message: error instanceof Error ? error.message : String(error) },
          'warn',
        )
      },
    })
    registerMediaIpc({
      ipcMain, policy: options,
      workspaceFs,
      getHost: () => host,
    })
    registerShellAndCloudAuthIpc({
      ipcMain,
      shell,
      safeStorage,
      userDataDir: app.getPath('userData'),
      offlineOnly, cloudOrigin: options.cloudOrigin,
      cloudForwardedHeaders: options.cloudForwardedHeaders,
    })
    if (!offlineOnly) removeEarlierWhisperCache(modelsRoot).catch((error: unknown) => {
      console.error(`[ai] could not remove the earlier Whisper cache: ${String(error)}`)
    })
    registerAiIpc({
      ipcMain,
      getHost: () => host,
      modelsRoot,
      ...shipped, offlineOnly, localModelsDir: options.localModelsDir,
    })
    registerCaptionsIpc({
      ipcMain, policy: options,
      dialog,
      getHost: () => host,
      getWindow: () => (win.isDestroyed() ? null : win),
    })

    let stream: (StreamInfo & { generation: number }) | null = null
    let generation = 0
    let opened: (() => void) | null = null
    const openedOnce = new Promise<void>((resolve) => {
      opened = resolve
    })
    registerExtendedBridgeIpc({ ipcMain, policy: options, renderQueueStorePath, getHost: () => host, modelsRoot })
    pluginWindows = new PluginWindowManager({
      createWindow: (winOpts) =>
        new BrowserWindow({
          width: winOpts.width,
          height: winOpts.height,
          title: winOpts.title,
          resizable: winOpts.resizable,
          minimizable: winOpts.minimizable,
          maximizable: winOpts.maximizable,
          autoHideMenuBar: winOpts.autoHideMenuBar,
          backgroundColor: winOpts.backgroundColor,
          ...(winIcon && existsSync(winIcon) ? { icon: winIcon } : {}),
          webPreferences: {
            contextIsolation: true,
            nodeIntegration: false,
          },
        }),
      hostAdapter: {
        attachPluginGui: async (params) => {
          if (!host) throw new Error('EngineHost is not initialized')
          return host.audioPluginOpenWindow({
            stripId: params.stripId,
            slotId: params.slotId,
            pluginName: params.pluginName,
            platform: params.platform,
            handle: params.nativeHandle,
            width: params.width,
            height: params.height,
            resizable: params.resizable,
          })
        },
        resizePluginGui: async (params) => {
          if (!host) return
          await host.audioPluginResizeWindow(params)
        },
        detachPluginGui: async (params) => {
          if (!host) return
          await host.audioPluginCloseWindow(params).catch(() => {})
        },
      },
      onWindowClosed: (info) => {
        if (!win.isDestroyed()) {
          win.webContents.send(PLUGIN_WINDOW_CHANNELS.closedEvent, info)
        }
      },
    })
    registerPluginWindowIpc({ ipcMain, manager: pluginWindows })
    registerViewerIpc({ ipcMain, getHost: () => host })
    registerProjectCollectIpc({
      ipcMain,
      utilityProcess,
      workerScript: options.workerScript,
      addonPath: options.addonPath,
    })
    secondMonitor = new SecondMonitorController({
      screen,
      transmitUrl: `${options.scheme}://app/transmit`,
      preloadPath: options.preloadPath,
      title: `${options.appTitle} — Video Transmit`,
      getHost: () => host,
      setFrameTarget: setSecondMonitorFrameTarget,
      onStateChange: forwardSecondMonitorState((channel, state) => {
        if (!win.isDestroyed()) {
          win.webContents.send(channel, state)
        }
      }),
      createWindow: (winOpts) =>
        new BrowserWindow({
          x: winOpts.x,
          y: winOpts.y,
          width: winOpts.width,
          height: winOpts.height,
          fullscreen: winOpts.fullscreen,
          frame: winOpts.frame,
          backgroundColor: winOpts.backgroundColor,
          title: winOpts.title,
          autoHideMenuBar: winOpts.autoHideMenuBar,
          ...(winIcon && existsSync(winIcon) ? { icon: winIcon } : {}),
          webPreferences: {
            preload: winOpts.preloadPath,
            contextIsolation: true,
            nodeIntegration: false,
            backgroundThrottling: false,
          },
        }),
    })
    registerSecondMonitorIpc({ ipcMain, controller: secondMonitor })

    const mergeMedia = (incoming?: Record<string, string>) =>
      incoming ? { ...baseMediaMap, ...incoming } : baseMediaMap
    const requireWorkspaceSessionPath = async (targetPath: string): Promise<string> => {
      const state = await workspaceFs.getState()
      if (!state.activePath) {
        throw new Error('No active workspace directory')
      }
      const file = assertWorkspaceSessionPath(state.activePath, targetPath)
      options.validateSessionPath?.(state.activePath, file)
      return file
    }
    ipcMain.handle(ENGINE_OPEN_CHANNEL, async (_event, req: EngineOpenRequest) => {
      if (!host) throw new Error('EngineHost is not initialized')
      const safeJournalPath = req.journalPath ? await requireWorkspaceSessionPath(req.journalPath) : undefined
      const info = await host.open({
        project: req.text,
        revision: req.revision,
        media: mergeMedia(req.media),
        ring,
        playerWidth: req.width,
        playerHeight: req.height,
        devicePixelRatio: req.devicePixelRatio,
        quality: req.quality ?? 1,
        cacheDir: workspaceFs.cacheDir,
        journalPath: safeJournalPath,
        compositionId: req.compositionId ?? null,
        hdr: req.hdr === true,
      })
      generation += 1
      stream = {
        frames: info.frames,
        width: info.width,
        height: info.height,
        ...(typeof info.projectWidth === 'number' ? { projectWidth: info.projectWidth } : {}),
        ...(typeof info.projectHeight === 'number' ? { projectHeight: info.projectHeight } : {}),
        rate: { num: info.rateNum, den: info.rateDen },
        preroll: Math.min(info.ring, preroll),
        hdr: info.pixelFormat === 'rgbaf16',
        generation,
      }
      opened?.()
      return stream
    })

    ipcMain.handle(FRAMES_INFO_CHANNEL, async () => {
      await openedOnce
      return stream
    })
    ipcMain.on(PLAY_CHANNEL, (_e, c: PlaybackCommand) => {
      if (c.end !== undefined || c.rate || c.loopFrom !== undefined) {
        host?.playSpan(c.frame, c.end, c.rate?.num ?? 1, c.rate?.den ?? 1, c.loopFrom, c.request)
      } else {
        host?.play(c.frame, c.request)
      }
    })
    ipcMain.on(PLAY_REVERSE_CHANNEL, (_e, c: PlaybackCommand) => host?.playReverse(c.frame, Number(c.speed), c.request))
    ipcMain.on(STOP_CHANNEL, (_e, c: PlaybackCommand) => host?.stop(c.request))
    ipcMain.on(SEEK_CHANNEL, (_e, c: PlaybackCommand) => host?.seek(c.frame, c.request))
    ipcMain.handle(ENGINE_START_AUDIO_CHANNEL, (_e, request: number, fromFrame?: number) => {
      host?.startAudio(request, fromFrame)
    })
    ipcMain.handle(ENGINE_RAM_PREVIEW_CHANNEL, async (_e, from: number, end?: number, request?: number) =>
      (await host?.ramPreview(from, end, request)) ?? 0,
    )
    ipcMain.handle(ENGINE_CACHE_STATUS_CHANNEL, async () => {
      const empty = {
        cachedRanges: [],
        cachedFrames: 0,
        budgetBytes: 0,
        usedBytes: 0,
        active: false,
        state: 'idle',
        currentFrame: null,
        rangeStart: 0,
        rangeEnd: 0,
        totalFrames: 0,
        version: 0,
      }
      if (!host) return empty
      return host.cacheStatus().catch(() => empty)
    })
    ipcMain.handle(ENGINE_CLEAR_RAM_CACHE_CHANNEL, async () => { await host?.clearRamCache() })
    ipcMain.handle(ENGINE_CLOSE_CHANNEL, async () => { await host?.close() })
    registerDocumentIpc(ipcMain, () => host, mergeMedia, options)
    ipcMain.handle(SESSION_APPLY_COMMAND_CHANNEL, async (_e, req: SessionApplyCommandRequest) => {
      if (!host) throw new Error('EngineHost is not initialized')
      await authorize(options, 'edit')
      return host.applyCommand(req.commandJson, req.baseRevision, req.media ? mergeMedia(req.media) : undefined)
    })
    ipcMain.handle(SESSION_UNDO_CHANNEL, async (_e, compositionId?: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      await authorize(options, 'edit')
      return host.undo(compositionId)
    })
    ipcMain.handle(SESSION_REDO_CHANNEL, async (_e, compositionId?: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      await authorize(options, 'edit')
      return host.redo(compositionId)
    })
    ipcMain.handle(SESSION_REVISION_CHANNEL, async () => (host ? host.revision() : 0))
    ipcMain.handle(SESSION_QUERY_EXPRESSION_CHANNEL, async (_e, request: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      return host.queryExpression(String(request))
    })
    ipcMain.handle(
      SESSION_SET_ITEM_EXTENSION_OVERLAY_CHANNEL,
      async (_e, compositionId: string | null | undefined, itemId: string, key: string, valueJson: string | null) => {
        if (!host) throw new Error('EngineHost is not initialized')
        await authorize(options, 'edit')
        return host.setItemExtensionOverlay(compositionId ?? null, String(itemId), String(key), valueJson ?? null)
      },
    )
    ipcMain.handle(SESSION_PROJECT_JSON_CHANNEL, async () => {
      if (!host) throw new Error('EngineHost is not initialized')
      return host.projectJson()
    })
    ipcMain.handle(SESSION_SNAPSHOT_CHANNEL, async (_e, compositionId?: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      return host.sessionSnapshot(compositionId)
    })
    ipcMain.handle(
      SESSION_SAVE_PROJECT_CHANNEL,
      async (_e, destination: string, uiMetadataJson?: string, expectedBaseRevision?: number) => {
        if (!host) throw new Error('EngineHost is not initialized')
        const active = host
        return saveProject(options, async () => active.saveProject(await requireWorkspaceSessionPath(destination), uiMetadataJson, expectedBaseRevision))
      },
    )
    ipcMain.handle(
      SESSION_OPEN_WITH_JOURNAL_CHANNEL,
      async (_e, projectJson: string, journalPath: string, media?: Record<string, string>) => {
        if (!host) throw new Error('EngineHost is not initialized')
        return host.openWithJournal(projectJson, await requireWorkspaceSessionPath(journalPath), media ? mergeMedia(media) : undefined)
      },
    )
    ipcMain.handle(SESSION_CHECK_JOURNAL_CHANNEL, async (_e, journalPath: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      return host.checkJournal(await requireWorkspaceSessionPath(journalPath))
    })
    ipcMain.handle(
      SESSION_RECOVER_JOURNAL_CHANNEL,
      async (_e, journalPath: string, media?: Record<string, string>) => {
        if (!host) throw new Error('EngineHost is not initialized')
        return host.recoverJournal(await requireWorkspaceSessionPath(journalPath), media ? mergeMedia(media) : undefined)
      },
    )
    ipcMain.handle(SESSION_RECOVER_JOURNAL_SNAPSHOT_CHANNEL, async (_e, journalPath: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      return host.recoverJournalSnapshot(await requireWorkspaceSessionPath(journalPath))
    })
    ipcMain.handle(SESSION_DISCARD_JOURNAL_CHANNEL, async (_e, journalPath: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      await authorize(options, 'edit')
      return host.discardJournal(await requireWorkspaceSessionPath(journalPath))
    })
    ipcMain.handle(SESSION_CLOSE_CHANNEL, async () => { await host?.closeSession() })
    ipcMain.handle(VIEWPORT_ATTACH_CHANNEL, async (_e, req: ViewportAttachRequest) => {
      if (!host) throw new Error('EngineHost is not initialized')
      return host.attachViewport(req.viewportKey as ViewportKey, req.width, req.height, req.ring)
    })
    ipcMain.handle(VIEWPORT_DETACH_CHANNEL, async (_e, viewportKey: string) => {
      if (!host) throw new Error('EngineHost is not initialized')
      return host.detachViewport(viewportKey as ViewportKey)
    })
    ipcMain.handle(VIEWPORT_LIST_CHANNEL, async () => {
      return host ? host.listViewports() : []
    })
    ipcMain.on(SCOPES_CONFIGURE_CHANNEL, (_e, c: ScopeConfigureCommand) =>
      host?.configureScopes(c.enabled, c.mode, c.intensity),
    )
    ipcMain.on(AUDIO_SET_MONITOR_CHANNEL, (_e, c: AudioMonitorCommand) =>
      host?.setMonitorAudio(c.volume, c.muted),
    )
    ipcMain.handle(AUDIO_TELEMETRY_CHANNEL, () => host?.audioTelemetry() ?? EMPTY_AUDIO_TELEMETRY)
    ipcMain.on(AUDIO_SET_MIXER_LIVE_CHANNEL, (_e, c: MixerLiveCommand) =>
      host?.setMixerLive(String(c.stripId), c.volumeDb, c.pan),
    )
    ipcMain.on(AUDIO_RELEASE_MIXER_LIVE_CHANNEL, (_e, stripId: string) =>
      host?.releaseMixerLive(String(stripId)),
    )
    ipcMain.handle(AUDIO_REQUEST_MICROPHONE_CHANNEL, async (): Promise<DesktopMicrophoneAccess> => {
      if (process.platform !== 'darwin') return 'granted'
      const status = systemPreferences.getMediaAccessStatus('microphone')
      if (status === 'not-determined') {
        return (await systemPreferences.askForMediaAccess('microphone')) ? 'granted' : 'denied'
      }
      return status
    })

    const smokeErrors: string[] = []
    win.webContents.on('console-message', (ev) => {
      if (ev.level === 'error' || ev.level === 'warning') {
        liveLog?.write(
          'renderer',
          'console',
          {
            level: ev.level,
            message: ev.message,
            line: ev.lineNumber,
            sourceId: ev.sourceId,
          },
          ev.level === 'error' ? 'error' : 'warn',
        )
      }
      if (process.env.EDITOR_SMOKE === '1' && ev.level === 'error') {
        smokeErrors.push(ev.message)
      }
    })
    closeViewersWithRenderer({
      webContents: win.webContents,
      getHost: () => host,
      onError: (message) => liveLog?.write('engine', 'viewer.close.err', { message }, 'warn'),
    })
    win.webContents.on('render-process-gone', (_e, details) => {
      liveLog?.write('renderer', 'render_process_gone', { reason: details.reason, exitCode: details.exitCode }, 'error')
      if (details.reason !== 'clean-exit') reportCrash({ kind: 'renderer', reason: details.reason, exitCode: details.exitCode })
      if (process.env.EDITOR_SMOKE === '1') {
        console.error(`[smoke] renderer crashed: ${details.reason}`)
        liveLog?.close()
        app.exit(1)
      }
    })
    win.on('unresponsive', () => {
      liveLog?.write('renderer', 'unresponsive', undefined, 'warn')
    })
    win.on('responsive', () => {
      liveLog?.write('renderer', 'responsive', undefined, 'info')
    })

    let watchdogInFlight = false
    let lastLoggedFailure: string | null = null
    let idleTicks = 0
    let lastAvStallAt = 0
    watchdogTimer = setInterval(() => {
      if (watchdogInFlight || !host || win.isDestroyed()) return
      watchdogInFlight = true
      void host
        .collectDiagnostics()
        .then((snap) => {
          const main = snap.main as Record<string, unknown>
          const worker = snap.worker as Record<string, unknown> | null
          const audio = (worker?.audio as Record<string, unknown> | null) ?? null
          const failure = typeof worker?.failure === 'string' ? worker.failure : null
          if (failure && failure !== lastLoggedFailure) {
            lastLoggedFailure = failure
            liveLog?.write('engine', 'engine.failure', { failure, snap }, 'error')
          } else if (!failure) {
            lastLoggedFailure = null
          }

          const audioPlaying = audio?.playing === true
          const lastFrameAgeMs = typeof main.lastFrameAgeMs === 'number' ? main.lastFrameAgeMs : null
          if (audioPlaying && (lastFrameAgeMs === null || lastFrameAgeMs > 1000)) {
            const nowMs = Date.now()
            if (nowMs - lastAvStallAt >= 900) {
              lastAvStallAt = nowMs
              liveLog?.write('main', 'stall.av_desync', snap, 'warn')
            }
          }

          const viewers = Object.values((main.viewers ?? {}) as Record<string, Record<string, unknown>>)
          const viewersActive = viewers.some(
            (v) => Number(v.framesDelivered ?? 0) > 0 || Number(v.inFlight ?? 0) > 0,
          )
          const active =
            audioPlaying ||
            viewersActive ||
            Number(main.framesDelivered ?? 0) > 0 ||
            Number(main.framesDroppedStaleReq ?? 0) > 0 ||
            Number(main.inFlightCount ?? 0) > 0 ||
            Number(worker?.held ?? 0) > 0 ||
            Boolean(failure) ||
            Boolean(snap.workerDiagError)
          if (active) {
            idleTicks = 0
            liveLog?.write('main', 'heartbeat', snap)
          } else {
            idleTicks += 1
            if (idleTicks >= 5) {
              idleTicks = 0
              liveLog?.write('main', 'heartbeat', snap)
            }
          }
        })
        .catch(() => {})
        .finally(() => {
          watchdogInFlight = false
        })
    }, 1000)
    watchdogTimer.unref()
    win.on('closed', disposeShellControllers)

    await win.loadURL(`${options.scheme}://app${options.startRoute ?? '/projects'}`)

    if (process.env.EDITOR_SMOKE === '1') {
      await new Promise((r) => setTimeout(r, 1500))
      appShuttingDown = true
      stopWatchdog()
      const report = await host.closeAndShutdown()
      liveLog?.write('main', 'smoke.done', { smokeErrors, report })
      await liveLog?.flushAndClose()
      win.destroy()
      if (smokeErrors.length > 0 || report.threads !== 0 || report.decoders !== 0 || report.leases !== 0) {
        console.error('[smoke] failed:', { smokeErrors, report })
        app.exit(1)
        return
      }
      console.log('[smoke] OK: zero console errors, zero engine leaks')
      app.exit(0)
    }
  })
}
