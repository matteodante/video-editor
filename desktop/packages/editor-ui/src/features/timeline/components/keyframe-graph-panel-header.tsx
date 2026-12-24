import type { ReactNode } from 'react'
import { Maximize2, Minimize2, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { cn } from '@/shared/ui/cn'
import type { KeyframeEditorMode } from './use-keyframe-graph-panel-view-state'

export interface KeyframeGraphPanelHeaderProps {
  surface: 'default' | 'edit' | 'motion'
  owner: { label?: string | null; type: string } | null
  /** Selected clips the panel does not show. */
  otherClipCount: number
  effectiveEditorMode: KeyframeEditorMode
  splitView: boolean
  setEditorMode: (mode: KeyframeEditorMode) => void
  isFocusMode: boolean
  onFocusModeChange?: (isFocusMode: boolean) => void
  showCloseButton: boolean
  onClose: () => void
  /** Buttons for the selected keys. */
  children?: ReactNode
}

export function KeyframeGraphPanelHeader({
  surface,
  owner,
  otherClipCount,
  effectiveEditorMode,
  splitView,
  setEditorMode,
  isFocusMode,
  onFocusModeChange,
  showCloseButton,
  onClose,
  children,
}: KeyframeGraphPanelHeaderProps) {
  const { t } = useTranslation()
  const hasModes = surface !== 'motion'

  return (
    <div className="h-8 flex items-center justify-between gap-2 px-3 bg-secondary/30 border-b border-border">
      <div className="flex min-w-0 items-center gap-2">
        <span
          data-testid="keyframe-panel-owner"
          className="truncate text-xs font-medium text-muted-foreground"
        >
          {surface === 'motion'
            ? t('editor.compose.motionCurves')
            : t('timeline.keyframeEditor.title')}
          {owner && (
            <span className="ml-2 text-foreground">
              - {owner.label || owner.type}
            </span>
          )}
        </span>
        {otherClipCount > 0 && (
          <span
            data-testid="keyframe-panel-other-clips"
            className="shrink-0 rounded bg-primary/15 px-1.5 py-0.5 text-[10px] text-foreground"
            title={t('timeline.keyframeEditor.otherClipsHint')}
          >
            +{otherClipCount}
          </span>
        )}
      </div>

      {children}

      <div
        className={cn(
          'flex shrink-0 items-center gap-0.5',
          hasModes && 'rounded-md border border-border/60 bg-background/50 p-0.5',
        )}
        role={hasModes ? 'tablist' : undefined}
        aria-label={
          surface === 'motion'
            ? t('editor.compose.motionCurves')
            : t('timeline.keyframeEditor.title')
        }
      >
        {hasModes && (
          <>
            <Button
              variant={effectiveEditorMode === 'dopesheet' ? 'secondary' : 'ghost'}
              size="sm"
              className="h-6 px-2 text-[11px]"
              role="tab"
              aria-selected={effectiveEditorMode === 'dopesheet'}
              title={t('timeline.keyframeEditor.legend.sheetMode')}
              aria-label={t('timeline.keyframeEditor.legend.sheetMode')}
              onClick={(e) => {
                e.stopPropagation()
                setEditorMode('dopesheet')
              }}
            >
              {t('timeline.keyframeEditor.sheet')}
            </Button>
            <Button
              variant={effectiveEditorMode === 'graph' ? 'secondary' : 'ghost'}
              size="sm"
              className="h-6 px-2 text-[11px]"
              role="tab"
              aria-selected={effectiveEditorMode === 'graph'}
              title={t('timeline.keyframeEditor.legend.graphMode')}
              aria-label={t('timeline.keyframeEditor.legend.graphMode')}
              onClick={(e) => {
                e.stopPropagation()
                setEditorMode('graph')
              }}
            >
              {t('timeline.keyframeEditor.graph')}
            </Button>
            {splitView && (
              <Button
                variant={effectiveEditorMode === 'split' ? 'secondary' : 'ghost'}
                size="sm"
                className="h-6 px-2 text-[11px]"
                role="tab"
                aria-selected={effectiveEditorMode === 'split'}
                title={t('timeline.keyframeEditor.split')}
                aria-label={t('timeline.keyframeEditor.split')}
                onClick={(e) => {
                  e.stopPropagation()
                  setEditorMode('split')
                }}
              >
                {t('timeline.keyframeEditor.split')}
              </Button>
            )}
          </>
        )}
        {onFocusModeChange && (
          <Button
            variant={isFocusMode ? 'secondary' : 'ghost'}
            size="icon"
            className="ml-0.5 h-6 w-6 p-0"
            title={t(
              isFocusMode
                ? 'timeline.keyframeEditor.exitFocusMode'
                : 'timeline.keyframeEditor.enterFocusMode',
            )}
            aria-label={t(
              isFocusMode
                ? 'timeline.keyframeEditor.exitFocusMode'
                : 'timeline.keyframeEditor.enterFocusMode',
            )}
            aria-pressed={isFocusMode}
            onClick={(event) => {
              event.stopPropagation()
              onFocusModeChange(!isFocusMode)
            }}
          >
            {isFocusMode ? <Minimize2 className="h-3 w-3" /> : <Maximize2 className="h-3 w-3" />}
          </Button>
        )}
        {showCloseButton && (
          <Button
            variant="ghost"
            size="icon"
            className="h-5 w-5 p-0"
            aria-label={t('common.close')}
            onClick={(e) => {
              e.stopPropagation()
              onClose()
            }}
          >
            <X className="w-3 h-3" />
          </Button>
        )}
      </div>
    </div>
  )
}
