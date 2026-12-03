import path from 'node:path'
import { launchDesktopShell } from '@editor/electron-main/app-shell'

launchDesktopShell({
  appTitle: 'Video Editor',
  scheme: 'editor',
  uiDir: path.join(__dirname, 'ui'),
  preloadPath: path.join(__dirname, 'preload.cjs'),
  workerScript: path.join(__dirname, 'engine-worker.cjs'),
  addonPath: process.env.EDITOR_ADDON ?? path.join(__dirname, 'editor_bridge.node'),
  enableAgentSetupMenu: true,
})
