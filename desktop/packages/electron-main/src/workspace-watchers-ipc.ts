import type { IpcMain } from 'electron'
import {
  WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL,
  WORKSPACE_INDEX_WATCHERS_RESET_EVENT_CHANNEL,
  WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL,
  WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL,
  WORKSPACE_UNWATCH_INDEX_CHANNEL,
  WORKSPACE_UNWATCH_PROJECT_CHANNEL,
  WORKSPACE_WATCH_INDEX_CHANNEL,
  WORKSPACE_WATCH_PROJECT_CHANNEL,
} from './channels'
import { WorkspaceIndexWatcher } from './index-watcher'
import { ProjectWatcherManager } from './project-watcher'
import type { WorkspaceFs } from './workspace-fs'

export function registerWorkspaceWatchers(options: {
  readonly ipcMain: IpcMain
  readonly workspaceFs: WorkspaceFs
  readonly onWatchError?: (projectId: string, error: unknown) => void
}): { unwatchAll(): void; dispose(): void } {
  const { ipcMain, workspaceFs, onWatchError } = options
  const projectWatchers = new ProjectWatcherManager({
    resolveProjectDir: (projectId) => workspaceFs.resolvePath(`projects/${projectId}`),
    eventChannel: WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL,
    resetEventChannel: WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL,
    onError: onWatchError,
  })
  const indexWatchers = new WorkspaceIndexWatcher({
    resolveWorkspaceDir: async () => (await workspaceFs.getState()).activePath,
    eventChannel: WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL,
    resetEventChannel: WORKSPACE_INDEX_WATCHERS_RESET_EVENT_CHANNEL,
    onError: (err) => onWatchError?.('index.json', err),
  })

  ipcMain.handle(WORKSPACE_WATCH_PROJECT_CHANNEL, (event, projectId: string) =>
    projectWatchers.watch(event.sender, projectId),
  )
  ipcMain.handle(WORKSPACE_UNWATCH_PROJECT_CHANNEL, (event, projectId: string) => {
    projectWatchers.unwatch(event.sender.id, projectId)
  })
  ipcMain.handle(WORKSPACE_WATCH_INDEX_CHANNEL, (event) => indexWatchers.watch(event.sender))
  ipcMain.handle(WORKSPACE_UNWATCH_INDEX_CHANNEL, (event) => {
    indexWatchers.unwatch(event.sender.id)
  })

  return {
    unwatchAll: () => {
      projectWatchers.unwatchAll()
      indexWatchers.unwatchAll()
    },
    dispose: () => {
      projectWatchers.dispose()
      indexWatchers.dispose()
    },
  }
}
