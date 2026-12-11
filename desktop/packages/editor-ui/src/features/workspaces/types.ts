import type { EditorWorkspaceId } from '@/config/editor-workspaces'

export type WorkspacePresetId = EditorWorkspaceId

export type DockZoneId = 'left' | 'center' | 'right' | 'bottom'

export type DockPanelId =
  | 'media'
  | 'preview'
  | 'properties'
  | 'timeline'
  | 'scopes'
  | 'audio-mixer'

export interface DockZoneSizes {
  readonly leftWidth: number
  readonly rightWidth: number
  readonly bottomPercent: number
}

export interface DockLayout {
  readonly zones: Record<DockZoneId, readonly DockPanelId[]>
  readonly hiddenPanels: readonly DockPanelId[]
  readonly sizes: DockZoneSizes
}

export interface SavedWorkspace {
  readonly id: string
  readonly name: string
  readonly basePreset: WorkspacePresetId
  readonly builtin: boolean
  readonly layout: DockLayout
  readonly updatedAt: number
}

export interface PersistedWorkspacesState {
  readonly version: 1
  readonly activeWorkspaceId: string
  readonly builtinLayouts: Record<WorkspacePresetId, DockLayout>
  readonly customWorkspaces: readonly SavedWorkspace[]
}
