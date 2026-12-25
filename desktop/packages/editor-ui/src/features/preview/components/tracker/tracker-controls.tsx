import { memo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronDown, ChevronRight, RotateCcw, SlidersHorizontal } from 'lucide-react'
import { DraftNumberField } from '@/shared/ui/property-controls'
import { useTrackerStore } from './tracker-store'
import {
  PLANAR_TRACK_LIMITS,
  POINT_TRACK_LIMITS,
  type TrackerBindTarget,
  type TrackerDirection,
  type TrackerEffectOption,
  type TrackerMode,
} from './tracker-types'

export interface TrackerControlsProps {
  projectSize: { width: number; height: number }
  spatialEffects?: readonly TrackerEffectOption[]
  defaultSettingsOpen?: boolean
  onTrack: (direction: TrackerDirection) => void
  onStep: (deltaFrames: -1 | 1) => void
  onApply: (bindTarget: TrackerBindTarget) => void
  onClose?: () => void
}

const MODES: readonly TrackerMode[] = ['point', 'two-point', 'planar', 'mask']
const BIND_TARGETS_BY_MODE: Record<TrackerMode, readonly TrackerBindTarget[]> = {
  point: ['transform', 'stabilize', 'effect-point'],
  'two-point': ['transform', 'stabilize', 'effect-point'],
  planar: ['corner-pin'],
  mask: ['mask-path'],
}

function NumberField({
  label,
  testId,
  value,
  min,
  max,
  step,
  disabled,
  unit,
  onChange,
}: {
  label: string
  testId: string
  value: number
  min: number
  max: number
  step: number
  disabled: boolean
  unit?: string
  onChange: (value: number) => void
}) {
  return (
    <label className="flex flex-col gap-0.5 text-[11px]">
      <span className="truncate text-muted-foreground">
        {label}
        {unit ? ` (${unit})` : ''}
      </span>
      <DraftNumberField
        data-testid={testId}
        value={value}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        className="h-6 w-full rounded border border-border bg-background px-1.5 text-[11px] tabular-nums text-foreground disabled:opacity-50"
        onCommit={onChange}
      />
    </label>
  )
}

