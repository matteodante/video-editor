import { useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { ClipboardCopy, ClipboardPaste, Link2, Unlink2 } from 'lucide-react'
import { toast } from 'sonner'
import {
  copyScalarEase,
  copyVectorEase,
  formatEaseSummary,
  pasteEaseToScalarKeyframes,
  pasteEaseToVectorKeyframes,
  type HandleLinkMode,
  type NormalizedEaseCurve,
} from '@/features/keyframes'
import { cn } from '@/shared/ui/cn'
import type { Keyframe, KeyframeRef, VectorKeyframe } from '@/types/keyframe'
import { easeKeyframes } from '../stores/actions/keyframe-actions'
import { useSessionStore } from '../stores/session-store'
import type { VectorEditorRow } from './keyframe-graph-panel-model'

interface GraphEaseToolbarProps {
  ownerId: string
  fps: number
  graphMode: 'value' | 'speed'
  onGraphModeChange: (mode: 'value' | 'speed') => void
  handleLinkMode: HandleLinkMode
  onHandleLinkModeChange: (mode: HandleLinkMode) => void
  copiedCurve: NormalizedEaseCurve | null
  onCopyCurve: (curve: NormalizedEaseCurve) => void
  activeVectorRow: VectorEditorRow | null
  /** The selected keys, of clips the graph does not show too. */
  actionRefs: readonly KeyframeRef[]
  selectedEditorKeyframes: ReadonlyArray<{ ref: KeyframeRef; keyframe: Keyframe }>
  selectedKeyframeIds: Set<string>
  applyVectorKeyframeUpdates: (
    ref: KeyframeRef,
    updates: Partial<Omit<VectorKeyframe, 'id'>>,
    commit: boolean,
  ) => boolean
}

/** Above the graph: value or speed curve, handles joined or not, and one curve copied to other keys. */
export function GraphEaseToolbar({
  ownerId,
  fps,
  graphMode,
  onGraphModeChange,
  handleLinkMode,
  onHandleLinkModeChange,
  copiedCurve,
  onCopyCurve,
  activeVectorRow,
  actionRefs,
  selectedEditorKeyframes,
  selectedKeyframeIds,
  applyVectorKeyframeUpdates,
}: GraphEaseToolbarProps) {
  const { t } = useTranslation()

  const handleCopyEaseCurve = useCallback(() => {
    if (activeVectorRow && graphMode === 'speed') {
      const targetId =
        [...selectedKeyframeIds].find((id) =>
          activeVectorRow.keyframes.some((kf) => kf.id === id),
        ) ??
        activeVectorRow.currentKeyframeId ??
        activeVectorRow.keyframes[0]?.id
      if (targetId) {
        const curve = copyVectorEase(activeVectorRow.keyframes, targetId, fps, handleLinkMode)
        if (curve) {
          onCopyCurve(curve)
          toast.success(
            t('shapes.graph.easeCopied', {
              defaultValue: 'Ease curve copied: {{summary}}',
              summary: formatEaseSummary(curve),
            }),
          )
          return
        }
      }
    }
    const primary = selectedEditorKeyframes[0]
    if (!primary) return
    const curve = copyScalarEase(primary.keyframe, handleLinkMode)
    onCopyCurve(curve)
    toast.success(
      t('shapes.graph.easeCopied', {
        defaultValue: 'Ease curve copied: {{summary}}',
        summary: formatEaseSummary(curve),
      }),
    )
  }, [
    activeVectorRow,
    fps,
    graphMode,
    handleLinkMode,
    onCopyCurve,
    selectedEditorKeyframes,
    selectedKeyframeIds,
    t,
  ])

  const handlePasteEaseCurve = useCallback(() => {
    if (!copiedCurve) return
    if (activeVectorRow && graphMode === 'speed') {
      const targetIds = new Set(
        selectedKeyframeIds.size > 0
          ? [...selectedKeyframeIds]
          : activeVectorRow.currentKeyframeId
            ? [activeVectorRow.currentKeyframeId]
            : [],
      )
      const updates = pasteEaseToVectorKeyframes(
        activeVectorRow.keyframes,
        targetIds,
        copiedCurve,
        fps,
      )
      if (updates.length > 0) {
        useSessionStore.getState().runInTransaction(
          'paste-ease-curve',
          {
            type: 'PASTE_EASE_CURVE',
            payload: { itemId: ownerId, count: updates.length },
          },
          () => {
            for (const update of updates) {
              applyVectorKeyframeUpdates(
                {
                  itemId: ownerId,
                  property: activeVectorRow.proxyProperty,
                  keyframeId: update.keyframeId,
                },
                { temporalEase: update.temporalEase },
                true,
              )
            }
          },
        )
        toast.success(
          t('shapes.graph.easePasted', {
            defaultValue: 'Ease curve pasted to {{count}} keyframe(s)',
            count: updates.length,
          }),
        )
      }
      return
    }
    const primary = selectedEditorKeyframes[0]?.keyframe
    const update =
      primary && pasteEaseToScalarKeyframes([primary], new Set([primary.id]), copiedCurve)[0]
    if (!update) return
    const count = easeKeyframes(actionRefs, update.easing, update.easingConfig)
    if (count > 0) {
      toast.success(
        t('shapes.graph.easePasted', {
          defaultValue: 'Ease curve pasted to {{count}} keyframe(s)',
          count,
        }),
      )
    }
  }, [
    actionRefs,
    activeVectorRow,
    applyVectorKeyframeUpdates,
    copiedCurve,
    fps,
    graphMode,
    ownerId,
    selectedEditorKeyframes,
    selectedKeyframeIds,
    t,
  ])

  return (
    <div
      data-testid="graph-parity-toolbar"
      className="flex h-7 items-center justify-between border-b border-border/60 bg-background/70 px-2 text-[10px]"
    >
      <div className="flex items-center gap-1" role="group" aria-label={t('shapes.graph.graphMode', { defaultValue: 'Graph mode' })}>
        <button
          type="button"
          data-testid="graph-mode-value"
          aria-pressed={graphMode === 'value'}
          className={cn(
            'rounded px-1.5 py-0.5 text-[10px] transition-colors',
            graphMode === 'value'
              ? 'bg-secondary text-foreground font-medium'
              : 'text-muted-foreground hover:text-foreground',
          )}
          onClick={() => onGraphModeChange('value')}
        >
          {t('shapes.graph.valueGraph', { defaultValue: 'Value Graph' })}
        </button>
        <button
          type="button"
          data-testid="graph-mode-speed"
          aria-pressed={graphMode === 'speed'}
          disabled={!activeVectorRow}
          className={cn(
            'rounded px-1.5 py-0.5 text-[10px] transition-colors disabled:opacity-40',
            graphMode === 'speed'
              ? 'bg-secondary text-foreground font-medium'
              : 'text-muted-foreground hover:text-foreground',
          )}
          onClick={() => onGraphModeChange('speed')}
        >
          {t('shapes.graph.speedGraph', { defaultValue: 'Speed Graph' })}
        </button>
      </div>

      <div className="flex items-center gap-1">
        <button
          type="button"
          data-testid="graph-handle-link-toggle"
          aria-pressed={handleLinkMode === 'broken'}
          className={cn(
            'flex h-5 items-center gap-1 rounded border border-border/60 px-1.5 text-[10px] transition-colors',
            handleLinkMode === 'broken'
              ? 'border-amber-500/50 bg-amber-500/15 text-amber-300'
              : 'text-muted-foreground hover:bg-muted hover:text-foreground',
          )}
          onClick={() => onHandleLinkModeChange(handleLinkMode === 'locked' ? 'broken' : 'locked')}
        >
          {handleLinkMode === 'locked' ? (
            <Link2 className="h-3 w-3" />
          ) : (
            <Unlink2 className="h-3 w-3" />
          )}
          <span>
            {handleLinkMode === 'locked'
              ? t('shapes.graph.handlesLocked', { defaultValue: 'Locked' })
              : t('shapes.graph.handlesBroken', { defaultValue: 'Broken' })}
          </span>
        </button>
        <button
          type="button"
          data-testid="graph-copy-ease-btn"
          disabled={selectedEditorKeyframes.length === 0 && !activeVectorRow}
          className="flex h-5 items-center gap-1 rounded border border-border/60 px-1.5 text-[10px] text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-40"
          onClick={handleCopyEaseCurve}
        >
          <ClipboardCopy className="h-3 w-3" />
          <span>{t('shapes.graph.copyEase', { defaultValue: 'Copy Ease' })}</span>
        </button>
        <button
          type="button"
          data-testid="graph-paste-ease-btn"
          disabled={!copiedCurve || (selectedEditorKeyframes.length === 0 && !activeVectorRow)}
          className="flex h-5 items-center gap-1 rounded border border-border/60 px-1.5 text-[10px] text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-40"
          onClick={handlePasteEaseCurve}
        >
          <ClipboardPaste className="h-3 w-3" />
          <span>{t('shapes.graph.pasteEase', { defaultValue: 'Paste Ease' })}</span>
        </button>
      </div>
    </div>
  )
}
