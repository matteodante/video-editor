import type { ReactNode } from 'react'
import { Spline, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import {
  DopesheetClipboardActions,
  DopesheetInterpolationButtons,
  SegmentEasingPopover,
  type SegmentEasingChange,
} from '@/features/timeline/deps/keyframe-editors'
import type { EasingConfig, EasingType, KeyframeRef } from '@/types/keyframe'
import { removeKeyframes } from '../stores/actions/keyframe-actions'
import { useKeyframesStore } from '../stores/keyframes-store'
import { resolveStoredKeyframes } from '../stores/stored-keyframes'

export interface KeyframeKeyCommands {
  /** The selected keys, on every selected clip. */
  refs: KeyframeRef[]
  easingOptions: ReadonlyArray<{ value: EasingType; label: string }>
  hasClipboard: boolean
  isClipboardCut: boolean
  onEasingChange: (easing: EasingType) => void
  onCopy: () => void
  onCut: () => void
  onPaste: () => void
}

interface SelectedEasing {
  easing: EasingType
  easingConfig?: EasingConfig
  mixed: boolean
}

function useSelectedEasing(refs: readonly KeyframeRef[]): SelectedEasing | null {
  // Redraws when a key changes; the resolver reads the same store.
  useKeyframesStore((s) => s.keyframesByItemId)
  const [first, ...others] = resolveStoredKeyframes(refs).map(({ keyframe }) => keyframe)
  if (!first) return null
  const { easing, easingConfig } = first
  const config = JSON.stringify(easingConfig ?? null)
  return {
    easing,
    easingConfig,
    mixed: others.some(
      (key) => key.easing !== easing || JSON.stringify(key.easingConfig ?? null) !== config,
    ),
  }
}

interface KeyframeKeyActionsProps extends KeyframeKeyCommands {
  onCurveChange: SegmentEasingChange
  onCurveDragStart: () => void
  onCurveDragEnd: () => void
}

/** The buttons of the selected keys, in the header of the Edit panel. */
export function KeyframeKeyActions({
  refs,
  easingOptions,
  hasClipboard,
  isClipboardCut,
  onEasingChange,
  onCopy,
  onCut,
  onPaste,
  onCurveChange,
  onCurveDragStart,
  onCurveDragEnd,
}: KeyframeKeyActionsProps) {
  const { t } = useTranslation()
  const selected = useSelectedEasing(refs)
  const hasSelection = selected !== null
  const curveLabel = t('timeline.keyframeEditor.editCurve')
  const removeLabel = t('timeline.keyframeEditor.removeSelectedKeyframes')

  return (
    <div className="flex shrink-0 items-center gap-1" data-testid="keyframe-key-actions">
      <DopesheetInterpolationButtons
        options={easingOptions}
        selected={selected?.mixed ? undefined : selected?.easing}
        disabled={!hasSelection}
        onSelect={onEasingChange}
      />
      <SegmentEasingPopover
        trigger={
          <Button
            variant="ghost"
            size="sm"
            className="h-6 w-6 p-0"
            data-testid="keyframe-curve-button"
            disabled={!hasSelection}
            title={curveLabel}
            aria-label={curveLabel}
          >
            <Spline className="h-3 w-3" />
          </Button>
        }
        refs={refs}
        easing={selected?.easing ?? 'linear'}
        easingConfig={selected?.easingConfig}
        mixed={selected?.mixed}
        onChange={onCurveChange}
        onDragStart={onCurveDragStart}
        onDragEnd={onCurveDragEnd}
      />
      <DopesheetClipboardActions
        disabled={false}
        hasSelection={hasSelection}
        hasKeyframeClipboard={hasClipboard}
        isKeyframeClipboardCut={isClipboardCut}
        onCopyKeyframes={onCopy}
        onCutKeyframes={onCut}
        onPasteKeyframes={onPaste}
      />
      <Button
        variant="ghost"
        size="sm"
        className="h-6 w-6 p-0 text-destructive hover:text-destructive"
        disabled={!hasSelection}
        title={removeLabel}
        aria-label={removeLabel}
        onClick={() => removeKeyframes(refs)}
      >
        <Trash2 className="h-3 w-3" />
      </Button>
    </div>
  )
}

interface KeyframeKeyMenuProps extends KeyframeKeyCommands {
  onPasteAtOffset: () => void
  children: ReactNode
}

/** The same actions on a right click, with the paste that keeps the distance from the clip's start. */
export function KeyframeKeyMenu({
  refs,
  easingOptions,
  hasClipboard,
  onEasingChange,
  onCopy,
  onCut,
  onPaste,
  onPasteAtOffset,
  children,
}: KeyframeKeyMenuProps) {
  const { t } = useTranslation()
  const hasSelection = refs.length > 0

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div className="h-full" data-testid="keyframe-key-menu-area">
          {children}
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem disabled={!hasSelection} onSelect={onCopy}>
          {t('timeline.keyframeEditor.copySelectedKeyframes')}
        </ContextMenuItem>
        <ContextMenuItem disabled={!hasSelection} onSelect={onCut}>
          {t('timeline.keyframeEditor.cutSelectedKeyframes')}
        </ContextMenuItem>
        <ContextMenuItem disabled={!hasClipboard} onSelect={onPaste}>
          {t('timeline.keyframeEditor.pasteAtPlayhead')}
        </ContextMenuItem>
        <ContextMenuItem disabled={!hasClipboard} onSelect={onPasteAtOffset}>
          {t('timeline.keyframeEditor.pasteAtOffset')}
        </ContextMenuItem>
        <ContextMenuSeparator />
        {easingOptions.map(({ value, label }) => (
          <ContextMenuItem
            key={value}
            disabled={!hasSelection}
            onSelect={() => onEasingChange(value)}
          >
            {label}
          </ContextMenuItem>
        ))}
        <ContextMenuSeparator />
        <ContextMenuItem
          disabled={!hasSelection}
          className="text-destructive"
          onSelect={() => removeKeyframes(refs)}
        >
          {t('timeline.keyframeEditor.removeSelectedKeyframes')}
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  )
}
