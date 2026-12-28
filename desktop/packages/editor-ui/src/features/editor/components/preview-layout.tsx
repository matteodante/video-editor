import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { create } from 'zustand'
import { usePlaybackStore } from '@/shared/state/playback'
import { mainPreviewFor } from '@/shared/state/preview-bridge/main-preview'
import { useCompositionNavigationStore, useCompositionsStore } from '@/features/editor/deps/timeline-store'
import { Button } from '@/components/ui/button'
import { Columns2, Pin } from 'lucide-react'
import { useWorkspacesStore } from '@/features/workspaces'
import { useEditorStore } from '@/shared/state/editor'
import {
  useCameraTrackerStore,
  useCornerPinStore,
  useMaskEditorStore,
  usePowerWindowEditorStore,
  usePuppetWarpStore,
  useSpatialEffectEditorStore,
  useTrackerStore,
} from '@/features/editor/deps/preview'
import { useMulticamStore } from '@/features/multicam'

interface ExternalCanvasToolsState {
  activeToolIds: Readonly<Record<string, boolean>>
  setToolActive: (toolId: string, active: boolean) => void
}

export const useExternalCanvasToolsStore = create<ExternalCanvasToolsState>()((set) => ({
  activeToolIds: {},
  setToolActive: (toolId, active) =>
    set((state) => {
      const currentlyActive = Boolean(state.activeToolIds[toolId])
      if (currentlyActive === active) return state
      if (!active) {
        const { [toolId]: _, ...rest } = state.activeToolIds
        return { activeToolIds: rest }
      }
      return { activeToolIds: { ...state.activeToolIds, [toolId]: true } }
    }),
}))

/** Lets host extensions declare an interactive canvas tool without coupling to core UI. */
export function setExternalCanvasToolActive(toolId: string, active: boolean): void {
  useExternalCanvasToolsStore.getState().setToolActive(toolId, active)
}

interface CompositionEntryHintState {
  entryItemIdByCompositionId: Readonly<Record<string, string>>
  recordEntry: (compositionId: string, entryItemId: string | null) => void
}

export const useCompositionEntryHintStore = create<CompositionEntryHintState>()((set) => ({
  entryItemIdByCompositionId: {},
  recordEntry: (compositionId, entryItemId) =>
    set((state) => {
      const current = state.entryItemIdByCompositionId[compositionId]
      if (!entryItemId) {
        if (current === undefined) return state
        const { [compositionId]: _, ...rest } = state.entryItemIdByCompositionId
        return { entryItemIdByCompositionId: rest }
      }
      if (current === entryItemId) return state
      return {
        entryItemIdByCompositionId: {
          ...state.entryItemIdByCompositionId,
          [compositionId]: entryItemId,
        },
      }
    }),
}))

export function recordCompositionEntryHint(
  compositionId: string,
  entryItemId: string | null,
): void {
  useCompositionEntryHintStore.getState().recordEntry(compositionId, entryItemId)
}

export function isInteractiveCanvasToolActive(): boolean {
  const mask = useMaskEditorStore.getState()
  return (
    mask.isEditing ||
    mask.penMode ||
    mask.shapePenMode ||
    useCornerPinStore.getState().isEditing ||
    usePowerWindowEditorStore.getState().isEditing ||
    useSpatialEffectEditorStore.getState().isEditing ||
    usePuppetWarpStore.getState().isActive ||
    useTrackerStore.getState().isActive ||
    useCameraTrackerStore.getState().isActive ||
    useMulticamStore.getState().isMonitorOpen ||
    Object.keys(useExternalCanvasToolsStore.getState().activeToolIds).length > 0
  )
}

export function readPreviewLayout(): { hideProgram: boolean; controlsOnly: boolean } {
  const ws = useWorkspacesStore.getState()
  const hidden = ws.externalOnly || ws.getActiveLayout().hiddenPanels.includes('preview')
  const editor = useEditorStore.getState()
  const sideMonitor = editor.workspace === 'color' ? editor.colorScopesOpen : !!editor.sourcePreviewMediaId
  const hideProgram = hidden && !isInteractiveCanvasToolActive()
  return { hideProgram, controlsOnly: hideProgram && !sideMonitor }
}

export function useInteractiveCanvasToolActive(): boolean {
  const editingMask = useMaskEditorStore((s) => s.isEditing || s.penMode || s.shapePenMode)
  const cornerPin = useCornerPinStore((s) => s.isEditing)
  const powerWindow = usePowerWindowEditorStore((s) => s.isEditing)
  const spatialEffect = useSpatialEffectEditorStore((s) => s.isEditing)
  const warp = usePuppetWarpStore((s) => s.isActive)
  const tracker = useTrackerStore((s) => s.isActive)
  const cameraTracker = useCameraTrackerStore((s) => s.isActive)
  const multicam = useMulticamStore((s) => s.isMonitorOpen)
  const externalTool = useExternalCanvasToolsStore((s) => Object.keys(s.activeToolIds).length > 0)
  return (
    editingMask ||
    cornerPin ||
    powerWindow ||
    spatialEffect ||
    warp ||
    tracker ||
    cameraTracker ||
    multicam ||
    externalTool
  )
}

