/**
 * Reusable Electron shell runner for v2 desktop apps (`apps/standalone` and `v2/droneclean/desktop/app`).
 * Runs the native Rust engine in an isolated `utilityProcess` supervised by `EngineHost` + `SurfaceTable` (D23)
 * and serves native disk workspaces + byte-range media URLs via `WorkspaceFs` (M8a).
 */
import { app, BrowserWindow, dialog, ipcMain, Menu, protocol, safeStorage, screen, session, shell, type MenuItemConstructorOptions } from 'electron'
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import path from 'node:path'
import {
  AUDIO_SET_MONITOR_CHANNEL,
  AUDIO_TELEMETRY_CHANNEL,
  DOCUMENT_PATCH_CHANNEL,
  DOCUMENT_SNAPSHOT_CHANNEL,
  ENGINE_OPEN_CHANNEL,
  FRAMES_INFO_CHANNEL,
  MEDIA_PROXY_PROGRESS_CHANNEL,
  PLAY_CHANNEL,
  SCOPES_CONFIGURE_CHANNEL,
  SEEK_CHANNEL,
  STOP_CHANNEL,
  type AudioMonitorCommand,
  type DocumentCommand,
  type EngineOpenRequest,
  type PlaybackCommand,
  type ScopeConfigureCommand,
} from './channels'
import { EngineHost } from './engine-host'
import { type AiHost, registerAiIpc } from './ai-host'
import { WorkspaceFs } from './workspace-fs'
import {
  createAppProtocolHandler,
  registerMediaIpc,
  registerShellAndCloudAuthIpc,
  registerWorkspaceIpc,
} from './workspace-ipc'
import type { StreamInfo } from '@editor/host-bridge'

export interface DesktopShellOptions {
  readonly appTitle: string
  readonly scheme: string
  readonly uiDir: string
  readonly preloadPath: string
  readonly workerScript: string
  readonly aiWorkerScript?: string
  readonly addonPath: string
  readonly ring?: number
  readonly preroll?: number
  readonly mediaMap?: Record<string, string>
  readonly startRoute?: string
  readonly defaultWorkspace?: string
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
          : `${summary ? `${summary}\n\n` : ''}Restart Claude or Cursor to load the video-editor tools.`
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
          label: 'Connect Claude & Cursor (MCP + Skill)',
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
  if (userDataOverride) {
    app.setPath('userData', path.resolve(userDataOverride))
  }
  app.setName(options.appTitle)

  app.commandLine.appendSwitch('force-high-performance-gpu')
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
  let aiHost: AiHost | null = null

  app.on('window-all-closed', () => {
    void Promise.all([host?.closeAndShutdown(), aiHost?.shutdown()]).finally(() => {
      if (process.platform !== 'darwin') app.quit()
    })
  })

