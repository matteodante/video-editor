import { useEffect } from 'react'
import { toast } from 'sonner'
import { create } from 'zustand'
import { isRevisionConflictError, RevisionConflictError, type WorkspaceBridge } from '@editor/host-bridge'
import type { Project } from '@/types/project'
import { i18n } from '@/i18n'
import { createLogger } from '@/shared/logging/logger'
import { useSelectionStore } from '@/shared/state/selection'
import {
  clearPersistedProjectRevision,
  getLastPersistedProjectRevision,
  isLocalProjectSaveInFlight,
  reloadTimelineFromExternalProject,
  saveTimelineOverwritingExternalRevision,
  subscribeLocalProjectSaveSettled,
  useSessionStore,
  useTimelineSettingsStore,
  type ReloadExternalProjectResult,
} from '@/features/editor/deps/timeline-store'
import {
  useCornerPinStore,
  useGizmoStore,
  useMaskEditorStore,
  useScene3DViewportStore,
} from '@/features/editor/deps/preview'
import { createRecoveredProjectCopy, useProjectStore } from '@/features/editor/deps/projects'

const logger = createLogger('ExternalProjectSync')

const READ_RETRY_DELAYS_MS = [50, 100] as const

export type ExternalProjectSyncState =
  | { readonly status: 'idle'; readonly projectId: string | null }
  | { readonly status: 'deferred'; readonly projectId: string }
  | { readonly status: 'reloading'; readonly projectId: string }
  | {
      readonly status: 'conflict'
      readonly projectId: string
      readonly diskRevision: number
      readonly localBaseRevision: number
      readonly dismissed: boolean
    }

interface ExternalProjectSyncStoreActions {
  setSyncState: (state: ExternalProjectSyncState) => void
  reportSaveRevisionConflict: (
    projectId: string,
    diskRevision: number,
    localBaseRevision: number,
  ) => void
  dismissConflict: (projectId: string) => void
  reopenConflict: (projectId: string) => void
  clearForProject: (projectId: string) => void
}

export const useExternalProjectSyncStore = create<
  ExternalProjectSyncState & ExternalProjectSyncStoreActions
>()((set) => ({
  status: 'idle',
  projectId: null,

  setSyncState: (next) => set(next),

  reportSaveRevisionConflict: (projectId, diskRevision, localBaseRevision) =>
    set((state) =>
      state.projectId !== null && state.projectId !== projectId
        ? state
        : {
            status: 'conflict',
            projectId,
            diskRevision,
            localBaseRevision,
            dismissed: false,
          },
    ),

  dismissConflict: (projectId) =>
    set((state) =>
      state.status === 'conflict' && state.projectId === projectId
        ? { ...state, dismissed: true }
        : state,
    ),

  reopenConflict: (projectId) =>
    set((state) =>
      state.status === 'conflict' && state.projectId === projectId
        ? { ...state, dismissed: false }
        : state,
    ),

  clearForProject: (projectId) =>
    set((state) =>
      state.projectId === projectId ? { status: 'idle', projectId: null } : state,
    ),
}))

export interface ExternalDiskSyncDecisionInput {
  readonly diskRevision: number
  readonly localBaseRevision: number
  readonly sessionRevision: number
  readonly isDirty: boolean
  readonly isBusy: boolean
  readonly sessionOpen?: boolean
  readonly hasPersistedBaseline?: boolean
}

export type ExternalDiskSyncDecision =
  | { readonly action: 'ignore' }
  | { readonly action: 'defer' }
  | { readonly action: 'reload' }
  | {
      readonly action: 'conflict'
      readonly diskRevision: number
      readonly localBaseRevision: number
    }

export function decideExternalDiskSync(
  input: ExternalDiskSyncDecisionInput,
): ExternalDiskSyncDecision {
  if (input.isBusy) {
    return { action: 'defer' }
  }
  const hasUnpersistedSessionEdits =
    (input.sessionOpen ?? true) &&
    (input.hasPersistedBaseline ?? true) &&
    input.sessionRevision > input.localBaseRevision
  const hasLocalEdits = input.isDirty || hasUnpersistedSessionEdits
  const baseline = hasLocalEdits
    ? input.localBaseRevision
    : Math.max(input.localBaseRevision, input.sessionRevision)
  if (input.diskRevision <= baseline) {
    return { action: 'ignore' }
  }
  if (hasLocalEdits) {
    return {
      action: 'conflict',
      diskRevision: input.diskRevision,
      localBaseRevision: input.localBaseRevision,
    }
  }
  return { action: 'reload' }
}

