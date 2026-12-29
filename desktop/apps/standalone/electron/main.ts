import path from 'node:path'
import { launchDesktopShell } from '@editor/electron-main/app-shell'

launchDesktopShell({
  appTitle: 'Video Editor',
  backgroundColor: '#191916',
  developmentIcon: path.join(__dirname, '..', 'assets/app-icon.ico'),
  scheme: 'editor',
  uiDir: path.join(__dirname, 'ui'),
  preloadPath: path.join(__dirname, 'preload.cjs'),
  workerScript: path.join(__dirname, 'engine-worker.cjs'),
  addonPath: process.env.EDITOR_ADDON ?? path.join(__dirname, 'editor_bridge.node'),
  surfaceAddonPath: process.env.EDITOR_SURFACE_ADDON ?? path.join(__dirname, 'editor_surface_table.node'),
  developmentExamples: path.join(__dirname, '../../../../docs/examples/library'),
  enableAgentSetupMenu: true,
})