// Keep tools that need direct manipulation on the program image usable.
export function usePreviewLayout() {
  const hidden = useWorkspacesStore((s) => s.externalOnly || s.getActiveLayout().hiddenPanels.includes('preview'))
  const interactiveToolActive = useInteractiveCanvasToolActive()
  const sideMonitor = useEditorStore((s) => s.workspace === 'color' ? s.colorScopesOpen : !!s.sourcePreviewMediaId)
  const hideProgram = hidden && !interactiveToolActive
  return { hideProgram, controlsOnly: hideProgram && !sideMonitor }
}

export const controlsOnlyStyle = { flexGrow: 0, flexShrink: 0, flexBasis: 'var(--editor-preview-controls-height)' }

export function PreviewSplitHandle({
  onMouseDown,
  onReset,
  showReset,
  resetLabel,
  resetTooltip,
}: {
  onMouseDown: (event: React.MouseEvent<HTMLDivElement>) => void
  onReset: () => void
  showReset: boolean
  resetLabel: string
  resetTooltip: string
}) {
  return (
    <div
      onMouseDown={onMouseDown}
      className="w-1.5 cursor-col-resize hover:bg-primary/50 active:bg-primary/70 bg-border transition-colors flex-shrink-0 relative group"
    >
      {showReset && (
        <button
          onMouseDown={(event) => event.stopPropagation()}
          onClick={onReset}
          className="absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 z-10 w-6 h-6 rounded-full bg-muted border border-border flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity cursor-pointer hover:bg-primary hover:border-primary hover:[&>svg]:text-primary-foreground"
          aria-label={resetLabel}
          data-tooltip={resetTooltip}
        >
          <Columns2 className="w-3.5 h-3.5 text-muted-foreground" />
        </button>
      )}
    </div>
  )
}

// This is a monitor preference, never a camera or a change to the project.
export function useMainPreview(id: string | null, fps: number | undefined, disabled: boolean) {
  const { t } = useTranslation()
  const [pinnedCompositionId, setPinnedCompositionId] = useState<string | null>(null)
  const pinned = Boolean(id && pinnedCompositionId === id)
  const root = useCompositionNavigationStore(s => s.mainHolder ?? s.stashStack[0])
  const crumbs = useCompositionNavigationStore(s => s.breadcrumbs)
  const compositions = useCompositionsStore(s => s.compositionById)
  const entryHint = useCompositionEntryHintStore((s) => (id ? s.entryItemIdByCompositionId[id] : undefined))
  const view = useMemo(() => {
    if (!id || !root || !fps || disabled) return null
    const crumbEntryIds = crumbs.flatMap((c) => (c.entryItemId ? [c.entryItemId] : []))
    const activeCrumbHasEntry = Boolean(crumbs[crumbs.length - 1]?.entryItemId)
    const entryIds =
      !activeCrumbHasEntry && entryHint && !crumbEntryIds.includes(entryHint)
        ? [...crumbEntryIds, entryHint]
        : crumbEntryIds
    return mainPreviewFor(id, root, fps, compositions, entryIds)
  }, [id, root, fps, compositions, crumbs, entryHint, disabled])
  const label = t(pinned ? 'workspaces.localView' : 'workspaces.finalView')
  const finalBannerLabel = t('workspaces.finalOverlaysPaused')
  const togglePinned = () => {
    usePlaybackStore.getState().pause()
    setPinnedCompositionId(pinned ? null : id)
  }
  const activeMainPreview = pinned ? view : null
  return {
    mainPreview: activeMainPreview,
    finalBanner: activeMainPreview && (
      <button
        type="button"
        data-testid="final-preview-indicator"
        onClick={() => {
          usePlaybackStore.getState().pause()
          setPinnedCompositionId(null)
        }}
        title={t('workspaces.localView')}
        data-tooltip={t('workspaces.localView')}
        aria-label={`${finalBannerLabel} — ${t('workspaces.localView')}`}
        className="absolute right-2.5 top-2.5 z-30 inline-flex items-center gap-1.5 rounded-md border border-primary/40 bg-background/85 px-2 py-1 text-[11px] font-medium text-foreground shadow-sm backdrop-blur-sm hover:bg-background"
      >
        <Pin className="h-3 w-3 shrink-0 text-primary" />
        <span>{finalBannerLabel}</span>
      </button>
    ),
    pinButton: view && (
      <Button
        type="button"
        variant={pinned ? 'default' : 'ghost'}
        className="h-6 gap-1 px-1.5 text-[11px]"
        data-testid="pin-main-preview"
        aria-label={label}
        aria-pressed={pinned}
        title={label}
        data-tooltip={label}
        onClick={togglePinned}
      >
        <Pin className="h-3 w-3 shrink-0" />
        <span className={pinned ? 'inline' : 'hidden @[480px]:inline'}>{t('workspaces.final')}</span>
      </Button>
    ),
  }
}