function isTransientReadError(error: unknown): boolean {
  if (error instanceof SyntaxError) return true
  if (error && typeof error === 'object' && 'code' in error) {
    const code = (error as { code?: unknown }).code
    if (code === 'EBUSY' || code === 'EPERM' || code === 'ENOENT') return true
  }
  const message = error instanceof Error ? error.message : String(error)
  return /\b(?:EBUSY|EPERM|ENOENT|JSON|Unexpected end)\b/i.test(message)
}

export async function readExternalProjectFromDisk(
  projectId: string,
  readText: (relPath: string) => Promise<string>,
  sleep: (ms: number) => Promise<void> = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
): Promise<Project | null> {
  const relPath = `projects/${projectId}/project.json`
  for (let attempt = 0; attempt <= READ_RETRY_DELAYS_MS.length; attempt++) {
    try {
      const raw = await readText(relPath)
      const parsed = JSON.parse(raw) as unknown
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
        return null
      }
      const candidate = parsed as Project
      if (candidate.id !== undefined && candidate.id !== projectId) {
        return null
      }
      return candidate
    } catch (error) {
      if (attempt < READ_RETRY_DELAYS_MS.length && isTransientReadError(error)) {
        await sleep(READ_RETRY_DELAYS_MS[attempt]!)
        continue
      }
      logger.warn('Ignoring unreadable external project.json update', { projectId, error })
      return null
    }
  }
  return null
}

export function isEditorBusyForExternalSync(projectId: string): boolean {
  const syncState = useExternalProjectSyncStore.getState()
  if (syncState.status === 'reloading' && syncState.projectId === projectId) return true
  if (isLocalProjectSaveInFlight(projectId)) return true
  if (useTimelineSettingsStore.getState().isTimelineLoading) return true
  const session = useSessionStore.getState()
  if (
    session.pendingRecovery !== null ||
    session.transactionDepth > 0 ||
    session.hasPendingBridgeTasks
  ) {
    return true
  }
  if (useSelectionStore.getState().dragState?.isDragging) return true
  const gizmo = useGizmoStore.getState()
  if (gizmo.activeGizmo !== null || gizmo.preview !== null) return true
  if (useScene3DViewportStore.getState().liveEdit !== null) return true
  const mask = useMaskEditorStore.getState()
  if (
    mask.previewVertices !== null ||
    mask.draggingVertexIndex !== null ||
    mask.draggingHandle !== null
  ) {
    return true
  }
  const cornerPin = useCornerPinStore.getState()
  if (cornerPin.previewCornerPin !== null || cornerPin.draggingHandle !== null) {
    return true
  }
  return false
}

export interface ExternalProjectSyncControllerDeps {
  readonly workspace?: Pick<WorkspaceBridge, 'readText' | 'watchProject'>
  readonly isBusy?: (projectId: string) => boolean
  readonly reloadProject?: (
    projectId: string,
    project: Project,
    options?: { readonly allowDiscardDirty?: boolean },
  ) => Promise<ReloadExternalProjectResult | number>
  readonly sleep?: (ms: number) => Promise<void>
}

export interface ExternalProjectSyncController {
  readonly triggerCheck: () => Promise<void>
  readonly dispose: () => void
}

