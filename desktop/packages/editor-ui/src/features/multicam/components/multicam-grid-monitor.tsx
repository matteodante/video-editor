import { memo, useCallback, useEffect, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Layers, Lock, Volume2, X } from 'lucide-react'
import {
  angleIndexFromKeyEvent,
  computeMulticamGridCells,
  resolveActiveAngleAtFrame,
} from '../grid-layout'
import {
  MULTICAM_STREAM_KEY,
  buildFlattenMulticamCommand,
  buildSwitchMulticamAngleCommand,
  type FlattenMulticamCommand,
  type MulticamAudioMode,
  type MulticamGridLayout,
  type MulticamSequence,
  type SwitchMulticamAngleCommand,
} from '../types'

export interface MulticamGridMonitorProps {
  itemId: string
  compositionId?: string
  sequence: MulticamSequence
  layout: MulticamGridLayout
  currentFrame: number
  isPlaying: boolean
  liveCutArmed?: boolean
  videoTrackId?: string
  audioTrackId?: string
  /** Optional viewport surface rendered beneath the interactive multicam cell overlay. */
  children?: ReactNode
  onLayoutChange: (layout: MulticamGridLayout) => void
  onSwitchAngle: (command: SwitchMulticamAngleCommand) => void
  onAudioModeChange?: (command: SwitchMulticamAngleCommand) => void
  onFlatten: (command: FlattenMulticamCommand) => void
  onClose?: () => void
}

function isEditableElement(target: EventTarget | null): boolean {
  if (typeof HTMLElement === 'undefined' || !(target instanceof HTMLElement)) return false
  const tag = target.tagName
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true
  return target.isContentEditable
}

export interface MulticamKeyDownOptions {
  itemId: string
  compositionId?: string
  angleCount: number
  getCurrentFrame: () => number
  onSwitchAngle: (command: SwitchMulticamAngleCommand) => void
}

export function createMulticamKeyDownHandler(
  options: MulticamKeyDownOptions,
): (event: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'metaKey' | 'altKey' | 'target' | 'preventDefault'>) => boolean {
  return (event) => {
    if (isEditableElement(event.target)) return false
    const angleIndex = angleIndexFromKeyEvent(event, options.angleCount)
    if (angleIndex === null) return false
    event.preventDefault()
    options.onSwitchAngle(
      buildSwitchMulticamAngleCommand({
        compositionId: options.compositionId,
        itemId: options.itemId,
        timelineFrame: options.getCurrentFrame(),
        angleIndex,
      }),
    )
    return true
  }
}

