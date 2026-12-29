import { useTranslation } from 'react-i18next'
import { ChevronDown, ChevronRight, Eye, EyeOff, Palette, RotateCcw, Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip'
import { EffectMoveButtons, type EffectMoveProps } from './effect-move-buttons'

const EFFECT_HEADER_CLASS =
  'flex min-w-0 items-center justify-between gap-1 bg-muted/35 px-1.5 py-1'

interface EffectPanelHeaderActionsProps extends EffectMoveProps {
  effectId: string
  enabled: boolean
  isDefault?: boolean
  onReset?: (effectId: string) => void
  onToggle: (effectId: string) => void
  onRemove: (effectId: string) => void
  onEditInColor?: () => void
}

function EffectPanelHeaderActions({
  effectId,
  enabled,
  isDefault = true,
  onReset,
  onToggle,
  onRemove,
  onMove,
  canMoveUp,
  canMoveDown,
  onEditInColor,
}: EffectPanelHeaderActionsProps) {
  const { t } = useTranslation()
  const resetLabel = t('effects.panel.resetToDefaults')
  const toggleLabel = enabled ? t('effects.panel.disableEffect') : t('effects.panel.enableEffect')
  const removeLabel = t('effects.panel.removeEffect')
  const editInColorLabel = t('effects.panel.editInColor')
  const isPlaceholder = effectId.startsWith('__grade:')

  return (
    <>
      {onEditInColor ? (
        <Button
          variant="ghost"
          size="icon"
          className="h-5 w-5 flex-shrink-0"
          onClick={onEditInColor}
          title={editInColorLabel}
          aria-label={editInColorLabel}
        >
          <Palette className="w-3 h-3" />
        </Button>
      ) : null}
      <EffectMoveButtons
        effectId={effectId}
        onMove={onMove}
        canMoveUp={canMoveUp}
        canMoveDown={canMoveDown}
      />
      {onReset ? (
        <Button
          variant="ghost"
          size="icon"
          className={`h-5 w-5 flex-shrink-0 ${isDefault ? 'opacity-30' : ''}`}
          onClick={() => onReset(effectId)}
          title={resetLabel}
          aria-label={resetLabel}
          disabled={isDefault || isPlaceholder}
        >
          <RotateCcw className="w-3 h-3" />
        </Button>
      ) : null}
      <Button
        variant="ghost"
        size="icon"
        className="h-5 w-5 flex-shrink-0"
        onClick={() => onToggle(effectId)}
        disabled={isPlaceholder}
        title={toggleLabel}
        aria-label={toggleLabel}
      >
        {enabled ? (
          <Eye className="w-3 h-3" />
        ) : (
          <EyeOff className="w-3 h-3 text-muted-foreground" />
        )}
      </Button>
      <Button
        variant="ghost"
        size="icon"
        className="h-5 w-5 flex-shrink-0"
        onClick={() => onRemove(effectId)}
        disabled={isPlaceholder}
        title={removeLabel}
        aria-label={removeLabel}
      >
        <Trash2 className="w-3 h-3" />
      </Button>
    </>
  )
}

interface EffectPanelHeaderRowProps extends EffectPanelHeaderActionsProps {
  label: string
  collapsed?: boolean
  onToggleCollapsed?: () => void
  hasBody?: boolean
}

export function EffectPanelHeaderRow({
  label,
  collapsed,
  onToggleCollapsed,
  hasBody = true,
  ...actions
}: EffectPanelHeaderRowProps) {
  const { t } = useTranslation()
  if (onToggleCollapsed) {
    const showModifiedDot = collapsed === true && !actions.isDefault
    const modifiedLabel = t('effects.panel.modifiedFromDefaults', {
      defaultValue: 'Modified from defaults',
    })
    return (
      <div
        className={`${EFFECT_HEADER_CLASS} ${collapsed === true ? '' : 'border-b border-border/50'}`}
      >
        <button
          type="button"
          onClick={onToggleCollapsed}
          aria-expanded={collapsed !== true}
          title={label}
          className="flex flex-1 items-center gap-1 min-w-0 text-left text-xs font-medium text-foreground/90 hover:text-foreground"
        >
          {collapsed === true ? (
            <ChevronRight className="w-3.5 h-3.5 flex-shrink-0 text-muted-foreground" />
          ) : (
            <ChevronDown className="w-3.5 h-3.5 flex-shrink-0 text-muted-foreground" />
          )}
          <span className="truncate">{label}</span>
          {showModifiedDot ? (
            <TooltipProvider>
              <Tooltip>
                <TooltipTrigger asChild>
                  <span
                    className="ml-0.5 inline-flex h-4 w-4 flex-shrink-0 items-center justify-center"
                    aria-label={modifiedLabel}
                  >
                    <span className="h-1.5 w-1.5 rounded-full bg-primary" aria-hidden="true" />
                  </span>
                </TooltipTrigger>
                <TooltipContent side="top">{modifiedLabel}</TooltipContent>
              </Tooltip>
            </TooltipProvider>
          ) : null}
        </button>
        <div className="flex items-center gap-0.5 shrink-0 justify-end">
          <EffectPanelHeaderActions {...actions} />
        </div>
      </div>
    )
  }

  return (
    <div className={`${EFFECT_HEADER_CLASS} ${hasBody ? 'border-b border-border/50' : ''}`}>
      <span className="min-w-0 truncate text-xs font-medium text-foreground/90" title={label}>
        {label}
      </span>
      <div className="flex shrink-0 items-center justify-end gap-0.5">
        <EffectPanelHeaderActions {...actions} />
      </div>
    </div>
  )
}
