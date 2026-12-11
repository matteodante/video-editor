export {
  BUILTIN_WORKSPACE_PRESETS,
  DOCK_PANEL_IDS,
  DOCK_ZONE_IDS,
  WORKSPACE_PRESET_IDS,
  cloneDockLayout,
  createUniqueCustomWorkspaceName,
  findPanelZone,
  isDockPanelId,
  isDockZoneId,
  isWorkspacePresetId,
  movePanelToZone,
  normalizeDockLayout,
  togglePanelVisibility,
  updateDockSizes,
} from './presets'
export {
  WORKSPACES_STORAGE_KEY,
  loadPersistedWorkspaces,
  useWorkspacesStore,
  type WorkspacesStoreState,
} from './store'
export { WorkspaceManagerBar } from './components/workspace-menu'
export { SecondMonitorControl } from './components/second-monitor-control'
export { SecondMonitorTransmitView } from './components/second-monitor-transmit-view'
export type {
  DockLayout,
  DockPanelId,
  DockZoneId,
  DockZoneSizes,
  PersistedWorkspacesState,
  SavedWorkspace,
  WorkspacePresetId,
} from './types'