export const TrackerControls = memo(function TrackerControls({
  projectSize,
  spatialEffects = [],
  defaultSettingsOpen = false,
  onTrack,
  onStep,
  onApply,
  onClose,
}: TrackerControlsProps) {
  const { t } = useTranslation()
  const [settingsOpen, setSettingsOpen] = useState(defaultSettingsOpen)

  const isActive = useTrackerStore((s) => s.isActive)
  const mode = useTrackerStore((s) => s.mode)
  const bindTarget = useTrackerStore((s) => s.bindTarget)
  const selectedEffectId = useTrackerStore((s) => s.selectedEffectId)
  const pointSettings = useTrackerStore((s) => s.pointSettings)
  const planarSettings = useTrackerStore((s) => s.planarSettings)
  const showPerspectiveGrid = useTrackerStore((s) => s.showPerspectiveGrid)
  const isTracking = useTrackerStore((s) => s.isTracking)
  const lastConfidence = useTrackerStore((s) => s.lastConfidence)
  const sampleCount = useTrackerStore((s) => s.trackedSamples.length)

  const setMode = useTrackerStore((s) => s.setMode)
  const setBindTarget = useTrackerStore((s) => s.setBindTarget)
  const setSelectedEffectId = useTrackerStore((s) => s.setSelectedEffectId)
  const updatePointSettings = useTrackerStore((s) => s.updatePointSettings)
  const updatePlanarSettings = useTrackerStore((s) => s.updatePlanarSettings)
  const resetSettings = useTrackerStore((s) => s.resetSettings)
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
    'effect-point': 'tracker.bindTargets.effectPoint',
  }

  const isPointMode = mode === 'point' || mode === 'two-point'
  const availableBindTargets = BIND_TARGETS_BY_MODE[mode]
  const effectiveBindTarget = availableBindTargets.includes(bindTarget)
    ? bindTarget
    : availableBindTargets[0]!
  const effectiveEffectId =
    spatialEffects.find((fx) => fx.id === selectedEffectId)?.id ?? spatialEffects[0]?.id ?? ''
  const effectPointUnavailable =
    effectiveBindTarget === 'effect-point' && spatialEffects.length === 0
  const applyDisabledReason = effectPointUnavailable
    ? t('tracker.actions.applyDisabledNoEffect')
    : sampleCount === 0
      ? t('tracker.actions.applyDisabledNoSamples')
      : null
  const applyDisabled = isTracking || applyDisabledReason !== null

  const handleClose = () => {
    stopSession()
    onClose?.()
  }

  return (
    <div
      data-testid="tracker-controls-bar"
      className="flex flex-col gap-2 rounded-md border border-border bg-background/95 px-2.5 py-2 text-xs shadow-lg backdrop-blur"
    >
      {/* Mode row */}
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <span className="font-medium text-foreground">{t('tracker.title')}</span>
        <div className="flex items-center gap-0.5" role="group" aria-label={t('tracker.modeLabel')}>
          {MODES.map((m) => (
            <button
              key={m}
              type="button"
              data-testid={`tracker-mode-${m}`}
              aria-pressed={mode === m}
              disabled={isTracking}
              className={`rounded px-1.5 py-0.5 transition-colors ${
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
      </div>

      {/* Transport row */}
      <div className="flex flex-wrap items-center gap-1" role="group" aria-label={t('tracker.transportLabel')}>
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
        {(mode === 'planar' || mode === 'mask') && (
          <button
            type="button"
            data-testid="tracker-toggle-grid"
            aria-pressed={showPerspectiveGrid}
            className={`ml-auto rounded border px-2 py-0.5 ${
              showPerspectiveGrid
                ? 'border-cyan-500/60 text-cyan-300'
                : 'border-border text-muted-foreground'
            }`}
            onClick={() => setShowPerspectiveGrid(!showPerspectiveGrid)}
          >
            {t('tracker.actions.perspectiveGrid')}
          </button>
        )}
      </div>

      {/* Target + contiguous Effect selector */}
      <div className="flex flex-col gap-1.5 border-t border-border/60 pt-1.5">
        <label className="flex items-center gap-2">
          <span className="shrink-0 text-muted-foreground">{t('tracker.bindTargetLabel')}</span>
          <select
            data-testid="tracker-bind-target"
            value={effectiveBindTarget}
            disabled={isTracking}
            className="min-w-0 flex-1 rounded border border-border bg-background px-1.5 py-0.5 text-foreground"
            onChange={(e) => setBindTarget(e.target.value as TrackerBindTarget)}
          >
            {availableBindTargets.map((target) => (
              <option key={target} value={target}>
                {t(targetLabelKey[target])}
              </option>
            ))}
          </select>
        </label>

        {effectiveBindTarget === 'effect-point' && (
          <div className="flex flex-col gap-1">
            <label className="flex items-center gap-2">
              <span className="shrink-0 text-muted-foreground">
                {t('tracker.effectTarget.label')}
              </span>
              <select
                data-testid="tracker-effect-target"
                value={effectiveEffectId}
                disabled={isTracking || spatialEffects.length === 0}
                className="min-w-0 flex-1 rounded border border-border bg-background px-1.5 py-0.5 text-foreground disabled:opacity-50"
                onChange={(e) => setSelectedEffectId(e.target.value || null)}
              >
                {spatialEffects.length === 0 ? (
                  <option value="">{t('tracker.effectTarget.noneOption')}</option>
                ) : (
                  spatialEffects.map((fx) => (
                    <option key={fx.id} value={fx.id}>
                      {fx.label}
                    </option>
                  ))
                )}
              </select>
            </label>
            {spatialEffects.length === 0 && (
              <p
                data-testid="tracker-effect-target-hint"
                className="text-[11px] leading-snug text-muted-foreground"
              >
                {t('tracker.effectTarget.emptyHint')}
              </p>
            )}
          </div>
        )}
      </div>

      {/* Settings disclosure contiguous with its panel */}
      <div className="flex flex-col gap-1.5 border-t border-border/60 pt-1.5">
        <button
          type="button"
          data-testid="tracker-settings-toggle"
          aria-expanded={settingsOpen}
          disabled={isTracking}
          className={`inline-flex w-fit items-center gap-1 rounded border px-2 py-0.5 transition-colors disabled:opacity-50 ${
            settingsOpen
              ? 'border-cyan-500/60 bg-cyan-500/10 text-cyan-300'
              : 'border-border text-muted-foreground hover:bg-muted'
          }`}
          onClick={() => setSettingsOpen((prev) => !prev)}
        >
          <SlidersHorizontal className="h-3 w-3" />
          <span>{t('tracker.settings.title')}</span>
          {settingsOpen ? <ChevronDown className="h-3 w-3" /> : <ChevronRight className="h-3 w-3" />}
        </button>

        {settingsOpen && (
          <div
            data-testid="tracker-settings-panel"
            className="flex flex-col gap-2 rounded border border-border/70 bg-muted/20 p-2"
          >
            <div className="flex flex-wrap items-center justify-between gap-1.5">
              <span className="text-[11px] font-medium leading-tight text-foreground">
                {isPointMode
                  ? t('tracker.settings.pointHeading')
                  : t('tracker.settings.planarHeading')}
              </span>
              <button
                type="button"
                data-testid="tracker-settings-reset"
                disabled={isTracking}
                className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded border border-border px-1.5 py-0.5 text-[11px] text-muted-foreground hover:bg-muted disabled:opacity-50"
                onClick={resetSettings}
              >
                <RotateCcw className="h-3 w-3 shrink-0" />
                {t('tracker.settings.resetDefaults')}
              </button>
            </div>

          {isPointMode ? (
            <>
              <div className="grid grid-cols-2 gap-2">
                <NumberField
                  label={t('tracker.settings.patternRadius')}
                  testId="tracker-setting-pattern-radius"
                  value={pointSettings.patternRadius}
                  min={POINT_TRACK_LIMITS.patternRadius.min}
                  max={POINT_TRACK_LIMITS.patternRadius.max}
                  step={POINT_TRACK_LIMITS.patternRadius.step}
                  unit="px"
                  disabled={isTracking}
                  onChange={(patternRadius) => updatePointSettings({ patternRadius })}
                />
                <NumberField
                  label={t('tracker.settings.searchRadius')}
                  testId="tracker-setting-search-radius"
                  value={pointSettings.searchRadius}
                  min={POINT_TRACK_LIMITS.searchRadius.min}
                  max={POINT_TRACK_LIMITS.searchRadius.max}
                  step={POINT_TRACK_LIMITS.searchRadius.step}
                  unit="px"
                  disabled={isTracking}
                  onChange={(searchRadius) => updatePointSettings({ searchRadius })}
                />
                <NumberField
                  label={t('tracker.settings.pyramidLevels')}
                  testId="tracker-setting-pyramid-levels"
                  value={pointSettings.pyramidLevels}
                  min={POINT_TRACK_LIMITS.pyramidLevels.min}
                  max={POINT_TRACK_LIMITS.pyramidLevels.max}
                  step={POINT_TRACK_LIMITS.pyramidLevels.step}
                  disabled={isTracking}
                  onChange={(pyramidLevels) => updatePointSettings({ pyramidLevels })}
                />
                <NumberField
                  label={t('tracker.settings.maxIterations')}
                  testId="tracker-setting-max-iterations"
                  value={pointSettings.maxIterations}
                  min={POINT_TRACK_LIMITS.maxIterations.min}
                  max={POINT_TRACK_LIMITS.maxIterations.max}
                  step={POINT_TRACK_LIMITS.maxIterations.step}
                  disabled={isTracking}
                  onChange={(maxIterations) => updatePointSettings({ maxIterations })}
                />
                <NumberField
                  label={t('tracker.settings.minConfidence')}
                  testId="tracker-setting-min-confidence"
                  value={pointSettings.minConfidence}
                  min={POINT_TRACK_LIMITS.minConfidence.min}
                  max={POINT_TRACK_LIMITS.minConfidence.max}
                  step={POINT_TRACK_LIMITS.minConfidence.step}
                  disabled={isTracking}
                  onChange={(minConfidence) => updatePointSettings({ minConfidence })}
                />
                <NumberField
                  label={t('tracker.settings.forwardBackwardThreshold')}
                  testId="tracker-setting-fb-threshold"
                  value={pointSettings.forwardBackwardThreshold}
                  min={POINT_TRACK_LIMITS.forwardBackwardThreshold.min}
                  max={POINT_TRACK_LIMITS.forwardBackwardThreshold.max}
                  step={POINT_TRACK_LIMITS.forwardBackwardThreshold.step}
                  unit="px"
                  disabled={isTracking}
                  onChange={(forwardBackwardThreshold) =>
                    updatePointSettings({ forwardBackwardThreshold })
                  }
                />
              </div>
              <label className="flex items-center gap-2 text-[11px] text-foreground">
                <input
                  type="checkbox"
                  data-testid="tracker-setting-update-template"
                  checked={pointSettings.updateTemplate}
                  disabled={isTracking}
                  className="h-3.5 w-3.5 rounded border-border accent-cyan-500"
                  onChange={(e) => updatePointSettings({ updateTemplate: e.target.checked })}
                />
                <span>{t('tracker.settings.updateTemplate')}</span>
              </label>
            </>
          ) : (
            <div className="grid grid-cols-2 gap-2">
              <NumberField
                label={t('tracker.settings.pyramidLevels')}
                testId="tracker-setting-pyramid-levels"
                value={planarSettings.pyramidLevels}
                min={PLANAR_TRACK_LIMITS.pyramidLevels.min}
                max={PLANAR_TRACK_LIMITS.pyramidLevels.max}
                step={PLANAR_TRACK_LIMITS.pyramidLevels.step}
                disabled={isTracking}
                onChange={(pyramidLevels) => updatePlanarSettings({ pyramidLevels })}
              />
              <NumberField
                label={t('tracker.settings.gridCols')}
                testId="tracker-setting-grid-cols"
                value={planarSettings.gridCols}
                min={PLANAR_TRACK_LIMITS.gridCols.min}
                max={PLANAR_TRACK_LIMITS.gridCols.max}
                step={PLANAR_TRACK_LIMITS.gridCols.step}
                disabled={isTracking}
                onChange={(gridCols) => updatePlanarSettings({ gridCols })}
              />
              <NumberField
                label={t('tracker.settings.gridRows')}
                testId="tracker-setting-grid-rows"
                value={planarSettings.gridRows}
                min={PLANAR_TRACK_LIMITS.gridRows.min}
                max={PLANAR_TRACK_LIMITS.gridRows.max}
                step={PLANAR_TRACK_LIMITS.gridRows.step}
                disabled={isTracking}
                onChange={(gridRows) => updatePlanarSettings({ gridRows })}
              />
              <NumberField
                label={t('tracker.settings.maxIcIterations')}
                testId="tracker-setting-max-ic-iterations"
                value={planarSettings.maxIcIterations}
                min={PLANAR_TRACK_LIMITS.maxIcIterations.min}
                max={PLANAR_TRACK_LIMITS.maxIcIterations.max}
                step={PLANAR_TRACK_LIMITS.maxIcIterations.step}
                disabled={isTracking}
                onChange={(maxIcIterations) => updatePlanarSettings({ maxIcIterations })}
              />
              <NumberField
                label={t('tracker.settings.ransacIterations')}
                testId="tracker-setting-ransac-iterations"
                value={planarSettings.ransacIterations}
                min={PLANAR_TRACK_LIMITS.ransacIterations.min}
                max={PLANAR_TRACK_LIMITS.ransacIterations.max}
                step={PLANAR_TRACK_LIMITS.ransacIterations.step}
                disabled={isTracking}
                onChange={(ransacIterations) => updatePlanarSettings({ ransacIterations })}
              />
              <NumberField
                label={t('tracker.settings.ransacThresholdPx')}
                testId="tracker-setting-ransac-threshold"
                value={planarSettings.ransacThresholdPx}
                min={PLANAR_TRACK_LIMITS.ransacThresholdPx.min}
                max={PLANAR_TRACK_LIMITS.ransacThresholdPx.max}
                step={PLANAR_TRACK_LIMITS.ransacThresholdPx.step}
                unit="px"
                disabled={isTracking}
                onChange={(ransacThresholdPx) => updatePlanarSettings({ ransacThresholdPx })}
              />
              <NumberField
                label={t('tracker.settings.minConfidence')}
                testId="tracker-setting-min-confidence"
                value={planarSettings.minConfidence}
                min={PLANAR_TRACK_LIMITS.minConfidence.min}
                max={PLANAR_TRACK_LIMITS.minConfidence.max}
                step={PLANAR_TRACK_LIMITS.minConfidence.step}
                disabled={isTracking}
                onChange={(minConfidence) => updatePlanarSettings({ minConfidence })}
              />
            </div>
          )}
          </div>
        )}
      </div>

      {/* Bottom action bar */}
      <div className="flex flex-wrap items-center gap-1.5 border-t border-border/60 pt-1.5">
        <span
          data-testid="tracker-apply-wrapper"
          title={applyDisabledReason ?? undefined}
          data-tooltip={applyDisabledReason ?? undefined}
          className={applyDisabled ? 'inline-flex cursor-not-allowed' : 'inline-flex'}
        >
          <button
            type="button"
            data-testid="tracker-apply"
            disabled={applyDisabled}
            className="rounded bg-cyan-600 px-2.5 py-0.5 font-medium text-white hover:bg-cyan-500 disabled:pointer-events-none disabled:opacity-50"
            onClick={() => onApply(effectiveBindTarget)}
          >
            {t('tracker.actions.apply')}
          </button>
        </span>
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
        {lastConfidence !== null && (
          <span data-testid="tracker-confidence" className="ml-auto text-muted-foreground">
            {t('tracker.status.confidence', { percent: Math.round(lastConfidence * 100) })}
          </span>
        )}
      </div>
    </div>
  )
})
