import type { IpcRenderer } from 'electron'
import type { WorkspaceIndexChangeEvent, WorkspaceProjectChangeEvent } from '@editor/host-bridge'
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

export interface WorkspaceWatchBridge {
  watchProject(
    projectId: string,
    listener: (event: WorkspaceProjectChangeEvent) => void,
  ): () => void
  watchIndex(listener: (event: WorkspaceIndexChangeEvent) => void): () => void
}

export function createWorkspaceWatchBridge(ipcRenderer: IpcRenderer): WorkspaceWatchBridge {
  let projectWatchEpoch = 0
  let nextProjectWatchToken = 0
  const projectWatchSubscribers = new Map<
    string,
    Set<(event: WorkspaceProjectChangeEvent) => void>
  >()
  const activeProjectWatchTokens = new Map<string, number>()

  ipcRenderer.on(WORKSPACE_PROJECT_WATCHERS_RESET_EVENT_CHANNEL, () => {
    projectWatchEpoch += 1
    projectWatchSubscribers.clear()
    activeProjectWatchTokens.clear()
  })
  ipcRenderer.on(
    WORKSPACE_PROJECT_CHANGED_EVENT_CHANNEL,
    (_e, payload: WorkspaceProjectChangeEvent | undefined) => {
      if (!payload?.projectId) return
      const listeners = projectWatchSubscribers.get(payload.projectId)
      if (!listeners) return
      for (const cb of [...listeners]) cb(payload)
    },
  )

  let nextIndexWatchToken = 0
  let activeIndexWatchToken: number | null = null
  const indexWatchSubscribers = new Set<(event: WorkspaceIndexChangeEvent) => void>()

  const startIndexWatch = () => {
    if (activeIndexWatchToken !== null || indexWatchSubscribers.size === 0) return
    const token = ++nextIndexWatchToken
    activeIndexWatchToken = token
    void Promise.resolve(
      ipcRenderer.invoke(WORKSPACE_WATCH_INDEX_CHANNEL) as Promise<boolean | undefined>,
    ).then(
      (watched) => {
        if (watched === false && activeIndexWatchToken === token) {
          activeIndexWatchToken = null
        }
      },
      () => {
        if (activeIndexWatchToken === token) {
          activeIndexWatchToken = null
        }
      },
    )
  }

  ipcRenderer.on(WORKSPACE_INDEX_WATCHERS_RESET_EVENT_CHANNEL, () => {
    activeIndexWatchToken = null
    if (indexWatchSubscribers.size > 0) {
      startIndexWatch()
      for (const cb of [...indexWatchSubscribers]) {
        cb({ updatedAt: Date.now(), projectCount: 0 })
      }
    }
  })
  ipcRenderer.on(
    WORKSPACE_INDEX_CHANGED_EVENT_CHANNEL,
    (_e, payload: WorkspaceIndexChangeEvent | undefined) => {
      if (!payload) return
      for (const cb of [...indexWatchSubscribers]) cb(payload)
    },
  )

  return {
    watchProject: (
      projectId: string,
      listener: (event: WorkspaceProjectChangeEvent) => void,
    ) => {
      const subEpoch = projectWatchEpoch
      let listeners = projectWatchSubscribers.get(projectId)
      if (!listeners) {
        listeners = new Set()
        projectWatchSubscribers.set(projectId, listeners)
      }
      listeners.add(listener)
      if (!activeProjectWatchTokens.has(projectId)) {
        const watchToken = ++nextProjectWatchToken
        activeProjectWatchTokens.set(projectId, watchToken)
        void Promise.resolve(
          ipcRenderer.invoke(WORKSPACE_WATCH_PROJECT_CHANNEL, projectId) as Promise<
            boolean | undefined
          >,
        ).then(
          (watched) => {
            if (watched === false && activeProjectWatchTokens.get(projectId) === watchToken) {
              activeProjectWatchTokens.delete(projectId)
            }
          },
          () => {
            if (activeProjectWatchTokens.get(projectId) === watchToken) {
              activeProjectWatchTokens.delete(projectId)
            }
          },
        )
      }
      let active = true
      return () => {
        if (!active) return
        active = false
        if (subEpoch !== projectWatchEpoch) return
        const current = projectWatchSubscribers.get(projectId)
        if (!current) return
        current.delete(listener)
        if (current.size === 0) {
          projectWatchSubscribers.delete(projectId)
          if (activeProjectWatchTokens.delete(projectId)) {
            void Promise.resolve(
              ipcRenderer.invoke(WORKSPACE_UNWATCH_PROJECT_CHANNEL, projectId),
            ).catch(() => {})
          }
        }
      }
    },

    watchIndex: (listener: (event: WorkspaceIndexChangeEvent) => void) => {
      indexWatchSubscribers.add(listener)
      startIndexWatch()
      let active = true
      return () => {
        if (!active) return
        active = false
        indexWatchSubscribers.delete(listener)
        if (indexWatchSubscribers.size === 0 && activeIndexWatchToken !== null) {
          activeIndexWatchToken = null
          void Promise.resolve(ipcRenderer.invoke(WORKSPACE_UNWATCH_INDEX_CHANNEL)).catch(() => {})
        }
      }
    },
  }
}
