import { memo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  MAX_MULTICAM_ANGLES,
  buildCreateMulticamCommand,
  type CreateMulticamSequenceCommand,
  type MulticamAngle,
  type MulticamAudioMode,
  type MulticamSyncMethod,
  type MulticamSyncResult,
} from '../types'

export interface MulticamSyncDialogProps {
  open: boolean
  sequenceId: string
  itemId: string
  trackId: string
  from: number
  durationInFrames: number
  initialName?: string
  angles: MulticamAngle[]
  syncMethod: MulticamSyncMethod
  syncResult: MulticamSyncResult | null
  isSyncing?: boolean
  syncError?: string | null
  onSyncMethodChange: (method: MulticamSyncMethod) => void
  onRunSync: (method: MulticamSyncMethod) => void | Promise<void>
  onCreate: (command: CreateMulticamSequenceCommand) => void
  onClose: () => void
}

function formatOffsetLabel(offsetFrames: number): string {
  if (offsetFrames === 0) return '0f'
  return offsetFrames > 0 ? `+${offsetFrames}f` : `${offsetFrames}f`
}

export const MulticamSyncDialog = memo(function MulticamSyncDialog({
  open,
  sequenceId,
  itemId,
  trackId,
  from,
  durationInFrames,
  initialName,
  angles,
  syncMethod,
  syncResult,
  isSyncing = false,
  syncError = null,
  onSyncMethodChange,
  onRunSync,
  onCreate,
  onClose,
}: MulticamSyncDialogProps) {
  const { t } = useTranslation()
  const [name, setName] = useState(initialName ?? t('multicam.syncDialog.defaultName'))
  const [audioMode, setAudioMode] = useState<MulticamAudioMode>({ mode: 'followVideo' })

  if (!open) return null

  const cappedAngles = angles.slice(0, MAX_MULTICAM_ANGLES)
  const resolvedAngles: MulticamAngle[] = cappedAngles.map((angle, idx) => {
    const match = syncResult?.offsets.find((o) => o.angleIndex === idx)
    return {
      ...angle,
      angleIndex: idx,
      syncOffsetFrames: match ? match.offsetFrames : angle.syncOffsetFrames,
      confidence: match ? match.confidence : angle.confidence,
    }
  })

  const canCreate = resolvedAngles.length >= 2 && !isSyncing

  const handleCreate = () => {
    if (!canCreate) return
    onCreate(
      buildCreateMulticamCommand({
        sequenceId,
        itemId,
        trackId,
        name: name.trim() || t('multicam.syncDialog.defaultName'),
        from,
        durationInFrames,
        angles: resolvedAngles,
        audioMode,
        syncMethod,
        activeAngle: 0,
      }),
    )
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={t('multicam.syncDialog.title')}
      data-testid="multicam-sync-dialog"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm"
    >
      <div className="w-full max-w-xl rounded-lg border border-border bg-background p-4 text-xs shadow-2xl">
        <div className="flex items-center justify-between border-b border-border pb-3">
          <div>
            <h2 className="text-sm font-semibold text-foreground">
              {t('multicam.syncDialog.title')}
            </h2>
            <p className="mt-0.5 text-muted-foreground">
              {t('multicam.syncDialog.subtitle')}
            </p>
          </div>
          <button
            type="button"
            data-testid="multicam-sync-close"
            onClick={onClose}
            className="rounded border border-border px-2 py-1 text-muted-foreground hover:bg-muted"
          >
            {t('multicam.actions.cancel')}
          </button>
        </div>

        <div className="mt-3 space-y-3">
          <div>
            <label
              htmlFor="multicam-seq-name"
              className="mb-1 block font-medium text-foreground"
            >
              {t('multicam.syncDialog.sequenceName')}
            </label>
            <input
              id="multicam-seq-name"
              data-testid="multicam-sequence-name"
              type="text"
              value={name}
              onChange={(e) => setName(e.target.value)}
              className="w-full rounded border border-border bg-muted/40 px-2.5 py-1.5 text-foreground focus:outline-none focus:ring-1 focus:ring-primary"
            />
          </div>

          <div>
            <span className="mb-1 block font-medium text-foreground">
              {t('multicam.syncDialog.methodLabel')}
            </span>
            <div className="grid grid-cols-2 gap-2" role="radiogroup">
              <button
                type="button"
                role="radio"
                aria-checked={syncMethod === 'audio'}
                data-testid="multicam-sync-method-audio"
                disabled={isSyncing}
                onClick={() => onSyncMethodChange('audio')}
                className={`rounded border px-3 py-2 text-left transition-colors ${
                  syncMethod === 'audio'
                    ? 'border-cyan-500 bg-cyan-500/15 text-foreground'
                    : 'border-border text-muted-foreground hover:bg-muted'
                }`}
              >
                <div className="font-medium">{t('multicam.syncMethod.audio')}</div>
                <div className="mt-0.5 text-[11px] opacity-80">
                  {t('multicam.syncMethod.audioDescription')}
                </div>
              </button>
              <button
                type="button"
                role="radio"
                aria-checked={syncMethod === 'timecode'}
                data-testid="multicam-sync-method-timecode"
                disabled={isSyncing}
                onClick={() => onSyncMethodChange('timecode')}
                className={`rounded border px-3 py-2 text-left transition-colors ${
                  syncMethod === 'timecode'
                    ? 'border-cyan-500 bg-cyan-500/15 text-foreground'
                    : 'border-border text-muted-foreground hover:bg-muted'
                }`}
              >
                <div className="font-medium">{t('multicam.syncMethod.timecode')}</div>
                <div className="mt-0.5 text-[11px] opacity-80">
                  {t('multicam.syncMethod.timecodeDescription')}
                </div>
              </button>
            </div>
          </div>

          <div>
            <span className="mb-1 block font-medium text-foreground">
              {t('multicam.audioMode.label')}
            </span>
            <div className="flex items-center gap-2">
              <button
                type="button"
                data-testid="multicam-dialog-audio-follow"
                aria-pressed={audioMode.mode === 'followVideo'}
                onClick={() => setAudioMode({ mode: 'followVideo' })}
                className={`rounded border px-2.5 py-1 ${
                  audioMode.mode === 'followVideo'
                    ? 'border-primary bg-primary/15 text-foreground'
                    : 'border-border text-muted-foreground hover:bg-muted'
                }`}
              >
                {t('multicam.audioMode.followVideo')}
              </button>
              <button
                type="button"
                data-testid="multicam-dialog-audio-locked"
                aria-pressed={audioMode.mode === 'lockedAngle'}
                onClick={() => setAudioMode({ mode: 'lockedAngle', angleIndex: 0 })}
                className={`rounded border px-2.5 py-1 ${
                  audioMode.mode === 'lockedAngle'
                    ? 'border-primary bg-primary/15 text-foreground'
                    : 'border-border text-muted-foreground hover:bg-muted'
                }`}
              >
                {t('multicam.audioMode.lockedMaster')}
              </button>
            </div>
          </div>

          <div>
            <div className="mb-1 flex items-center justify-between">
              <span className="font-medium text-foreground">
                {t('multicam.syncDialog.anglesHeading', { count: resolvedAngles.length })}
              </span>
              {syncResult && (
                <span
                  data-testid="multicam-sync-elapsed"
                  className="text-[11px] text-emerald-400"
                >
                  {t('multicam.syncDialog.syncedInMs', {
                    ms: Math.round(syncResult.elapsedMs),
                  })}
                </span>
              )}
            </div>
            <div
              data-testid="multicam-angle-preview-list"
              className="max-h-48 divide-y divide-border overflow-y-auto rounded border border-border"
            >
              {resolvedAngles.map((angle, idx) => {
                const confidencePct =
                  typeof angle.confidence === 'number'
                    ? Math.round(angle.confidence * 100)
                    : null
                return (
                  <div
                    key={`${angle.mediaId}-${idx}`}
                    data-testid={`multicam-angle-row-${idx}`}
                    className="flex items-center justify-between gap-2 px-2.5 py-1.5"
                  >
                    <div className="flex items-center gap-2">
                      <span className="inline-flex h-5 w-5 items-center justify-center rounded bg-muted font-mono font-semibold text-foreground">
                        {idx + 1}
                      </span>
                      <div>
                        <div className="font-medium text-foreground">{angle.label}</div>
                        <div className="text-[11px] text-muted-foreground">
                          {angle.timecode ?? angle.mediaId}
                        </div>
                      </div>
                    </div>
                    <div className="flex items-center gap-3 font-mono">
                      <span
                        data-testid={`multicam-angle-offset-${idx}`}
                        className="text-foreground"
                      >
                        {formatOffsetLabel(angle.syncOffsetFrames)}
                      </span>
                      {confidencePct !== null && (
                        <span
                          data-testid={`multicam-angle-confidence-${idx}`}
                          className={
                            confidencePct >= 75 ? 'text-emerald-400' : 'text-amber-400'
                          }
                        >
                          {t('multicam.syncDialog.confidence', { percent: confidencePct })}
                        </span>
                      )}
                    </div>
                  </div>
                )
              })}
            </div>
          </div>

          {syncError && (
            <div
              role="alert"
              data-testid="multicam-sync-error"
              className="rounded border border-red-500/40 bg-red-500/10 px-2.5 py-1.5 text-red-300"
            >
              {syncError}
            </div>
          )}
        </div>

        <div className="mt-4 flex items-center justify-between border-t border-border pt-3">
          <button
            type="button"
            data-testid="multicam-run-sync"
            disabled={isSyncing || resolvedAngles.length < 2}
            onClick={() => void onRunSync(syncMethod)}
            className="rounded border border-cyan-500/60 bg-cyan-500/15 px-3 py-1.5 font-medium text-cyan-200 hover:bg-cyan-500/25 disabled:opacity-50"
          >
            {isSyncing ? t('multicam.actions.syncing') : t('multicam.actions.analyzeSync')}
          </button>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="rounded border border-border px-3 py-1.5 text-muted-foreground hover:bg-muted"
            >
              {t('multicam.actions.cancel')}
            </button>
            <button
              type="button"
              data-testid="multicam-create-sequence"
              disabled={!canCreate}
              onClick={handleCreate}
              className="rounded bg-primary px-3 py-1.5 font-medium text-primary-foreground hover:opacity-90 disabled:opacity-50"
            >
              {t('multicam.actions.createMulticam')}
            </button>
          </div>
        </div>
      </div>
    </div>
  )
})
