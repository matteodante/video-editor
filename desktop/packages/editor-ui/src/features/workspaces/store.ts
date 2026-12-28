import { create } from 'zustand'
import { useEditorStore } from '@/shared/state/editor'
import {
  BUILTIN_WORKSPACE_PRESETS,
  cloneDockLayout,
  createUniqueCustomWorkspaceName,
  isWorkspacePresetId,
  movePanelToZone,
  normalizeDockLayout,
  togglePanelVisibility,
  updateDockSizes,
  WORKSPACE_PRESET_IDS,
} from './presets'
import type {
  DockLayout,
  DockPanelId,
  DockZoneId,
  DockZoneSizes,
  PersistedWorkspacesState,
  SavedWorkspace,
  WorkspacePresetId,
} from './types'

export const WORKSPACES_STORAGE_KEY = 'editor:dockableWorkspaces:v1'

function defaultBuiltinLayouts(): Record<WorkspacePresetId, DockLayout> {
  return {
    edit: cloneDockLayout(BUILTIN_WORKSPACE_PRESETS.edit),
    color: cloneDockLayout(BUILTIN_WORKSPACE_PRESETS.color),
    motion: cloneDockLayout(BUILTIN_WORKSPACE_PRESETS.motion),
    audio: cloneDockLayout(BUILTIN_WORKSPACE_PRESETS.audio),
  }
}

function loadPersistedWorkspaces(): PersistedWorkspacesState {
  const fallback: PersistedWorkspacesState = {
    version: 1,
    activeWorkspaceId: useEditorStore.getState().workspace,
    builtinLayouts: defaultBuiltinLayouts(),
    customWorkspaces: [],
  }
  if (typeof localStorage === 'undefined') return fallback
  try {
    const raw = localStorage.getItem(WORKSPACES_STORAGE_KEY)
    if (!raw) return fallback
    const parsed = JSON.parse(raw) as Partial<PersistedWorkspacesState>
    const builtinLayouts = defaultBuiltinLayouts()
    for (const presetId of WORKSPACE_PRESET_IDS) {
      builtinLayouts[presetId] = normalizeDockLayout(
        parsed.builtinLayouts?.[presetId],
        presetId,
      )
    }
    const customWorkspaces: SavedWorkspace[] = []
    if (Array.isArray(parsed.customWorkspaces)) {
      const seenIds = new Set<string>()
      for (const entry of parsed.customWorkspaces) {
        if (!entry || typeof entry !== 'object') continue
        const id = typeof entry.id === 'string' && entry.id.startsWith('custom:') ? entry.id : null
        const name = typeof entry.name === 'string' ? entry.name.trim() : ''
        if (!id || !name || seenIds.has(id)) continue
        seenIds.add(id)
        const basePreset: WorkspacePresetId = isWorkspacePresetId(entry.basePreset)
          ? entry.basePreset
          : 'edit'
        customWorkspaces.push({
          id,
          name,
          basePreset,
          builtin: false,
          layout: normalizeDockLayout(entry.layout, basePreset),
          updatedAt: typeof entry.updatedAt === 'number' ? entry.updatedAt : Date.now(),
        })
      }
    }
    const candidateActive = typeof parsed.activeWorkspaceId === 'string' ? parsed.activeWorkspaceId : fallback.activeWorkspaceId
    const activeExists =
      isWorkspacePresetId(candidateActive) ||
      customWorkspaces.some((w) => w.id === candidateActive)
    return {
      version: 1,
      activeWorkspaceId: activeExists ? candidateActive : fallback.activeWorkspaceId,
      builtinLayouts,
      customWorkspaces,
    }
  } catch {
    return fallback
  }
}

function persistWorkspaces(state: PersistedWorkspacesState): void {
  if (typeof localStorage === 'undefined') return
  try {
    localStorage.setItem(WORKSPACES_STORAGE_KEY, JSON.stringify(state))
  } catch {
    // Ignore quota/storage failures in restricted environments.
  }
}

let syncingEditorWorkspace = false

