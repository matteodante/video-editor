import { useTranslation } from 'react-i18next'
import { ChevronDown, ChevronUp, Plus, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  addTextLine,
  changeTextLines,
  moveTextLine,
  removeTextLine,
  setTextSpanLayout,
} from './text-lines'

interface TextLineButtonsProps {
  itemIds: readonly string[]
  index: number
  lineCount: number
  /** The name of the line, for the labels of its buttons. */
  name: string
}

/** Moves or removes one line of the selected titles. */
export function TextLineButtons({ itemIds, index, lineCount, name }: TextLineButtonsProps) {
  const { t } = useTranslation()
  if (lineCount < 2) return null
  const buttons = [
    {
      id: 'up',
      icon: ChevronUp,
      label: t('editor.textLines.moveUp', { name }),
      disabled: index === 0,
      onClick: () => changeTextLines(itemIds, (item) => moveTextLine(item, index, index - 1)),
    },
    {
      id: 'down',
      icon: ChevronDown,
      label: t('editor.textLines.moveDown', { name }),
      disabled: index === lineCount - 1,
      onClick: () => changeTextLines(itemIds, (item) => moveTextLine(item, index, index + 1)),
    },
    {
      id: 'remove',
      icon: X,
      label: t('editor.textLines.remove', { name }),
      disabled: false,
      onClick: () => changeTextLines(itemIds, (item) => removeTextLine(item, index)),
    },
  ]
  return (
    <div className="flex shrink-0 items-center">
      {buttons.map(({ id, icon: Icon, label, disabled, onClick }) => (
        <Button
          key={id}
          variant="ghost"
          size="icon"
          className="h-5 w-5"
          disabled={disabled}
          onClick={onClick}
          aria-label={label}
          title={label}
          data-testid={`text-line-${id}-${index}`}
        >
          <Icon className="h-3 w-3" />
        </Button>
      ))}
    </div>
  )
}

export function TextSpanLayoutToggle({
  itemIds,
  spanLayout,
  spanCount,
}: {
  itemIds: readonly string[]
  spanLayout: 'stack' | 'inline' | undefined
  spanCount: number
}) {
  const { t } = useTranslation()
  if (spanCount < 2) return null
  const current = spanLayout ?? 'stack'
  return (
    <div
      className="grid w-full grid-cols-2 gap-1 rounded-md bg-secondary/70 p-0.5"
      role="group"
      aria-label={t('editor.textLines.layoutLabel')}
      data-testid="text-span-layout-toggle"
    >
      {(['stack', 'inline'] as const).map((mode) => (
        <Button
          key={mode}
          type="button"
          variant={current === mode ? 'secondary' : 'ghost'}
          size="sm"
          aria-pressed={current === mode}
          className="h-6 text-[11px]"
          data-testid={`text-span-layout-${mode}`}
          onClick={() => changeTextLines(itemIds, (item) => setTextSpanLayout(item, mode))}
        >
          {mode === 'stack' ? t('editor.textLines.layoutStacked') : t('editor.textLines.layoutInline')}
        </Button>
      ))}
    </div>
  )
}

export function AddTextLineButton({
  itemIds,
  isInline = false,
}: {
  itemIds: readonly string[]
  isInline?: boolean
}) {
  const { t } = useTranslation()
  return (
    <Button
      variant="outline"
      size="sm"
      className="h-7 w-full gap-1 text-[11px]"
      onClick={() =>
        changeTextLines(itemIds, (item) =>
          addTextLine(item, isInline ? t('editor.textLines.newPart') : t('editor.textLines.newLine')),
        )
      }
      data-testid="text-line-add"
    >
      <Plus className="h-3 w-3" />
      {isInline ? t('editor.textLines.addPart') : t('editor.textLines.add')}
    </Button>
  )
}

interface TextLineSizeNoteProps {
  index: number
  state: 'follows' | 'fixed'
  onFollowTitle: () => void
}

/** Says what a size of its own does to a line of a title whose size is animated. */
export function TextLineSizeNote({ index, state, onFollowTitle }: TextLineSizeNoteProps) {
  const { t } = useTranslation()
  return (
    <div
      className="mt-1 flex items-center justify-between gap-2 text-[10px] leading-snug text-muted-foreground"
      data-testid={`text-line-size-note-${index}`}
      data-size-state={state}
    >
      <span>
        {state === 'fixed' ? t('editor.textLines.sizeFixed') : t('editor.textLines.sizeFollows')}
      </span>
      {state === 'fixed' && (
        <Button
          variant="outline"
          size="sm"
          className="h-6 shrink-0 px-2 text-[10px]"
          onClick={onFollowTitle}
          data-testid={`text-line-follow-size-${index}`}
        >
          {t('editor.textLines.followTitle')}
        </Button>
      )}
    </div>
  )
}