export const MulticamGridMonitor = memo(function MulticamGridMonitor({
  itemId,
  compositionId,
  sequence,
  layout,
  currentFrame,
  isPlaying,
  liveCutArmed = true,
  videoTrackId,
  audioTrackId,
  children,
  onLayoutChange,
  onSwitchAngle,
  onAudioModeChange,
  onFlatten,
  onClose,
}: MulticamGridMonitorProps) {
  const { t } = useTranslation()
  const activeAngle = resolveActiveAngleAtFrame(
    sequence.cuts,
    sequence.activeAngle,
    currentFrame,
  )
  const cells = computeMulticamGridCells(layout, activeAngle)

  const dispatchCut = useCallback(
    (angleIndex: number) => {
      if (angleIndex < 0 || angleIndex >= sequence.angles.length) return
      onSwitchAngle(
        buildSwitchMulticamAngleCommand({
          compositionId,
          itemId,
          timelineFrame: currentFrame,
          angleIndex,
        }),
      )
    },
    [compositionId, currentFrame, itemId, onSwitchAngle, sequence.angles.length],
  )

  // Live 1..9 keyboard angle switching (active during playback or whenever armed).
  useEffect(() => {
    if (!liveCutArmed || typeof window === 'undefined') return
    const handleKeyDown = createMulticamKeyDownHandler({
      itemId,
      compositionId,
      angleCount: sequence.angles.length,
      getCurrentFrame: () => currentFrame,
      onSwitchAngle,
    })
    window.addEventListener('keydown', handleKeyDown)
    return () => {
      window.removeEventListener('keydown', handleKeyDown)
    }
  }, [compositionId, currentFrame, itemId, liveCutArmed, onSwitchAngle, sequence.angles.length])

  useEffect(() => {
    if (!onClose || typeof window === 'undefined') return
    const handleEscape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || isEditableElement(event.target)) return
      event.preventDefault()
      onClose()
    }
    window.addEventListener('keydown', handleEscape)
    return () => window.removeEventListener('keydown', handleEscape)
  }, [onClose])

  const handleToggleAudioMode = () => {
    const nextMode: MulticamAudioMode =
      sequence.audioMode.mode === 'followVideo'
        ? { mode: 'lockedAngle', angleIndex: activeAngle }
        : { mode: 'followVideo' }
    const cmd = buildSwitchMulticamAngleCommand({
      compositionId,
      itemId,
      timelineFrame: currentFrame,
      audioMode: nextMode,
    })
    if (onAudioModeChange) {
      onAudioModeChange(cmd)
    } else {
      onSwitchAngle(cmd)
    }
  }

  const handleFlatten = () => {
    onFlatten(
      buildFlattenMulticamCommand({
        compositionId,
        itemId,
        videoTrackId,
        audioTrackId,
      }),
    )
  }

  const isFollowVideo = sequence.audioMode.mode === 'followVideo'
  const lockedAudioAngle =
    sequence.audioMode.mode === 'lockedAngle' ? sequence.audioMode.angleIndex + 1 : 1
  const audioModeTooltip = isFollowVideo
    ? t('multicam.audioMode.followVideo')
    : t('multicam.audioMode.lockedAngle', { angle: lockedAudioAngle })
  const tallyBorderClass = isPlaying
    ? 'border-red-500 ring-2 ring-red-500/80'
    : 'border-amber-400 ring-2 ring-amber-400/80'
  const tallyBadgeClass = isPlaying
    ? 'bg-red-600 text-white'
    : 'bg-amber-500 text-black'

  return (
    <div
      data-testid="multicam-grid-monitor"
      data-stream-key={MULTICAM_STREAM_KEY}
      data-layout={layout}
      data-active-angle={activeAngle}
      className="flex h-full w-full flex-col overflow-hidden rounded-md border border-border bg-black text-xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-background/95 px-2.5 py-1.5">
        <div className="flex items-center gap-2">
          <span className="font-semibold text-foreground">
            {t('multicam.monitor.title')}
          </span>
          <span
            data-testid="multicam-live-tally-pill"
            className={`rounded px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide ${
              isPlaying
                ? 'bg-red-500/20 text-red-400 ring-1 ring-red-500/60'
                : 'bg-amber-500/15 text-amber-300 ring-1 ring-amber-500/40'
            }`}
          >
            {isPlaying
              ? t('multicam.monitor.liveCutting')
              : t('multicam.monitor.standby')}
          </span>
          <span className="text-muted-foreground">
            {t('multicam.monitor.cutCount', { count: sequence.cuts.length })}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <div
            className="flex items-center rounded border border-border p-0.5"
            role="group"
            aria-label={t('multicam.layout.label')}
          >
            <button
              type="button"
              data-testid="multicam-layout-2x2"
              aria-pressed={layout === '2x2'}
              onClick={() => onLayoutChange('2x2')}
              className={`rounded px-2 py-0.5 ${
                layout === '2x2'
                  ? 'bg-primary text-primary-foreground'
                  : 'text-muted-foreground hover:bg-muted'
              }`}
            >
              {t('multicam.layout.grid2x2')}
            </button>
            <button
              type="button"
              data-testid="multicam-layout-3x3"
              aria-pressed={layout === '3x3'}
              onClick={() => onLayoutChange('3x3')}
              className={`rounded px-2 py-0.5 ${
                layout === '3x3'
                  ? 'bg-primary text-primary-foreground'
                  : 'text-muted-foreground hover:bg-muted'
              }`}
            >
              {t('multicam.layout.grid3x3')}
            </button>
          </div>

          <button
            type="button"
            data-testid="multicam-audio-follow-toggle"
            aria-pressed={isFollowVideo}
            aria-label={audioModeTooltip}
            title={audioModeTooltip}
            data-tooltip={audioModeTooltip}
            onClick={handleToggleAudioMode}
            className={`inline-flex h-6 items-center gap-1 rounded border px-1.5 transition-colors ${
              isFollowVideo
                ? 'border-cyan-500/60 bg-cyan-500/15 text-cyan-200'
                : 'border-border text-muted-foreground hover:bg-muted'
            }`}
          >
            {isFollowVideo ? (
              <Volume2 className="h-3.5 w-3.5" />
            ) : (
              <>
                <Lock className="h-3 w-3" />
                <span className="font-mono text-[10px] font-semibold">{lockedAudioAngle}</span>
              </>
            )}
          </button>

          <button
            type="button"
            data-testid="multicam-flatten-button"
            aria-label={t('multicam.actions.flattenToTracks')}
            title={t('multicam.actions.flattenToTracks')}
            data-tooltip={t('multicam.actions.flattenToTracks')}
            onClick={handleFlatten}
            className="inline-flex h-6 w-6 items-center justify-center rounded border border-emerald-500/60 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25 transition-colors"
          >
            <Layers className="h-3.5 w-3.5" />
          </button>

          {onClose && (
            <button
              type="button"
              data-testid="multicam-exit-button"
              aria-label={t('common.close')}
              title={t('common.close')}
              data-tooltip={t('common.close')}
              onClick={onClose}
              className="inline-flex h-6 w-6 items-center justify-center rounded border border-border bg-muted/60 text-foreground hover:border-destructive hover:bg-destructive/80 hover:text-destructive-foreground transition-colors"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </div>

      <div className="relative flex-1 overflow-hidden">
        {children}

        <div
          data-testid="multicam-grid-overlay"
          className="absolute inset-0 select-none"
        >
          {cells.map((cell) => {
            const angle = sequence.angles[cell.angleIndex]
            const isPopulated = Boolean(angle)
            return (
              <button
                key={cell.angleIndex}
                type="button"
                disabled={!isPopulated}
                data-testid={`multicam-cell-${cell.angleIndex}`}
                data-active={cell.isActive ? 'true' : 'false'}
                aria-pressed={cell.isActive}
                aria-label={
                  angle
                    ? t('multicam.monitor.switchToAngle', {
                        number: cell.angleIndex + 1,
                        label: angle.label,
                      })
                    : t('multicam.monitor.emptyAngle', {
                        number: cell.angleIndex + 1,
                      })
                }
                onClick={() => dispatchCut(cell.angleIndex)}
                style={{
                  left: `${cell.leftPercent}%`,
                  top: `${cell.topPercent}%`,
                  width: `${cell.widthPercent}%`,
                  height: `${cell.heightPercent}%`,
                }}
                className={`absolute box-border flex flex-col justify-between border-2 p-1.5 text-left transition-colors ${
                  cell.isActive
                    ? tallyBorderClass
                    : isPopulated
                      ? 'border-zinc-700/80 hover:border-zinc-400/80'
                      : 'cursor-default border-zinc-800/60 bg-zinc-950/60'
                }`}
              >
                <div className="flex items-center justify-between gap-1">
                  <span
                    data-testid={`multicam-badge-${cell.angleIndex}`}
                    className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 font-mono text-[11px] font-bold shadow ${
                      cell.isActive
                        ? tallyBadgeClass
                        : 'bg-black/75 text-zinc-100'
                    }`}
                  >
                    <span>{cell.angleIndex + 1}</span>
                    {angle && (
                      <span className="font-sans font-medium">{angle.label}</span>
                    )}
                  </span>

                  {cell.isActive && (
                    <span className="rounded bg-black/75 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wider text-red-400">
                      {t('multicam.monitor.programBadge')}
                    </span>
                  )}
                </div>

                {!isPopulated && (
                  <span className="self-center text-[11px] text-zinc-500">
                    {t('multicam.monitor.emptyAngle', {
                      number: cell.angleIndex + 1,
                    })}
                  </span>
                )}
              </button>
            )
          })}
        </div>
      </div>

      <div className="flex items-center justify-between border-t border-border bg-background/95 px-2.5 py-1 text-[11px] text-muted-foreground">
        <span>{t('multicam.monitor.shortcutHint')}</span>
        <span className="font-mono">
          {t('multicam.monitor.activeAngleStatus', {
            number: activeAngle + 1,
            label: sequence.angles[activeAngle]?.label ?? '',
          })}
        </span>
      </div>
    </div>
  )
})
