import { memo, useCallback, useState, type DragEvent } from 'react'
import { useTranslation } from 'react-i18next'
import {
  BookmarkPlus,
  Check,
  ChevronDown,
  Eye,
  EyeOff,
  GripVertical,
  Layers,
  LayoutGrid,
  Palette,
  RotateCcw,
  Scissors,
  Sliders,
  Trash2,
} from 'lucide-react'
import type { LucideIcon } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Separator } from '@/components/ui/separator'
import { cn } from '@/shared/ui/cn'
import { DOCK_PANEL_IDS, DOCK_ZONE_IDS, isDockPanelId } from '../presets'
import { useWorkspacesStore } from '../store'
import type { DockPanelId, DockZoneId, WorkspacePresetId } from '../types'

const PRESET_TABS: readonly {
  readonly id: WorkspacePresetId
  readonly icon: LucideIcon
  readonly labelKey: string
}[] = [
  { id: 'edit', icon: Scissors, labelKey: 'workspaces.presets.edit' },
  { id: 'color', icon: Palette, labelKey: 'workspaces.presets.color' },
  { id: 'motion', icon: Layers, labelKey: 'workspaces.presets.motion' },
  { id: 'audio', icon: Sliders, labelKey: 'workspaces.presets.audio' },
]

const PANEL_LABEL_KEY: Record<DockPanelId, string> = {
  media: 'workspaces.panels.media',
  preview: 'workspaces.panels.preview',
  properties: 'workspaces.panels.properties',
  timeline: 'workspaces.panels.timeline',
  scopes: 'workspaces.panels.scopes',
  'audio-mixer': 'workspaces.panels.audioMixer',
}

const ZONE_LABEL_KEY: Record<DockZoneId, string> = {
  left: 'workspaces.zones.left',
  center: 'workspaces.zones.center',
  right: 'workspaces.zones.right',
  bottom: 'workspaces.zones.bottom',
}

const DND_MIME = 'application/x-editor-dock-panel'