export function createExternalProjectSyncController(
  projectId: string,
  deps: ExternalProjectSyncControllerDeps = {},
): ExternalProjectSyncController {
  const workspace =
    deps.workspace ?? (typeof window !== 'undefined' ? window.editorHost?.workspace : undefined)
  const checkBusy = deps.isBusy ?? isEditorBusyForExternalSync
  const reloadProject = deps.reloadProject ?? reloadTimelineFromExternalProject
  const sleep = deps.sleep

  let disposed = false
  let inFlightCheck: Promise<void> | null = null
  let pendingRecheck = false
  let deferredCheckNeeded = false

  const setIdleUnlessConflict = () => {
    const cur = useExternalProjectSyncStore.getState()
    if (cur.projectId === projectId && cur.status !== 'conflict') {
      useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId })
    }
  }

  const markDeferred = () => {
    deferredCheckNeeded = true
    const cur = useExternalProjectSyncStore.getState()
    if (cur.projectId === projectId && (cur.status === 'conflict' || cur.status === 'reloading')) {
      return
    }
    useExternalProjectSyncStore.getState().setSyncState({ status: 'deferred', projectId })
  }

  const runCheckOnce = async (): Promise<void> => {
    if (disposed || !workspace) return
    if (checkBusy(projectId)) {
      markDeferred()
      return
    }
    deferredCheckNeeded = false

    const diskProject = await readExternalProjectFromDisk(
      projectId,
      (relPath) => workspace.readText(relPath),
      sleep,
    )
    if (disposed) return
    if (!diskProject) {
      setIdleUnlessConflict()
      return
    }

    const diskRevision =
      typeof diskProject.revision === 'number' && Number.isFinite(diskProject.revision)
        ? Math.floor(diskProject.revision)
        : 1
    const sessionState = useSessionStore.getState()
    const sessionRevision = sessionState.revision
    const lastPersistedRevision = getLastPersistedProjectRevision(projectId)
    const localBaseRevision = lastPersistedRevision ?? sessionRevision
    const isDirty = useTimelineSettingsStore.getState().isDirty
    const decision = decideExternalDiskSync({
      diskRevision,
      localBaseRevision,
      sessionRevision,
      isDirty,
      isBusy: checkBusy(projectId),
      sessionOpen: sessionState.sessionOpen,
      hasPersistedBaseline: lastPersistedRevision !== null,
    })

    if (decision.action === 'defer') {
      markDeferred()
      return
    }
    if (decision.action === 'ignore') {
      setIdleUnlessConflict()
      return
    }
    if (decision.action === 'conflict') {
      const prev = useExternalProjectSyncStore.getState()
      const dismissed =
        prev.status === 'conflict' &&
        prev.projectId === projectId &&
        prev.diskRevision === decision.diskRevision &&
        prev.dismissed
      useExternalProjectSyncStore.getState().setSyncState({
        status: 'conflict',
        projectId,
        diskRevision: decision.diskRevision,
        localBaseRevision: decision.localBaseRevision,
        dismissed,
      })
      return
    }

    const beforeReloadState = useExternalProjectSyncStore.getState()
    if (beforeReloadState.projectId === projectId || beforeReloadState.projectId === null) {
      beforeReloadState.setSyncState({ status: 'reloading', projectId })
    }
    const hadUndo = sessionState.canUndo
    try {
      const reloaded = await reloadProject(projectId, diskProject, { allowDiscardDirty: false })
      if (!disposed) {
        const isAborted =
          typeof reloaded === 'object' && reloaded !== null && reloaded.status === 'aborted'
        if (isAborted) {
          setIdleUnlessConflict()
          if (reloaded.reason === 'local-edits') {
            if (checkBusy(projectId)) {
              markDeferred()
            } else {
              pendingRecheck = true
            }
          }
        } else {
          const cur = useExternalProjectSyncStore.getState()
          if (cur.projectId === projectId) {
            cur.setSyncState({ status: 'idle', projectId })
          }
          // One notice, renewed: an agent may save many times in a row.
          toast.info(i18n.t('editor.externalSync.reloaded'), {
            id: 'external-project-reloaded',
            ...(hadUndo ? { description: i18n.t('editor.externalSync.undoRestarted') } : {}),
          })
        }
      }
    } catch (error) {
      logger.error('Failed to reload project after external disk update', { projectId, error })
      if (!disposed) {
        setIdleUnlessConflict()
      }
    }
  }

  const triggerCheck = async (): Promise<void> => {
    if (disposed) return
    if (inFlightCheck) {
      pendingRecheck = true
      await inFlightCheck
      return
    }
    if (checkBusy(projectId)) {
      markDeferred()
      return
    }
    inFlightCheck = (async () => {
      try {
        do {
          pendingRecheck = false
          await runCheckOnce()
        } while (!disposed && pendingRecheck)
      } finally {
        inFlightCheck = null
      }
    })()
    await inFlightCheck
  }

  const flushIfDeferred = () => {
    if (disposed || !deferredCheckNeeded || checkBusy(projectId)) return
    void triggerCheck()
  }

  useExternalProjectSyncStore.getState().setSyncState({ status: 'idle', projectId })

  const unsubscribers: Array<() => void> = []
  if (workspace?.watchProject) {
    unsubscribers.push(
      workspace.watchProject(projectId, () => {
        void triggerCheck()
      }),
    )
  }

  unsubscribers.push(useSessionStore.subscribe(flushIfDeferred))
  unsubscribers.push(useSelectionStore.subscribe(flushIfDeferred))
  unsubscribers.push(useTimelineSettingsStore.subscribe(flushIfDeferred))
  unsubscribers.push(useGizmoStore.subscribe(flushIfDeferred))
  unsubscribers.push(useScene3DViewportStore.subscribe(flushIfDeferred))
  unsubscribers.push(useMaskEditorStore.subscribe(flushIfDeferred))
  unsubscribers.push(useCornerPinStore.subscribe(flushIfDeferred))
  unsubscribers.push(useExternalProjectSyncStore.subscribe(flushIfDeferred))
  unsubscribers.push(
    subscribeLocalProjectSaveSettled((savedProjectId) => {
      if (savedProjectId === projectId) {
        flushIfDeferred()
      }
    }),
  )

  return {
    triggerCheck,
    dispose: () => {
      if (disposed) return
      disposed = true
      deferredCheckNeeded = false
      pendingRecheck = false
      for (const unsub of unsubscribers) {
        unsub()
      }
      unsubscribers.length = 0
      useExternalProjectSyncStore.getState().clearForProject(projectId)
      clearPersistedProjectRevision(projectId)
    },
  }
}

