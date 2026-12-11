import { useTranslation } from 'react-i18next'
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

  const gizmoModes: readonly { id: GizmoMode3D; labelKey: string }[] = [
    { id: 'translate', labelKey: 'scene3d.gizmos.translate' },
    { id: 'rotate', labelKey: 'scene3d.gizmos.rotate' },
    { id: 'scale', labelKey: 'scene3d.gizmos.scale' },
  ]

  const navModes: readonly { id: CameraNavMode; labelKey: string }[] = [
    { id: 'orbit', labelKey: 'scene3d.cameraNav.orbit' },
    { id: 'pan', labelKey: 'scene3d.cameraNav.pan' },
    { id: 'dolly', labelKey: 'scene3d.cameraNav.dolly' },
  ]

  return (
    <div
      data-testid="camera-view-switcher"
      className="flex flex-wrap items-center gap-1.5 rounded-md border border-border/60 bg-background/85 px-2 py-1 text-xs backdrop-blur-sm"
    >
      <label className="sr-only" htmlFor="scene3d-view-select">
        {t('scene3d.views.label')}
      </label>
      <select
        id="scene3d-view-select"
        data-testid="scene3d-view-select"
        value={viewPreset}
        onChange={(e) => onViewPresetChange(e.target.value as CameraViewPreset)}
        className="h-6 rounded border border-border bg-background px-1.5 text-xs text-foreground"
      >
        {CAMERA_VIEW_PRESETS.map((preset) => (
          <option key={preset} value={preset}>
            {t(VIEW_LABEL_KEYS[preset])}
          </option>
        ))}
      </select>

      <div className="flex items-center gap-0.5 border-l border-border/60 pl-1.5">
        <Button
          variant={layoutMode === 'single' ? 'secondary' : 'ghost'}
          size="sm"
          data-testid="scene3d-layout-single"
          aria-pressed={layoutMode === 'single'}
          onClick={() => onLayoutModeChange('single')}
          className="h-6 px-1.5 text-[11px]"
        >
          {t('scene3d.layout.single')}
        </Button>
        <Button
          variant={layoutMode === 'twoUpActiveTop' ? 'secondary' : 'ghost'}
          size="sm"
          data-testid="scene3d-layout-two-up"
          aria-pressed={layoutMode === 'twoUpActiveTop'}
          onClick={() => onLayoutModeChange('twoUpActiveTop')}
          className="h-6 px-1.5 text-[11px]"
        >
          {t('scene3d.layout.twoUpActiveTop')}
        </Button>
      </div>

      <div className="flex items-center gap-0.5 border-l border-border/60 pl-1.5">
        {gizmoModes.map((m) => (
          <Button
            key={m.id}
            variant={gizmoMode === m.id ? 'secondary' : 'ghost'}
            size="sm"
            data-testid={`scene3d-gizmo-${m.id}`}
            aria-pressed={gizmoMode === m.id}
            onClick={() => onGizmoModeChange(m.id)}
            className="h-6 px-1.5 text-[11px]"
          >
            {t(m.labelKey)}
          </Button>
        ))}
      </div>

      <div className="flex items-center gap-0.5 border-l border-border/60 pl-1.5">
        {navModes.map((m) => (
          <Button
            key={m.id}
            variant={cameraNavMode === m.id ? 'secondary' : 'ghost'}
            size="sm"
            data-testid={`scene3d-nav-${m.id}`}
            aria-pressed={cameraNavMode === m.id}
            onClick={() => onCameraNavModeChange(m.id)}
            className="h-6 px-1.5 text-[11px]"
          >
            {t(m.labelKey)}
          </Button>
        ))}
        {onResetOrbit ? (
          <Button
            variant="ghost"
            size="sm"
            data-testid="scene3d-reset-orbit"
            onClick={onResetOrbit}
            className="h-6 px-1.5 text-[11px]"
          >
            {t('scene3d.cameraNav.reset')}
          </Button>
        ) : null}
      </div>
    </div>
  )
}
