import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Camera,
  Focus,
  Frame,
  Hand,
  LocateFixed,
  Maximize2,
  MoreHorizontal,
  Move,
  Orbit,
  Rotate3d,
  RotateCw,
  ScanSearch,
  ZoomIn,
  type LucideIcon,
} from 'lucide-react'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Button } from '@/components/ui/button'
import {
  CAMERA_VIEW_PRESETS,
  isFlatView,
  type CameraViewPreset,
  type GizmoMode3D,
  type ViewTool,
} from './math3d'

/** What the bar can do with the camera one looks through. */
export type SteeredCamera = 'ready' | 'none' | 'locked'

/** Moves that take the selected layer as their aim. */
export type LayerMove = 'aim' | 'frame' | 'focus'

export interface CameraViewSwitcherProps {
  viewPreset: CameraViewPreset
  gizmoMode: GizmoMode3D
  viewTool: ViewTool | null
  /** What the handles are on. */
  selected: 'layer' | 'camera' | 'light' | null
  layerLocked?: boolean
  pictureHeight?: number
  camera: SteeredCamera
  onViewPresetChange: (preset: CameraViewPreset) => void
  onGizmoModeChange: (mode: GizmoMode3D) => void
  onViewToolToggle: (tool: ViewTool) => void
  onFit: () => void
  onLayerMove: (move: LayerMove) => void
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

const VIEW_TOOLS: readonly {
  id: ViewTool
  labelKey: string
  /** What does the same in an inspection view without the tool. */
  shortcutKey: string | null
  Icon: LucideIcon
}[] = [
  {
    id: 'look',
    labelKey: 'scene3d.cameraNav.look',
    shortcutKey: null,
    Icon: Camera,
  },
  {
    id: 'orbit',
    labelKey: 'scene3d.cameraNav.orbit',
    shortcutKey: 'scene3d.viewport.orbitShortcut',
    Icon: Orbit,
  },
  {
    id: 'pan',
    labelKey: 'scene3d.cameraNav.pan',
    shortcutKey: 'scene3d.viewport.panShortcut',
    Icon: Hand,
  },
  {
    id: 'dolly',
    labelKey: 'scene3d.cameraNav.dolly',
    shortcutKey: 'scene3d.viewport.dollyShortcut',
    Icon: ZoomIn,
  },
  {
    id: 'roll',
    labelKey: 'scene3d.cameraNav.roll',
    shortcutKey: null,
    Icon: RotateCw,
  },
]

const LAYER_MOVES: readonly {
  id: LayerMove
  labelKey: string
  testId: string
  Icon: LucideIcon
}[] = [
  { id: 'aim', labelKey: 'scene3d.viewport.aim', testId: 'scene3d-aim', Icon: LocateFixed },
  { id: 'frame', labelKey: 'scene3d.viewport.frame', testId: 'scene3d-frame', Icon: Frame },
  { id: 'focus', labelKey: 'scene3d.viewport.focus', testId: 'scene3d-focus-layer', Icon: Focus },
]

interface BarButtonProps {
  testId: string
  label: string
  Icon: LucideIcon
  pressed?: boolean
  shortcut?: string | null
  /** Why it does nothing now. The button stays reachable, so that it can say so. */
  problem?: string | null
  onClick: () => void
}

function BarButton({
  testId,
  label,
  Icon,
  pressed,
  shortcut,
  problem,
  onClick,
}: BarButtonProps) {
  const name = problem ? `${label}: ${problem}` : label
  const hint = shortcut && !problem ? `${label} (${shortcut})` : name
  return (
    <Button
      variant={pressed ? 'secondary' : 'ghost'}
      size="icon"
      data-testid={testId}
      aria-pressed={pressed}
      aria-disabled={problem ? true : undefined}
      aria-label={name}
      title={hint}
      data-tooltip={hint}
      onClick={() => {
        if (!problem) onClick()
      }}
      className={`h-6 w-6 shrink-0 ${problem ? 'cursor-not-allowed opacity-40' : ''}`}
    >
      <Icon className="h-3.5 w-3.5" />
    </Button>
  )
}

const Divider = () => <span className="h-3.5 w-px shrink-0 bg-border/60" aria-hidden="true" />

export function CameraViewSwitcher({
  viewPreset,
  gizmoMode,
  viewTool,
  selected,
  layerLocked,
  pictureHeight,
  camera,
  onViewPresetChange,
  onGizmoModeChange,
  onViewToolToggle,
  onFit,
  onLayerMove,
}: CameraViewSwitcherProps) {
  const { t } = useTranslation()
  const bar = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(Infinity)
  const [open, setOpen] = useState(false)
  useLayoutEffect(() => {
    const monitor = bar.current?.closest('[role="region"]')
    if (!monitor) return
    const observer = new ResizeObserver(([entry]) => {
      if (entry) setWidth(entry.contentRect.width)
    })
    observer.observe(monitor)
    return () => observer.disconnect()
  }, [])
  const isCameraView = viewPreset === 'activeCamera'
  const hasHandles = !!selected && !layerLocked
  // Give directions after an explicit choice, without covering an idle preview.
  const [explainHandles, setExplainHandles] = useState(false)
  useEffect(() => {
    if (!explainHandles) return
    const hide = () => setExplainHandles(false)
    window.addEventListener('pointerdown', hide, true)
    window.addEventListener('keydown', hide, true)
    return () => {
      window.removeEventListener('pointerdown', hide, true)
      window.removeEventListener('keydown', hide, true)
    }
  }, [explainHandles])

  const gizmoProblem = (mode: GizmoMode3D): string | null => {
    if (selected === 'camera' && mode === 'scale') return t('scene3d.viewport.cameraHasNoSize')
    if (selected === 'light' && mode !== 'translate') return t('scene3d.viewport.lightOnlyMoves')
    return null
  }
  // Cameras and lights that cannot be turned or scaled have the arrows.
  const shownMode = gizmoProblem(gizmoMode) ? 'translate' : gizmoMode
  const toolProblem = (tool: ViewTool): string | null => {
    if (isCameraView && camera !== 'ready') {
      return t(
        camera === 'locked' ? 'scene3d.viewport.cameraLocked' : 'scene3d.viewport.noCamera',
      )
    }
    if (tool === 'roll' && !isCameraView) return t('scene3d.viewport.rollCameraOnly')
    return tool === 'orbit' && isFlatView(viewPreset) ? t('scene3d.viewport.flatView') : null
  }

  const hasMoves = isCameraView && camera === 'ready' && selected === 'layer'
  const compact = width < (hasMoves ? 482 : hasHandles ? 396 : 300)
  const hint = viewTool ?? (hasHandles && explainHandles ? shownMode : null)
  const tools = (
    <>
      <div className="flex shrink-0 items-center gap-0.5">
        {VIEW_TOOLS.map(({ id, labelKey, shortcutKey, Icon }) => {
          if (id === 'look' && !isCameraView) return null
          const problem = toolProblem(id)
          return (
            <BarButton
              key={id}
              testId={`scene3d-nav-${id}`}
              label={t(labelKey)}
              Icon={Icon}
              pressed={viewTool === id && !problem}
              shortcut={isCameraView || !shortcutKey ? null : t(shortcutKey)}
              problem={problem}
              onClick={() => {
                setOpen(false)
                onViewToolToggle(id)
              }}
            />
          )
        })}
        {!isCameraView && (
          <BarButton
            testId="scene3d-fit"
            label={t('scene3d.viewport.fit')}
            Icon={ScanSearch}
            onClick={() => {
              setOpen(false)
              onFit()
            }}
          />
        )}
      </div>

      {hasMoves && (
        <>
          <Divider />
          <div className="flex shrink-0 items-center gap-0.5">
            {LAYER_MOVES.map(({ id, labelKey, testId, Icon }) => (
              <BarButton
                key={id}
                testId={testId}
                label={t(labelKey)}
                Icon={Icon}
                onClick={() => {
                  setOpen(false)
                  onLayerMove(id)
                }}
              />
            ))}
          </div>
        </>
      )}
    </>
  )

  return (
    <div
      ref={bar}
      data-testid="camera-view-switcher"
      style={compact ? { maxWidth: Math.max(160, width - 12) } : undefined}
      className="flex w-max flex-nowrap items-center gap-1 rounded-md border border-border/60 bg-background/80 px-1.5 py-0.5 text-xs shadow-md backdrop-blur-md"
    >
      {hasHandles && (
        <>
          <div className="flex shrink-0 items-center gap-0.5">
            {GIZMO_MODES.map(({ id, labelKey, Icon }) => (
              <BarButton
                key={id}
                testId={`scene3d-gizmo-${id}`}
                label={t(labelKey)}
                Icon={Icon}
                pressed={shownMode === id && !viewTool}
                problem={gizmoProblem(id)}
                onClick={() => {
                  onGizmoModeChange(id)
                  setExplainHandles(true)
                }}
              />
            ))}
          </div>

          <Divider />
        </>
      )}

      {compact ? (
        <Popover open={open} onOpenChange={setOpen}>
          <PopoverTrigger asChild>
            <Button
              variant={viewTool ? 'secondary' : 'ghost'}
              size="icon"
              className="h-6 w-6 shrink-0"
              data-testid="scene3d-more"
              aria-label={t('editorSizing.cameraTools')}
              data-tooltip={open ? undefined : t('editorSizing.cameraTools')}
            >
              <MoreHorizontal className="h-3.5 w-3.5" />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            data-scene3d-bar=""
            aria-label={t('editorSizing.cameraTools')}
            className="flex items-center gap-1 p-1 data-[state=closed]:animate-none"
            side="top"
            collisionPadding={8}
          >
            {tools}
          </PopoverContent>
        </Popover>
      ) : tools}

      <Divider />

      <label className="sr-only" htmlFor="scene3d-view-select">
        {t('scene3d.views.label')}
      </label>
      <select
        id="scene3d-view-select"
        data-testid="scene3d-view-select"
        value={viewPreset}
        onChange={(e) => onViewPresetChange(e.target.value as CameraViewPreset)}
        title={t('scene3d.views.label')}
        className="h-6 min-w-0 max-w-[144px] rounded border border-border/60 bg-background/90 px-1.5 text-[11px] text-foreground focus:outline-none focus:ring-1 focus:ring-ring"
      >
        {CAMERA_VIEW_PRESETS.map((preset) => (
          <option key={preset} value={preset}>
            {t(VIEW_LABEL_KEYS[preset])}
          </option>
        ))}
      </select>

      {hint && (
        <div
          role="status"
          data-testid="scene3d-drag-hint"
          className="pointer-events-none absolute top-full left-1/2 mt-1 flex w-max -translate-x-1/2 items-center gap-2 rounded-md bg-black/85 px-2 py-1 text-center text-[11px] leading-tight text-white shadow-sm"
          style={{
            maxWidth: Number.isFinite(width) ? width - 12 : undefined,
            // On a shallow monitor leave the space immediately below the bar for the handles.
            ...(pictureHeight && pictureHeight < 300
              ? { top: pictureHeight - 16, transform: 'translateY(-100%)' }
              : {}),
          }}
        >
          <span>{t(`scene3d.drag.${hint}`)}</span>
          {viewTool && <kbd className="rounded border border-white/40 px-1 text-[10px]">Esc</kbd>}
        </div>
      )}
    </div>
  )
}