  void app.whenReady().then(async () => {
    const cacheDir =
      process.env.EDITOR_CACHE_DIR ??
      path.join(app.getPath('appData'), `${options.scheme}-cache`)
    const defaultWorkspace =
      options.defaultWorkspace ??
      process.env.EDITOR_WORKSPACE ??
      path.join(app.getPath('documents'), `${options.appTitle} Projects`)

    const workspaceFs = new WorkspaceFs({
      userDataDir: app.getPath('userData'),
      cacheDir,
      scheme: options.scheme,
      defaultWorkspace,
    })
    await workspaceFs.ensureInitialized()

    protocol.handle(
      options.scheme,
      createAppProtocolHandler({ uiDir: options.uiDir, workspaceFs }),
    )
    const allowed = new Set([
      'fileSystem',
      'persistent-storage',
      'clipboard-read',
      'clipboard-sanitized-write',
      'fullscreen',
    ])
    session.defaultSession.setPermissionCheckHandler((_wc, permission) => allowed.has(permission))
    session.defaultSession.setPermissionRequestHandler((_wc, permission, callback) =>
      callback(allowed.has(permission)),
    )

    const display = screen.getPrimaryDisplay()
    const win = new BrowserWindow({
      x: display.bounds.x + 40,
      y: display.bounds.y + 40,
      width: Math.min(1600, display.workAreaSize.width),
      height: Math.min(1000, display.workAreaSize.height),
      backgroundColor: '#111111',
      title: options.appTitle,
      webPreferences: {
        preload: options.preloadPath,
        contextIsolation: true,
        nodeIntegration: false,
        backgroundThrottling: false,
      },
    })
    win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }))
    installApplicationMenu(win, options.uiDir)

    registerWorkspaceIpc({
      ipcMain,
      dialog,
      workspaceFs,
      getWindow: () => (win.isDestroyed() ? null : win),
    })
    registerMediaIpc({
      ipcMain,
      workspaceFs,
      getHost: () => host,
    })
    registerShellAndCloudAuthIpc({
      ipcMain,
      shell,
      safeStorage,
      userDataDir: app.getPath('userData'),
    })
    aiHost = registerAiIpc({
      ipcMain,
      workerScript:
        options.aiWorkerScript ?? path.join(path.dirname(options.workerScript), 'ai-worker.cjs'),
      userDataDir: app.getPath('userData'),
      getHost: () => host,
      getWindow: () => (win.isDestroyed() ? null : win),
    })

    let stream: (StreamInfo & { generation: number }) | null = null
    let generation = 0
    let opened: (() => void) | null = null
    const openedOnce = new Promise<void>((resolve) => {
      opened = resolve
    })

    host = new EngineHost({
      workerScript: options.workerScript,
      addonPath: options.addonPath,
      getTargetFrame: () => (win.isDestroyed() ? null : win.webContents.mainFrame),
      onCommandError: (what, message) => {
        console.error(`[engine] ${what}: ${message}`)
      },
      onProxyProgress: (mediaId, progress) => {
        if (!win.isDestroyed()) win.webContents.send(MEDIA_PROXY_PROGRESS_CHANNEL, { mediaId, progress })
      },
    })

    const mergeMedia = (incoming?: Record<string, string>) =>
      incoming ? { ...baseMediaMap, ...incoming } : baseMediaMap

    ipcMain.handle(ENGINE_OPEN_CHANNEL, async (_event, req: EngineOpenRequest) => {
      if (!host) throw new Error('EngineHost is not initialized')
      const info = await host.open({
        project: req.text,
        revision: req.revision,
        media: mergeMedia(req.media),
        ring,
        playerWidth: req.width,
        playerHeight: req.height,
        devicePixelRatio: req.devicePixelRatio,
        quality: req.quality ?? 1,
        cacheDir,
      })
      generation += 1
      stream = {
        frames: info.frames,
        width: info.width,
        height: info.height,
        rate: { num: info.rateNum, den: info.rateDen },
        preroll: Math.min(info.ring, preroll),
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
    ipcMain.on(STOP_CHANNEL, (_e, c: PlaybackCommand) => host?.stop(c.request))
    ipcMain.on(SEEK_CHANNEL, (_e, c: PlaybackCommand) => host?.seek(c.frame, c.request))
    ipcMain.on(DOCUMENT_SNAPSHOT_CHANNEL, (_e, c: DocumentCommand) =>
      host?.documentSnapshot(c.text, c.revision, mergeMedia(c.media)),
    )
    ipcMain.on(DOCUMENT_PATCH_CHANNEL, (_e, c: DocumentCommand) =>
      host?.documentPatch(c.text, c.revision, mergeMedia(c.media)),
    )
    ipcMain.on(SCOPES_CONFIGURE_CHANNEL, (_e, c: ScopeConfigureCommand) =>
      host?.configureScopes(c.enabled, c.mode, c.intensity),
    )
    ipcMain.on(AUDIO_SET_MONITOR_CHANNEL, (_e, c: AudioMonitorCommand) =>
      host?.setMonitorAudio(c.volume, c.muted),
    )
    ipcMain.handle(AUDIO_TELEMETRY_CHANNEL, () =>
      host?.audioTelemetry() ?? {
        samplePosition: 0,
        timeSeconds: 0,
        frame: 0,
        playing: false,
        peakL: 0,
        peakR: 0,
        rmsL: 0,
        rmsR: 0,
        underruns: 0,
        headless: false,
      },
    )

    const smokeErrors: string[] = []
    if (process.env.EDITOR_SMOKE === '1') {
      win.webContents.on('console-message', (ev) => {
        if (ev.level === 'error') smokeErrors.push(ev.message)
      })
      win.webContents.on('render-process-gone', (_e, details) => {
        console.error(`[smoke] renderer crashed: ${details.reason}`)
        app.exit(1)
      })
    }

    await win.loadURL(`${options.scheme}://app${options.startRoute ?? '/projects'}`)

    if (process.env.EDITOR_SMOKE === '1') {
      await new Promise((r) => setTimeout(r, 1500))
      const report = await host.closeAndShutdown()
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
