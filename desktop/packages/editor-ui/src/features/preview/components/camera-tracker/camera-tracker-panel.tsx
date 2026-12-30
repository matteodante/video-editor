import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { NumberInput } from '@/shared/ui/property-controls/number-input'
import { useCameraTrackerStore } from './camera-tracker-store'
import type {
  CameraFocalMode,
  CameraTrackerContextAction,
  TrackPointColorMode,
} from './camera-tracker-types'

export interface CameraTrackerPanelProps {
  onTrackCamera: () => void
  onCancelSolve?: () => void
  onAction?: (action: CameraTrackerContextAction, selectedPointIds: number[]) => void
  onClose?: () => void
}

function rmsBadgeStyle(rmsPx: number): string {
  if (rmsPx < 1.0) return 'border-emerald-500/50 bg-emerald-500/15 text-emerald-300'
  if (rmsPx < 2.0) return 'border-amber-500/50 bg-amber-500/15 text-amber-300'
  return 'border-red-500/50 bg-red-500/15 text-red-300'
}

export const CameraTrackerPanel = memo(function CameraTrackerPanel({
  onTrackCamera,
  onCancelSolve,
  onAction,
  onClose,
}: CameraTrackerPanelProps) {
  const { t } = useTranslation()
  const isActive = useCameraTrackerStore((s) => s.isActive)
  const isSolving = useCameraTrackerStore((s) => s.isSolving)
  const progress = useCameraTrackerStore((s) => s.progress)
  const solve = useCameraTrackerStore((s) => s.solve)
  const focalMode = useCameraTrackerStore((s) => s.focalMode)
  const fixedFocalMm = useCameraTrackerStore((s) => s.fixedFocalMm)
  const pointSize = useCameraTrackerStore((s) => s.pointSize)
  const colorMode = useCameraTrackerStore((s) => s.colorMode)
  const selectedPointIds = useCameraTrackerStore((s) => s.selectedPointIds)
  const error = useCameraTrackerStore((s) => s.error)

  const setFocalMode = useCameraTrackerStore((s) => s.setFocalMode)
  const setFixedFocalMm = useCameraTrackerStore((s) => s.setFixedFocalMm)
  const setPointSize = useCameraTrackerStore((s) => s.setPointSize)
  const setColorMode = useCameraTrackerStore((s) => s.setColorMode)
  const clearSolve = useCameraTrackerStore((s) => s.clearSolve)
  const stopSession = useCameraTrackerStore((s) => s.stopSession)

  if (!isActive) return null

  const pct = Math.round((progress?.progress ?? 0) * 100)
  const stageKey = progress?.stage ? `cameraTracker.stages.${progress.stage}` : 'cameraTracker.stages.initializing'

  const handleClose = () => {
    stopSession()
    onClose?.()
  }

  return (
    <div
      data-testid="camera-tracker-panel"
      className="flex flex-col gap-2 rounded-md border border-border bg-background/95 p-3 text-xs shadow-lg backdrop-blur"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="font-medium text-foreground">{t('cameraTracker.title')}</span>

        <div className="flex items-center gap-1.5">
          {solve && (
            <span
              data-testid="camera-tracker-rms-badge"
              className={`rounded border px-2 py-0.5 font-mono text-[11px] ${rmsBadgeStyle(
                solve.rmsReprojectionErrorPx,
              )}`}
            >
              {t('cameraTracker.status.rmsBadge', {
                rms: solve.rmsReprojectionErrorPx.toFixed(2),
              })}
            </span>
          )}
          <button
            type="button"
            data-testid="camera-tracker-track-btn"
            disabled={isSolving}
            className="rounded bg-cyan-600 px-2.5 py-1 font-medium text-white hover:bg-cyan-500 disabled:opacity-50"
            onClick={onTrackCamera}
          >
            {t('cameraTracker.actions.trackCamera')}
          </button>
          {solve && !isSolving && (
            <button
              type="button"
              data-testid="camera-tracker-reset-btn"
              className="rounded border border-border px-2 py-1 text-muted-foreground hover:bg-muted"
              onClick={clearSolve}
            >
              {t('cameraTracker.actions.reset')}
            </button>
          )}
          <button
            type="button"
            data-testid="camera-tracker-close-btn"
            className="rounded border border-border px-2 py-1 text-muted-foreground hover:bg-muted"
            onClick={handleClose}
          >
            {t('cameraTracker.actions.close')}
          </button>
        </div>
      </div>

      {isSolving && (
        <div
          data-testid="camera-tracker-progress"
          className="flex flex-col gap-1.5 rounded border border-border/70 bg-muted/40 p-2"
        >
          <div className="flex items-center justify-between gap-2">
            <span data-testid="camera-tracker-stage-label" className="text-foreground">
              {t(stageKey)}
            </span>
            <div className="flex items-center gap-2">
              <span className="font-mono tabular-nums text-muted-foreground">{pct}%</span>
              {onCancelSolve && (
                <button
                  type="button"
                  data-testid="camera-tracker-cancel-btn"
                  className="rounded border border-border px-2 py-0.5 text-muted-foreground hover:bg-muted"
                  onClick={onCancelSolve}
                >
                  {t('cameraTracker.actions.cancel')}
                </button>
              )}
            </div>
          </div>
          <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
            <div
              className="h-full bg-primary transition-[transform,opacity]"
              style={{ width: `${Math.max(2, Math.min(100, pct))}%` }}
            />
          </div>
        </div>
      )}

      {error && (
        <div
          data-testid="camera-tracker-error"
          className="rounded border border-red-500/40 bg-red-500/10 px-2.5 py-1.5 text-red-300"
        >
          {error}
        </div>
      )}

      <div className="flex flex-wrap items-center gap-3 border-t border-border/60 pt-2">
        <label className="flex items-center gap-1.5">
          <span className="text-muted-foreground">{t('cameraTracker.focal.label')}</span>
          <select
            data-testid="camera-tracker-focal-mode"
            value={focalMode}
            disabled={isSolving}
            className="rounded border border-border bg-background px-1.5 py-0.5 text-foreground"
            onChange={(e) => setFocalMode(e.target.value as CameraFocalMode)}
          >
            <option value="auto">{t('cameraTracker.focal.auto')}</option>
            <option value="fixedMm">{t('cameraTracker.focal.fixed')}</option>
          </select>
        </label>

        {focalMode === 'fixedMm' && (
          <label className="flex items-center gap-1">
            <input
              type="number"
              data-testid="camera-tracker-focal-mm"
              min={8}
              max={400}
              step={1}
              value={fixedFocalMm}
              disabled={isSolving}
              className="w-16 rounded border border-border bg-background px-1.5 py-0.5 font-mono text-foreground"
              onChange={(e) => setFixedFocalMm(Number(e.target.value))}
            />
            <span className="text-muted-foreground">mm</span>
          </label>
        )}

        <div className="flex flex-wrap items-center gap-1.5">
          <span className="text-muted-foreground">{t('cameraTracker.display.pointSize')}</span>
          <input
            type="range"
            aria-label={t('cameraTracker.display.pointSize')}
            data-testid="camera-tracker-point-size"
            min={2}
            max={14}
            step={1}
            value={pointSize}
            className="w-20 accent-cyan-500"
            onChange={(e) => setPointSize(Number(e.target.value))}
          />
          <NumberInput
            aria-label={t('cameraTracker.display.pointSize')}
            data-testid="camera-tracker-point-size-value"
            className="h-6 w-11"
            min={2}
            max={14}
            step={1}
            unitWidth={0}
            value={pointSize}
            onLiveChange={setPointSize}
            onChange={(value) => setPointSize(Math.round(value))}
          />
        </div>

        <label className="flex items-center gap-1.5">
          <span className="text-muted-foreground">{t('cameraTracker.display.colorBy')}</span>
          <select
            data-testid="camera-tracker-color-mode"
            value={colorMode}
            className="rounded border border-border bg-background px-1.5 py-0.5 text-foreground"
            onChange={(e) => setColorMode(e.target.value as TrackPointColorMode)}
          >
            <option value="depth">{t('cameraTracker.display.depth')}</option>
            <option value="error">{t('cameraTracker.display.error')}</option>
          </select>
        </label>
      </div>

      {solve && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-2">
          <span data-testid="camera-tracker-summary" className="text-muted-foreground">
            {t('cameraTracker.status.summary', {
              points: solve.points3d.length,
              frames: solve.poses.length,
              focalMm: solve.focalLengthMm.toFixed(1),
            })}
          </span>

          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              data-testid="camera-tracker-btn-ground-plane"
              disabled={selectedPointIds.length < 3}
              className="rounded border border-border px-2 py-0.5 hover:bg-muted disabled:opacity-45"
              onClick={() => onAction?.('setGroundPlane', selectedPointIds)}
            >
              {t('cameraTracker.contextMenu.setGroundPlane')}
            </button>
            <button
              type="button"
              data-testid="camera-tracker-btn-create-null"
              disabled={selectedPointIds.length < 3}
              className="rounded border border-border px-2 py-0.5 hover:bg-muted disabled:opacity-45"
              onClick={() => onAction?.('createNullAndCamera', selectedPointIds)}
            >
              {t('cameraTracker.contextMenu.createNullAndCamera')}
            </button>
            <button
              type="button"
              data-testid="camera-tracker-btn-create-text"
              disabled={selectedPointIds.length < 3}
              className="rounded border border-border px-2 py-0.5 hover:bg-muted disabled:opacity-45"
              onClick={() => onAction?.('createTextAndCamera', selectedPointIds)}
            >
              {t('cameraTracker.contextMenu.createTextAndCamera')}
            </button>
            <button
              type="button"
              data-testid="camera-tracker-btn-shadow-catcher"
              disabled={selectedPointIds.length < 3}
              className="rounded border border-border px-2 py-0.5 hover:bg-muted disabled:opacity-45"
              onClick={() => onAction?.('createShadowCatcher', selectedPointIds)}
            >
              {t('cameraTracker.contextMenu.createShadowCatcher')}
            </button>
          </div>
        </div>
      )}
    </div>
  )
})