function syncEditorFromLayout(basePreset: WorkspacePresetId, layout: DockLayout): void {
  syncingEditorWorkspace = true
  try {
    const editor = useEditorStore.getState()
    if (editor.workspace !== basePreset) {
      editor.setWorkspace(basePreset)
    }
    const mediaVisible = !layout.hiddenPanels.includes('media')
    const propertiesVisible = !layout.hiddenPanels.includes('properties')
    const scopesVisible = !layout.hiddenPanels.includes('scopes')
    if (editor.leftSidebarOpen !== mediaVisible) {
      editor.setLeftSidebarOpen(mediaVisible)
    }
    if (editor.rightSidebarOpen !== propertiesVisible) {
      editor.setRightSidebarOpen(propertiesVisible)
    }
    if (editor.sidebarWidth !== layout.sizes.leftWidth) {
      editor.setSidebarWidth(layout.sizes.leftWidth)
    }
    if (editor.rightSidebarWidth !== layout.sizes.rightWidth) {
      editor.setRightSidebarWidth(layout.sizes.rightWidth)
    }
    if (editor.colorScopesOpen !== scopesVisible) {
      editor.setColorScopesOpen(scopesVisible)
    }
  } finally {
    syncingEditorWorkspace = false
  }
}

export interface WorkspacesStoreState {
  // External-only mode follows the transmit window across workspaces. Never persist it.
  externalOnly: boolean
  setExternalOnly(enabled: boolean): void
  activeWorkspaceId: string
  builtinLayouts: Record<WorkspacePresetId, DockLayout>
  customWorkspaces: readonly SavedWorkspace[]
  getActiveLayout(): DockLayout
  getActiveBasePreset(): WorkspacePresetId
  selectWorkspace(id: string): void
  movePanel(panelId: DockPanelId, targetZone: DockZoneId, targetIndex?: number): void
  togglePanel(panelId: DockPanelId, preferredZone?: DockZoneId): void
  setZoneSizes(partial: Partial<DockZoneSizes>): void
  resetActiveWorkspace(): void
  saveCustomWorkspace(name: string): SavedWorkspace
  deleteCustomWorkspace(id: string): void
  hydrateFromStorage(): void
}

function resolveActive(state: {
  activeWorkspaceId: string
  builtinLayouts: Record<WorkspacePresetId, DockLayout>
  customWorkspaces: readonly SavedWorkspace[]
}): { basePreset: WorkspacePresetId; layout: DockLayout } {
  if (isWorkspacePresetId(state.activeWorkspaceId)) {
    return {
      basePreset: state.activeWorkspaceId,
      layout: state.builtinLayouts[state.activeWorkspaceId],
    }
  }
  const custom = state.customWorkspaces.find((w) => w.id === state.activeWorkspaceId)
  if (custom) {
    return { basePreset: custom.basePreset, layout: custom.layout }
  }
  return { basePreset: 'edit', layout: state.builtinLayouts.edit }
}

const initial = loadPersistedWorkspaces()