export type ReloadExternalProjectNowResult = 'reloaded' | 'superseded' | 'failed'

export async function reloadExternalProjectNow(
  projectId: string,
  deps: Pick<ExternalProjectSyncControllerDeps, 'workspace' | 'reloadProject' | 'sleep'> = {},
): Promise<ReloadExternalProjectNowResult> {
  if (useProjectStore.getState().currentProject?.id !== projectId) return 'superseded'
  const workspace =
    deps.workspace ?? (typeof window !== 'undefined' ? window.editorHost?.workspace : undefined)
  if (!workspace) return 'failed'
  const reloadProject = deps.reloadProject ?? reloadTimelineFromExternalProject
  const diskProject = await readExternalProjectFromDisk(
    projectId,
    (relPath) => workspace.readText(relPath),
    deps.sleep,
  )
  if (useProjectStore.getState().currentProject?.id !== projectId) return 'superseded'
  if (!diskProject) return 'failed'
  const prevState = useExternalProjectSyncStore.getState()
  if (
    (prevState.projectId !== null && prevState.projectId !== projectId) ||
    (prevState.status === 'reloading' && prevState.projectId === projectId)
  ) {
    return 'superseded'
  }
  const diskRevision =
    typeof diskProject.revision === 'number' && Number.isFinite(diskProject.revision)
      ? Math.floor(diskProject.revision)
      : 1
  useExternalProjectSyncStore.getState().setSyncState({ status: 'reloading', projectId })
  try {
    const reloaded = await reloadProject(projectId, diskProject, { allowDiscardDirty: true })
    const cur = useExternalProjectSyncStore.getState()
    if (typeof reloaded === 'object' && reloaded !== null && reloaded.status === 'aborted') {
      if (
        prevState.status === 'conflict' &&
        prevState.projectId === projectId &&
        cur.projectId === projectId
      ) {
        cur.setSyncState({
          ...prevState,
          diskRevision: Math.max(prevState.diskRevision, diskRevision),
        })
      } else if (cur.projectId === projectId) {
        cur.setSyncState({ status: 'idle', projectId })
      }
      return reloaded.reason === 'superseded' ||
        useProjectStore.getState().currentProject?.id !== projectId
        ? 'superseded'
        : 'failed'
    }
    if (cur.projectId === projectId) {
      cur.setSyncState({ status: 'idle', projectId })
    }
    return 'reloaded'
  } catch (error) {
    const cur = useExternalProjectSyncStore.getState()
    if (
      prevState.status === 'conflict' &&
      prevState.projectId === projectId &&
      cur.projectId === projectId
    ) {
      cur.setSyncState({
        ...prevState,
        diskRevision: Math.max(prevState.diskRevision, diskRevision),
      })
    } else if (cur.projectId === projectId) {
      cur.setSyncState({ status: 'idle', projectId })
    }
    throw error
  }
}

