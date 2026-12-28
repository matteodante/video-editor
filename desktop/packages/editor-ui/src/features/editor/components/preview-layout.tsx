import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { usePlaybackStore } from '@/shared/state/playback'
import { mainPreviewFor } from '@/shared/state/preview-bridge/main-preview'
import { useCompositionNavigationStore, useCompositionsStore } from '@/features/editor/deps/timeline-store'
import { Button } from '@/components/ui/button'
import { Columns2, Pin } from 'lucide-react'
import { useWorkspacesStore } from '@/features/workspaces'
import { useEditorStore } from '@/shared/state/editor'
import { useMaskEditorStore } from '@/features/editor/deps/preview'
import { useMulticamStore } from '@/features/multicam'

// Keep tools that need direct manipulation on the program image usable.
export function usePreviewLayout() {
  const hidden = useWorkspacesStore((s) => s.externalOnly || s.getActiveLayout().hiddenPanels.includes('preview'))
  const editingMask = useMaskEditorStore((s) => s.isEditing || s.penMode || s.shapePenMode)
  const multicam = useMulticamStore((s) => s.isMonitorOpen)
  const sideMonitor = useEditorStore((s) => s.workspace === 'color' ? s.colorScopesOpen : !!s.sourcePreviewMediaId)
  const hideProgram = hidden && !editingMask && !multicam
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
  const [pinned, setPinned] = useState(false)
  const root = useCompositionNavigationStore(s => s.mainHolder ?? s.stashStack[0])
  const crumbs = useCompositionNavigationStore(s => s.breadcrumbs)
  const compositions = useCompositionsStore(s => s.compositionById)
  const view = useMemo(() => {
    if (!id || !root || !fps || disabled) return null
    return mainPreviewFor(id, root, fps, compositions, crumbs.flatMap(c => c.entryItemId ? [c.entryItemId] : []))
  }, [id, root, fps, compositions, crumbs, disabled])
  const label = t(pinned ? 'workspaces.localView' : 'workspaces.finalView')
  return {
    mainPreview: pinned ? view : null,
    pinButton: view && (
      <Button
        type="button"
        variant={pinned ? 'default' : 'ghost'}
        className="h-6 gap-1 px-1.5 text-[11px]"
        data-testid="pin-main-preview"
        aria-label={label}
        aria-pressed={pinned}
        data-tooltip={label}
        onClick={() => {
          usePlaybackStore.getState().pause()
          setPinned(!pinned)
        }}
      >
        <Pin className="h-3 w-3" />
        <span className="hidden @[480px]:inline">{t('workspaces.final')}</span>
      </Button>
    ),
  }
}
