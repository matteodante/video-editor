import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { useTrackerStore } from './tracker-store'
import type { TrackerBindTarget, TrackerDirection, TrackerMode } from './tracker-types'

export interface TrackerControlsProps {
  projectSize: { width: number; height: number }
  onTrack: (direction: TrackerDirection) => void
  onStep: (deltaFrames: -1 | 1) => void
  onApply: (bindTarget: TrackerBindTarget) => void
  onClose?: () => void
}

const MODES: readonly TrackerMode[] = ['point', 'two-point', 'planar', 'mask']
const BIND_TARGETS: readonly TrackerBindTarget[] = [
  'transform',
  'stabilize',
  'corner-pin',
  'mask-path',
]

export const TrackerControls = memo(function TrackerControls({
  projectSize,
  onTrack,
  onStep,
  onApply,
  onClose,
}: TrackerControlsProps) {
  const { t } = useTranslation()
  const isActive = useTrackerStore((s) => s.isActive)
  const mode = useTrackerStore((s) => s.mode)
  const bindTarget = useTrackerStore((s) => s.bindTarget)
  const showPerspectiveGrid = useTrackerStore((s) => s.showPerspectiveGrid)
  const isTracking = useTrackerStore((s) => s.isTracking)
  const lastConfidence = useTrackerStore((s) => s.lastConfidence)
  const sampleCount = useTrackerStore((s) => s.trackedSamples.length)

  const setMode = useTrackerStore((s) => s.setMode)
  const setBindTarget = useTrackerStore((s) => s.setBindTarget)
  const setShowPerspectiveGrid = useTrackerStore((s) => s.setShowPerspectiveGrid)
  const clearSamples = useTrackerStore((s) => s.clearSamples)
  const resetRegions = useTrackerStore((s) => s.resetRegions)
  const stopSession = useTrackerStore((s) => s.stopSession)

  if (!isActive) return null

  const modeLabelKey: Record<TrackerMode, string> = {
    point: 'tracker.modes.point',
    'two-point': 'tracker.modes.twoPoint',
    planar: 'tracker.modes.planar',
    mask: 'tracker.modes.mask',
  }

  const targetLabelKey: Record<TrackerBindTarget, string> = {
    transform: 'tracker.bindTargets.transform',
    stabilize: 'tracker.bindTargets.stabilize',
    'corner-pin': 'tracker.bindTargets.cornerPin',
    'mask-path': 'tracker.bindTargets.maskPath',
  }

  const handleClose = () => {
    stopSession()
    onClose?.()
  }

  return (
    <div
      data-testid="tracker-controls-bar"
      className="flex flex-wrap items-center gap-2 rounded-md border border-border bg-background/95 px-2.5 py-1.5 text-xs shadow-lg backdrop-blur"
    >
      <span className="font-medium text-foreground">{t('tracker.title')}</span>

      <div className="flex items-center gap-1" role="group" aria-label={t('tracker.modeLabel')}>
        {MODES.map((m) => (
          <button
            key={m}
            type="button"
            data-testid={`tracker-mode-${m}`}
            aria-pressed={mode === m}
            disabled={isTracking}
            className={`rounded px-2 py-0.5 transition-colors ${
              mode === m
                ? 'bg-cyan-500/20 text-cyan-300 ring-1 ring-cyan-500/60'
                : 'text-muted-foreground hover:bg-muted'
            }`}
            onClick={() => setMode(m)}
          >
            {t(modeLabelKey[m])}
          </button>
        ))}
      </div>

      <div
        className="flex items-center gap-1 border-l border-border pl-2"
        role="group"
        aria-label={t('tracker.transportLabel')}
      >
        <button
          type="button"
          data-testid="tracker-track-backward"
          disabled={isTracking}
          title={t('tracker.actions.trackBackward')}
          className="rounded border border-border px-2 py-0.5 hover:bg-muted disabled:opacity-50"
          onClick={() => onTrack('backward')}
        >
          {t('tracker.actions.trackBackward')}
        </button>
        <button
          type="button"
          data-testid="tracker-step-backward"
          disabled={isTracking}
          title={t('tracker.actions.stepBackward')}
          className="rounded border border-border px-1.5 py-0.5 hover:bg-muted disabled:opacity-50"
          onClick={() => onStep(-1)}
        >
          {t('tracker.actions.stepBackward')}
        </button>
        <button
          type="button"
          data-testid="tracker-step-forward"
          disabled={isTracking}
          title={t('tracker.actions.stepForward')}
          className="rounded border border-border px-1.5 py-0.5 hover:bg-muted disabled:opacity-50"
          onClick={() => onStep(1)}
        >
          {t('tracker.actions.stepForward')}
        </button>
        <button
          type="button"
          data-testid="tracker-track-forward"
          disabled={isTracking}
          title={t('tracker.actions.trackForward')}
          className="rounded border border-border px-2 py-0.5 hover:bg-muted disabled:opacity-50"
          onClick={() => onTrack('forward')}
        >
          {t('tracker.actions.trackForward')}
        </button>
      </div>

      <label className="flex items-center gap-1.5 border-l border-border pl-2">
        <span className="text-muted-foreground">{t('tracker.bindTargetLabel')}</span>
        <select
          data-testid="tracker-bind-target"
          value={bindTarget}
          disabled={isTracking}
          className="rounded border border-border bg-background px-1.5 py-0.5 text-foreground"
          onChange={(e) => setBindTarget(e.target.value as TrackerBindTarget)}
        >
          {BIND_TARGETS.map((target) => (
            <option key={target} value={target}>
              {t(targetLabelKey[target])}
            </option>
          ))}
        </select>
      </label>

      {(mode === 'planar' || mode === 'mask') && (
        <button
          type="button"
          data-testid="tracker-toggle-grid"
          aria-pressed={showPerspectiveGrid}
          className={`rounded border px-2 py-0.5 ${
            showPerspectiveGrid
              ? 'border-cyan-500/60 text-cyan-300'
              : 'border-border text-muted-foreground'
          }`}
          onClick={() => setShowPerspectiveGrid(!showPerspectiveGrid)}
        >
          {t('tracker.actions.perspectiveGrid')}
        </button>
      )}

      <div className="flex items-center gap-1 border-l border-border pl-2">
        <button
          type="button"
          data-testid="tracker-apply"
          disabled={isTracking || sampleCount === 0}
          className="rounded bg-cyan-600 px-2.5 py-0.5 font-medium text-white hover:bg-cyan-500 disabled:opacity-50"
          onClick={() => onApply(bindTarget)}
        >
          {t('tracker.actions.apply')}
        </button>
        <button
          type="button"
          data-testid="tracker-reset"
          disabled={isTracking}
          className="rounded border border-border px-2 py-0.5 text-muted-foreground hover:bg-muted"
          onClick={() => {
            clearSamples()
            resetRegions(projectSize)
          }}
        >
          {t('tracker.actions.reset')}
        </button>
        <button
          type="button"
          data-testid="tracker-close"
          className="rounded border border-border px-2 py-0.5 text-muted-foreground hover:bg-muted"
          onClick={handleClose}
        >
          {t('tracker.actions.close')}
        </button>
      </div>

      {lastConfidence !== null && (
        <span data-testid="tracker-confidence" className="text-muted-foreground">
          {t('tracker.status.confidence', { percent: Math.round(lastConfidence * 100) })}
        </span>
      )}
    </div>
  )
})