export interface KeepLocalEditsAndSaveOptions
  extends Pick<ExternalProjectSyncControllerDeps, 'workspace' | 'sleep'> {
  readonly expectedDiskRevision?: number
}

export async function keepLocalEditsAndSave(
  projectId: string,
  options: KeepLocalEditsAndSaveOptions = {},
): Promise<boolean> {
  const syncState = useExternalProjectSyncStore.getState()
  const confirmedDiskRevision =
    typeof options.expectedDiskRevision === 'number' &&
    Number.isFinite(options.expectedDiskRevision)
      ? Math.floor(options.expectedDiskRevision)
      : syncState.status === 'conflict' && syncState.projectId === projectId
        ? syncState.diskRevision
        : (getLastPersistedProjectRevision(projectId) ?? useSessionStore.getState().revision)
  try {
    const saved = await saveTimelineOverwritingExternalRevision(projectId, confirmedDiskRevision)
    if (!saved) {
      return false
    }
    const cur = useExternalProjectSyncStore.getState()
    if (cur.projectId === projectId || cur.projectId === null) {
      cur.setSyncState({ status: 'idle', projectId })
    }
    return true
  } catch (error) {
    if (isRevisionConflictError(error) && error.actual !== undefined) {
      useExternalProjectSyncStore.getState().reportSaveRevisionConflict(
        projectId,
        error.actual,
        error.expected ?? confirmedDiskRevision,
      )
    }
    throw error
  }
}

/**
 * Stores the version that is about to be given up in a conflict as a project of its own.
 * `null` when that version cannot be read. The disk is copied only at `expectedDiskRevision`, the
 * one the person was asked about.
 */
export async function copyConflictVersion(
  projectId: string,
  version: 'mine' | 'disk',
  suffixLabel: string,
  expectedDiskRevision?: number,
): Promise<Project | null> {
  if (useProjectStore.getState().currentProject?.id !== projectId) return null
  const host = typeof window !== 'undefined' ? window.editorHost : undefined
  let projectJson: string | null = null
  if (version === 'mine') {
    await useSessionStore.getState().flush()
    const { sessionOpen, lastCommittedDoc } = useSessionStore.getState()
    if (useProjectStore.getState().currentProject?.id !== projectId) return null
    if (sessionOpen && host?.session) projectJson = await host.session.projectJson()
    else if (lastCommittedDoc) projectJson = JSON.stringify(lastCommittedDoc)
  } else if (host?.workspace) {
    const { workspace } = host
    const project = await readExternalProjectFromDisk(projectId, (path) => workspace.readText(path))
    const found = project?.revision ?? 1
    if (project && expectedDiskRevision !== undefined && found !== expectedDiskRevision) {
      const localBase = getLastPersistedProjectRevision(projectId) ?? expectedDiskRevision
      useExternalProjectSyncStore.getState().reportSaveRevisionConflict(projectId, found, localBase)
      throw new RevisionConflictError(
        `revision conflict: expected ${expectedDiskRevision}, found ${found}`,
        { expected: expectedDiskRevision, actual: found },
      )
    }
    projectJson = project ? JSON.stringify(project) : null
  }
  if (projectJson === null) return null
  return storeRecoveredCopy(projectId, projectJson, suffixLabel)
}

async function storeRecoveredCopy(
  projectId: string,
  projectJson: string,
  suffixLabel: string,
): Promise<Project> {
  const copy = await createRecoveredProjectCopy(projectId, projectJson, suffixLabel)
  useProjectStore.setState((state) => ({
    projects: [copy, ...state.projects.filter((p) => p.id !== copy.id)],
  }))
  return copy
}

export async function saveDivergentJournalAsCopy(
  projectId: string,
  suffixLabel = 'Recovered',
): Promise<Project | null> {
  const session = useSessionStore.getState()
  if (!session.divergentJournal || session.divergentJournal.projectId !== projectId) {
    return null
  }
  const extracted = await session.extractDivergentJournalSnapshot(projectId)
  if (!extracted) return null
  const copy = await storeRecoveredCopy(projectId, extracted.projectJson, suffixLabel)
  await useSessionStore.getState().discardDivergentJournal({
    projectId,
    backupPath: extracted.backupPath,
  })
  return copy
}

export function useExternalProjectSync(projectId: string): void {
  useEffect(() => {
    const controller = createExternalProjectSyncController(projectId)
    return () => {
      controller.dispose()
    }
  }, [projectId])
}
