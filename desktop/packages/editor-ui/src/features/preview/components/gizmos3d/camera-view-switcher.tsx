import { useTranslation } from 'react-i18next'
import {
  Columns2,
  Hand,
  Maximize2,
  Move,
  Orbit,
  Rotate3d,
  RotateCcw,
  Square,
  ZoomIn,
  type LucideIcon,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  CAMERA_VIEW_PRESETS,
  type CameraNavMode,
  type CameraViewPreset,
  type GizmoMode3D,
  type ViewportLayoutMode,
} from './math3d'

export interface CameraViewSwitcherProps {
  viewPreset: CameraViewPreset
  layoutMode: ViewportLayoutMode
  gizmoMode: GizmoMode3D
  cameraNavMode: CameraNavMode
  onViewPresetChange: (preset: CameraViewPreset) => void
  onLayoutModeChange: (layout: ViewportLayoutMode) => void
  onGizmoModeChange: (mode: GizmoMode3D) => void
  onCameraNavModeChange: (mode: CameraNavMode) => void
  onResetOrbit?: () => void
}

const VIEW_LABEL_KEYS: Record<CameraViewPreset, string> = {
  activeCamera: 'scene3d.views.activeCamera',
  top: 'scene3d.views.top',
  bottom: 'scene3d.views.bottom',
  front: 'scene3d.views.front',
  back: 'scene3d.views.back',
  left: 'scene3d.views.left',
  right: 'scene3d.views.right',
  customView1: 'scene3d.views.customView1',
  customView2: 'scene3d.views.customView2',
  customView3: 'scene3d.views.customView3',
}

const GIZMO_MODES: readonly { id: GizmoMode3D; labelKey: string; Icon: LucideIcon }[] = [
  { id: 'translate', labelKey: 'scene3d.gizmos.translate', Icon: Move },
  { id: 'rotate', labelKey: 'scene3d.gizmos.rotate', Icon: Rotate3d },
  { id: 'scale', labelKey: 'scene3d.gizmos.scale', Icon: Maximize2 },
]

const NAV_MODES: readonly { id: CameraNavMode; labelKey: string; Icon: LucideIcon }[] = [
  { id: 'orbit', labelKey: 'scene3d.cameraNav.orbit', Icon: Orbit },
  { id: 'pan', labelKey: 'scene3d.cameraNav.pan', Icon: Hand },
  { id: 'dolly', labelKey: 'scene3d.cameraNav.dolly', Icon: ZoomIn },
]

export function CameraViewSwitcher({
  viewPreset,
  layoutMode,
  gizmoMode,
  cameraNavMode,
  onViewPresetChange,
  onLayoutModeChange,
  onGizmoModeChange,
  onCameraNavModeChange,
  onResetOrbit,
}: CameraViewSwitcherProps) {
  const { t } = useTranslation()

  return (
    <div
      data-testid="camera-view-switcher"
      className="flex flex-nowrap items-center gap-1 rounded-full border border-border/60 bg-background/80 px-1.5 py-0.5 text-xs shadow-md backdrop-blur-md"
    >
      <div className="flex shrink-0 items-center gap-0.5">
        {GIZMO_MODES.map(({ id, labelKey, Icon }) => {
          const label = t(labelKey)
          return (
            <Button
              key={id}
              variant={gizmoMode === id ? 'secondary' : 'ghost'}
              size="icon"
              data-testid={`scene3d-gizmo-${id}`}
              aria-pressed={gizmoMode === id}
              aria-label={label}
              title={label}
              data-tooltip={label}
              onClick={() => onGizmoModeChange(id)}
              className="h-6 w-6 shrink-0"
            >
              <Icon className="h-3.5 w-3.5" />
            </Button>
          )
        })}
      </div>

      <span className="h-3.5 w-px shrink-0 bg-border/60" aria-hidden="true" />

      <div className="flex shrink-0 items-center gap-0.5">
        {NAV_MODES.map(({ id, labelKey, Icon }) => {
          const label = t(labelKey)
          return (
            <Button
              key={id}
              variant={cameraNavMode === id ? 'secondary' : 'ghost'}
              size="icon"
              data-testid={`scene3d-nav-${id}`}
              aria-pressed={cameraNavMode === id}
              aria-label={label}
              title={label}
              data-tooltip={label}
              onClick={() => onCameraNavModeChange(id)}
              className="h-6 w-6 shrink-0"
            >
              <Icon className="h-3.5 w-3.5" />
            </Button>
          )
        })}
        {onResetOrbit ? (
          <Button
            variant="ghost"
            size="icon"
            data-testid="scene3d-reset-orbit"
            aria-label={t('scene3d.cameraNav.reset')}
            title={t('scene3d.cameraNav.reset')}
            data-tooltip={t('scene3d.cameraNav.reset')}
            onClick={onResetOrbit}
            className="h-6 w-6 shrink-0"
          >
            <RotateCcw className="h-3.5 w-3.5" />
          </Button>
        ) : null}
      </div>

      <span className="h-3.5 w-px shrink-0 bg-border/60" aria-hidden="true" />

      <div className="flex shrink-0 items-center gap-0.5">
        <Button
          variant={layoutMode === 'single' ? 'secondary' : 'ghost'}
          size="icon"
          data-testid="scene3d-layout-single"
          aria-pressed={layoutMode === 'single'}
          aria-label={t('scene3d.layout.single')}
          title={t('scene3d.layout.single')}
          data-tooltip={t('scene3d.layout.single')}
          onClick={() => onLayoutModeChange('single')}
          className="h-6 w-6 shrink-0"
        >
          <Square className="h-3.5 w-3.5" />
        </Button>
        <Button
          variant={layoutMode === 'twoUpActiveTop' ? 'secondary' : 'ghost'}
          size="icon"
          data-testid="scene3d-layout-two-up"
          aria-pressed={layoutMode === 'twoUpActiveTop'}
          aria-label={t('scene3d.layout.twoUpActiveTop')}
          title={t('scene3d.layout.twoUpActiveTop')}
          data-tooltip={t('scene3d.layout.twoUpActiveTop')}
          onClick={() => onLayoutModeChange('twoUpActiveTop')}
          className="h-6 w-6 shrink-0"
        >
          <Columns2 className="h-3.5 w-3.5" />
        </Button>
      </div>

      <span className="h-3.5 w-px shrink-0 bg-border/60" aria-hidden="true" />

      <label className="sr-only" htmlFor="scene3d-view-select">
        {t('scene3d.views.label')}
      </label>
      <select
        id="scene3d-view-select"
        data-testid="scene3d-view-select"
        value={viewPreset}
        onChange={(e) => onViewPresetChange(e.target.value as CameraViewPreset)}
        title={t('scene3d.views.label')}
        className="h-6 max-w-[128px] shrink-0 rounded border border-border/60 bg-background/90 px-1.5 text-[11px] text-foreground focus:outline-none focus:ring-1 focus:ring-ring"
      >
        {CAMERA_VIEW_PRESETS.map((preset) => (
          <option key={preset} value={preset}>
            {t(VIEW_LABEL_KEYS[preset])}
          </option>
        ))}
      </select>
    </div>
  )
}