export const useWorkspacesStore = create<WorkspacesStoreState>((set, get) => {
  const updateActiveLayout = (transform: (layout: DockLayout) => DockLayout) => {
    set((state) => {
      const activeId = state.activeWorkspaceId
      if (isWorkspacePresetId(activeId)) {
        const nextLayout = transform(state.builtinLayouts[activeId])
        const nextBuiltins = { ...state.builtinLayouts, [activeId]: nextLayout }
        persistWorkspaces({
          version: 1,
          activeWorkspaceId: activeId,
          builtinLayouts: nextBuiltins,
          customWorkspaces: state.customWorkspaces,
        })
        syncEditorFromLayout(activeId, nextLayout)
        return { builtinLayouts: nextBuiltins }
      }
      const nextCustom = state.customWorkspaces.map((ws) => {
        if (ws.id !== activeId) return ws
        const nextLayout = transform(ws.layout)
        syncEditorFromLayout(ws.basePreset, nextLayout)
        return { ...ws, layout: nextLayout, updatedAt: Date.now() }
      })
      persistWorkspaces({
        version: 1,
        activeWorkspaceId: activeId,
        builtinLayouts: state.builtinLayouts,
        customWorkspaces: nextCustom,
      })
      return { customWorkspaces: nextCustom }
    })
  }

  return {
    externalOnly: false,
    setExternalOnly: (externalOnly) => set({ externalOnly }),
    activeWorkspaceId: initial.activeWorkspaceId,
    builtinLayouts: initial.builtinLayouts,
    customWorkspaces: initial.customWorkspaces,

    getActiveLayout: () => resolveActive(get()).layout,
    getActiveBasePreset: () => resolveActive(get()).basePreset,

    selectWorkspace: (id) => {
      const state = get()
      const valid =
        isWorkspacePresetId(id) || state.customWorkspaces.some((w) => w.id === id)
      if (!valid) return
      const next = { ...state, activeWorkspaceId: id }
      const { basePreset, layout } = resolveActive(next)
      set({ activeWorkspaceId: id })
      persistWorkspaces({
        version: 1,
        activeWorkspaceId: id,
        builtinLayouts: state.builtinLayouts,
        customWorkspaces: state.customWorkspaces,
      })
      syncEditorFromLayout(basePreset, layout)
    },

    movePanel: (panelId, targetZone, targetIndex) => {
      updateActiveLayout((layout) => movePanelToZone(layout, panelId, targetZone, targetIndex))
    },

    togglePanel: (panelId, preferredZone) => {
      if (panelId === 'preview' && get().externalOnly) {
        set({ externalOnly: false })
        if (!get().getActiveLayout().hiddenPanels.includes('preview')) return
      }
      updateActiveLayout((layout) => togglePanelVisibility(layout, panelId, preferredZone))
    },

    setZoneSizes: (partial) => {
      updateActiveLayout((layout) => updateDockSizes(layout, partial))
    },

    resetActiveWorkspace: () => {
      const state = get()
      const { basePreset } = resolveActive(state)
      set({ externalOnly: false })
      const factory = cloneDockLayout(BUILTIN_WORKSPACE_PRESETS[basePreset])
      updateActiveLayout(() => factory)
    },

    saveCustomWorkspace: (name) => {
      const state = get()
      const { basePreset, layout } = resolveActive(state)
      const uniqueName = createUniqueCustomWorkspaceName(name, state.customWorkspaces)
      const slug = uniqueName
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, '-')
        .replace(/^-|-$/g, '')
      const id = `custom:${slug || 'workspace'}-${Date.now().toString(36)}`
      const created: SavedWorkspace = {
        id,
        name: uniqueName,
        basePreset,
        builtin: false,
        layout: cloneDockLayout(layout),
        updatedAt: Date.now(),
      }
      const nextCustom = [...state.customWorkspaces, created]
      set({
        activeWorkspaceId: id,
        customWorkspaces: nextCustom,
      })
      persistWorkspaces({
        version: 1,
        activeWorkspaceId: id,
        builtinLayouts: state.builtinLayouts,
        customWorkspaces: nextCustom,
      })
      return created
    },

    deleteCustomWorkspace: (id) => {
      const state = get()
      if (!id.startsWith('custom:')) return
      const nextCustom = state.customWorkspaces.filter((w) => w.id !== id)
      const nextActive = state.activeWorkspaceId === id ? 'edit' : state.activeWorkspaceId
      set({
        activeWorkspaceId: nextActive,
        customWorkspaces: nextCustom,
      })
      persistWorkspaces({
        version: 1,
        activeWorkspaceId: nextActive,
        builtinLayouts: state.builtinLayouts,
        customWorkspaces: nextCustom,
      })
      if (state.activeWorkspaceId === id) {
        syncEditorFromLayout('edit', state.builtinLayouts.edit)
      }
    },

    hydrateFromStorage: () => {
      const loaded = loadPersistedWorkspaces()
      set({
        activeWorkspaceId: loaded.activeWorkspaceId,
        builtinLayouts: loaded.builtinLayouts,
        customWorkspaces: loaded.customWorkspaces,
      })
      const { basePreset, layout } = resolveActive(loaded)
      syncEditorFromLayout(basePreset, layout)
    },
  }
})

useEditorStore.subscribe((state, prev) => {
  if (syncingEditorWorkspace || state.workspace === prev.workspace) return
  if (!isWorkspacePresetId(state.workspace)) return
  const wsState = useWorkspacesStore.getState()
  if (resolveActive(wsState).basePreset === state.workspace) return
  const nextId = state.workspace
  useWorkspacesStore.setState({ activeWorkspaceId: nextId })
  persistWorkspaces({
    version: 1,
    activeWorkspaceId: nextId,
    builtinLayouts: wsState.builtinLayouts,
    customWorkspaces: wsState.customWorkspaces,
  })
  syncEditorFromLayout(nextId, wsState.builtinLayouts[nextId])
})