export const WorkspaceManagerBar = memo(function WorkspaceManagerBar() {
  const { t } = useTranslation()
  const activeWorkspaceId = useWorkspacesStore((s) => s.activeWorkspaceId)
  const builtinLayouts = useWorkspacesStore((s) => s.builtinLayouts)
  const customWorkspaces = useWorkspacesStore((s) => s.customWorkspaces)
  const selectWorkspace = useWorkspacesStore((s) => s.selectWorkspace)
  const movePanel = useWorkspacesStore((s) => s.movePanel)
  const togglePanel = useWorkspacesStore((s) => s.togglePanel)
  const resetActiveWorkspace = useWorkspacesStore((s) => s.resetActiveWorkspace)
  const saveCustomWorkspace = useWorkspacesStore((s) => s.saveCustomWorkspace)
  const deleteCustomWorkspace = useWorkspacesStore((s) => s.deleteCustomWorkspace)

  const [menuOpen, setMenuOpen] = useState(false)
  const [newName, setNewName] = useState('')
  const [draggingPanel, setDraggingPanel] = useState<DockPanelId | null>(null)
  const [dragOverZone, setDragOverZone] = useState<DockZoneId | null>(null)

  const activeCustom = customWorkspaces.find((w) => w.id === activeWorkspaceId) ?? null
  const activeLayout = activeCustom
    ? activeCustom.layout
    : (builtinLayouts[activeWorkspaceId as WorkspacePresetId] ?? builtinLayouts.edit)

  const handleSaveCustom = useCallback(() => {
    const trimmed = newName.trim()
    if (!trimmed) return
    saveCustomWorkspace(trimmed)
    setNewName('')
  }, [newName, saveCustomWorkspace])

  const handleDragStart = useCallback((panelId: DockPanelId, event: DragEvent<HTMLDivElement>) => {
    setDraggingPanel(panelId)
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData(DND_MIME, panelId)
    event.dataTransfer.setData('text/plain', panelId)
  }, [])

  const handleDragEnd = useCallback(() => {
    setDraggingPanel(null)
    setDragOverZone(null)
  }, [])

  const handleDragOverZone = useCallback((zone: DockZoneId, event: DragEvent<HTMLDivElement>) => {
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
    setDragOverZone(zone)
  }, [])

  const handleDropZone = useCallback(
    (zone: DockZoneId, event: DragEvent<HTMLDivElement>) => {
      event.preventDefault()
      const raw = event.dataTransfer.getData(DND_MIME) || event.dataTransfer.getData('text/plain')
      const panelId = isDockPanelId(raw) ? raw : draggingPanel
      if (panelId) {
        movePanel(panelId, zone)
      }
      setDraggingPanel(null)
      setDragOverZone(null)
    },
    [draggingPanel, movePanel],
  )

  return (
    <div className="flex items-center gap-1">
      <div
        role="tablist"
        aria-label={t('workspaces.ariaLabel')}
        className="flex items-center gap-0.5 rounded-md bg-muted p-0.5"
      >
        {PRESET_TABS.map(({ id, icon: Icon, labelKey }) => {
          const isActive = activeWorkspaceId === id
          return (
            <button
              key={id}
              type="button"
              role="tab"
              data-testid={`workspace-tab-${id}`}
              aria-selected={isActive}
              onClick={() => selectWorkspace(id)}
              className={cn(
                'flex h-7 items-center gap-1.5 rounded-[5px] px-2.5 text-xs font-medium transition-colors',
                isActive
                  ? 'bg-background text-foreground shadow-sm'
                  : 'text-muted-foreground hover:text-foreground',
              )}
            >
              <Icon className="h-3.5 w-3.5" />
              {t(labelKey)}
            </button>
          )
        })}
        {activeCustom && (
          <button
            type="button"
            role="tab"
            data-testid="workspace-tab-custom-active"
            aria-selected
            onClick={() => setMenuOpen(true)}
            className="flex h-7 max-w-[120px] items-center gap-1.5 rounded-[5px] bg-background px-2.5 text-xs font-medium text-foreground shadow-sm"
          >
            <LayoutGrid className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate">{activeCustom.name}</span>
          </button>
        )}
      </div>

      <Popover open={menuOpen} onOpenChange={setMenuOpen}>
        <PopoverTrigger asChild>
          <Button
            variant="ghost"
            size="sm"
            className="h-7 gap-1 px-2 text-xs text-muted-foreground hover:text-foreground"
            data-testid="workspace-layout-menu-trigger"
            aria-label={t('workspaces.manageWorkspaces')}
            data-tooltip={t('workspaces.manageWorkspaces')}
            data-tooltip-side="bottom"
          >
            <LayoutGrid className="h-3.5 w-3.5" />
            <ChevronDown className="h-3 w-3" />
          </Button>
        </PopoverTrigger>
        <PopoverContent align="center" sideOffset={8} className="w-[340px] p-3">
          <div className="space-y-3">
            <div className="flex items-center justify-between">
              <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                {t('workspaces.dockLayoutTitle')}
              </span>
              <Button
                variant="ghost"
                size="sm"
                className="h-6 gap-1 px-2 text-xs"
                onClick={resetActiveWorkspace}
                data-testid="workspace-reset-btn"
              >
                <RotateCcw className="h-3 w-3" />
                {t('workspaces.resetPreset')}
              </Button>
            </div>

            <p className="text-[11px] text-muted-foreground">{t('workspaces.dragHint')}</p>

            {/* Interactive drag-and-drop dock zones */}
            <div className="grid grid-cols-2 gap-2" data-testid="workspace-dock-zones">
              {DOCK_ZONE_IDS.map((zoneId) => {
                const panels = activeLayout.zones[zoneId]
                const isOver = dragOverZone === zoneId
                return (
                  <div
                    key={zoneId}
                    data-testid={`dock-zone-${zoneId}`}
                    onDragOver={(e) => handleDragOverZone(zoneId, e)}
                    onDragLeave={() => setDragOverZone((cur) => (cur === zoneId ? null : cur))}
                    onDrop={(e) => handleDropZone(zoneId, e)}
                    className={cn(
                      'min-h-[62px] rounded-md border border-dashed p-1.5 transition-colors',
                      isOver
                        ? 'border-primary bg-primary/10'
                        : 'border-border bg-muted/30',
                    )}
                  >
                    <div className="mb-1 text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
                      {t(ZONE_LABEL_KEY[zoneId])}
                    </div>
                    <div className="flex flex-wrap gap-1">
                      {panels.length === 0 ? (
                        <span className="text-[11px] italic text-muted-foreground/70">
                          {t('workspaces.emptyZone')}
                        </span>
                      ) : (
                        panels.map((panelId) => (
                          <div
                            key={panelId}
                            draggable
                            data-testid={`dock-panel-${panelId}`}
                            onDragStart={(e) => handleDragStart(panelId, e)}
                            onDragEnd={handleDragEnd}
                            className="flex cursor-grab items-center gap-1 rounded bg-background px-1.5 py-0.5 text-[11px] font-medium shadow-xs border border-border active:cursor-grabbing"
                          >
                            <GripVertical className="h-3 w-3 text-muted-foreground" />
                            <span>{t(PANEL_LABEL_KEY[panelId])}</span>
                          </div>
                        ))
                      )}
                    </div>
                  </div>
                )
              })}
            </div>

            {/* Panel visibility toggles */}
            <div className="space-y-1">
              <div className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
                {t('workspaces.panelsTitle')}
              </div>
              <div className="flex flex-wrap gap-1">
                {DOCK_PANEL_IDS.filter((id) => id !== 'preview').map((panelId) => {
                  const visible = !activeLayout.hiddenPanels.includes(panelId)
                  return (
                    <Button
                      key={panelId}
                      type="button"
                      size="sm"
                      variant={visible ? 'secondary' : 'outline'}
                      className="h-6 gap-1 px-2 text-[11px]"
                      data-testid={`toggle-panel-${panelId}`}
                      onClick={() => togglePanel(panelId)}
                    >
                      {visible ? <Eye className="h-3 w-3" /> : <EyeOff className="h-3 w-3" />}
                      {t(PANEL_LABEL_KEY[panelId])}
                    </Button>
                  )
                })}
              </div>
            </div>

            <Separator />

            {/* Custom workspaces list + save form */}
            <div className="space-y-2">
              <div className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
                {t('workspaces.customWorkspacesTitle')}
              </div>

              {customWorkspaces.length === 0 ? (
                <p className="text-xs text-muted-foreground">{t('workspaces.noCustomWorkspaces')}</p>
              ) : (
                <div className="max-h-28 space-y-1 overflow-y-auto">
                  {customWorkspaces.map((ws) => {
                    const selected = activeWorkspaceId === ws.id
                    return (
                      <div
                        key={ws.id}
                        className="flex items-center justify-between gap-1 rounded-md px-1.5 py-1 hover:bg-muted/60"
                      >
                        <button
                          type="button"
                          onClick={() => selectWorkspace(ws.id)}
                          data-testid={`custom-workspace-select-${ws.id}`}
                          className="flex min-w-0 flex-1 items-center gap-1.5 text-left text-xs font-medium"
                        >
                          <Check className={cn('h-3.5 w-3.5 shrink-0', selected ? 'opacity-100' : 'opacity-0')} />
                          <span className="truncate">{ws.name}</span>
                        </button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className="h-6 w-6 text-muted-foreground hover:text-destructive"
                          aria-label={t('workspaces.deleteCustomAria', { name: ws.name })}
                          data-testid={`custom-workspace-delete-${ws.id}`}
                          onClick={() => deleteCustomWorkspace(ws.id)}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    )
                  })}
                </div>
              )}

              <div className="flex items-center gap-1.5">
                <input
                  type="text"
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault()
                      handleSaveCustom()
                    }
                  }}
                  placeholder={t('workspaces.customNamePlaceholder')}
                  aria-label={t('workspaces.customNamePlaceholder')}
                  data-testid="custom-workspace-name-input"
                  className="h-7 flex-1 rounded-md border border-input bg-background px-2 text-xs focus:outline-none focus:ring-1 focus:ring-ring"
                />
                <Button
                  type="button"
                  size="sm"
                  className="h-7 gap-1 px-2.5 text-xs"
                  disabled={newName.trim().length === 0}
                  onClick={handleSaveCustom}
                  data-testid="custom-workspace-save-btn"
                >
                  <BookmarkPlus className="h-3.5 w-3.5" />
                  {t('workspaces.saveCustom')}
                </Button>
              </div>
            </div>
          </div>
        </PopoverContent>
      </Popover>
    </div>
  )
})
