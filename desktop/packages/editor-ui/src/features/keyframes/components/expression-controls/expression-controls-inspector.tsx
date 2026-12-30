import { useEffect, useRef, useState } from 'react'
import type { EditorCommand } from '@editor/host-bridge'
import { useTranslation } from 'react-i18next'
import { Plus, SlidersHorizontal, Trash2 } from 'lucide-react'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { ColorPicker, PropertyRow, PropertySection } from '@/shared/ui/property-controls'
import { NumberInput } from '@/shared/ui/property-controls/number-input'
import {
  EXPRESSION_CONTROL_KINDS,
  isExpressionControlKind,
  type ExpressionControl,
  type ExpressionControlKind,
} from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import {
  useCompositionNavigationStore,
  useItemsStore,
  useKeyframesStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/keyframes/deps/timeline'
import {
  buildRemoveExpressionControlCommand,
  buildSetExpressionControlCommand,
  controlColorToHex,
  createExpressionControl,
  hexToControlColor,
  type ExpressionControlTarget,
} from './expression-control-commands'

const EMPTY_CONTROLS: readonly ExpressionControl[] = []
const NO_LAYER = '__none__'

/** Applies a control command in the session (it re-projects the stores; undo comes with it). */
async function runControlCommand(command: EditorCommand, label: string): Promise<void> {
  try {
    await useSessionStore.getState().dispatchCommand(command, { type: label })
    useTimelineSettingsStore.getState().markDirty()
  } catch (error) {
    toast.error(i18n.t('expressions.controls.errors.commandFailed'), {
      description: error instanceof Error ? error.message : String(error),
    })
  }
}

function ControlNameInput({
  control,
  onRename,
}: {
  control: ExpressionControl
  onRename: (name: string) => void
}) {
  const { t } = useTranslation()
  const cancelingRef = useRef(false)
  const [draft, setDraft] = useState(control.name)
  useEffect(() => setDraft(control.name), [control.name])
  const commit = () => {
    const name = draft.trim()
    if (name && name !== control.name) onRename(name)
    else setDraft(control.name)
  }
  return (
    <Input
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => {
        if (!cancelingRef.current) commit()
        cancelingRef.current = false
      }}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.currentTarget.blur()
        if (event.key === 'Escape') {
          event.stopPropagation()
          cancelingRef.current = true
          setDraft(control.name)
          event.currentTarget.blur()
        }
      }}
      className="h-6 min-w-0 flex-1 text-xs font-medium"
      aria-label={t('expressions.controls.rename', { name: control.name })}
      data-testid="expression-control-name"
    />
  )
}

function ControlValueEditor({
  control,
  layers,
  onChange,
}: {
  control: ExpressionControl
  layers: readonly TimelineItem[]
  onChange: (control: ExpressionControl) => void
}) {
  const { t } = useTranslation()
  const valueLabel = t('expressions.controls.value', { name: control.name })
  switch (control.kind) {
    case 'slider':
      return (
        <NumberInput
          value={control.value}
          onChange={(value) => onChange({ ...control, value })}
          aria-label={valueLabel}
          step={0.1}
          className="flex-1 min-w-0!"
        />
      )
    case 'angle':
      return (
        <NumberInput
          value={control.value}
          onChange={(value) => onChange({ ...control, value })}
          aria-label={valueLabel}
          unit="°"
          step={1}
          className="flex-1 min-w-0!"
        />
      )
    case 'point':
    case 'point3d': {
      const axes = control.kind === 'point' ? ['X', 'Y'] : ['X', 'Y', 'Z']
      return (
        <div className="flex min-w-0 flex-1 flex-wrap gap-1">
          {axes.map((axis, index) => (
            <NumberInput
              key={axis}
              value={control.value[index] ?? 0}
              onChange={(value) => {
                const next = [...control.value]
                next[index] = value
                onChange({ ...control, value: next } as ExpressionControl)
              }}
              aria-label={`${valueLabel} ${axis}`}
              label={axis}
              className="flex-1 basis-16 min-w-0!"
              step={1}
            />
          ))}
        </div>
      )
    }
    case 'checkbox':
      return (
        <Switch
          checked={control.value}
          onCheckedChange={(value) => onChange({ ...control, value })}
          aria-label={valueLabel}
        />
      )
    case 'color':
      return (
        <ColorPicker
          color={controlColorToHex(control.value)}
          allowAlpha
          ariaLabel={valueLabel}
          onChange={(hex) => {
            const value = hexToControlColor(hex)
            if (value) onChange({ ...control, value })
          }}
        />
      )
    case 'layer':
      return (
        <Select
          value={control.value === '' ? NO_LAYER : control.value}
          onValueChange={(value) => onChange({ ...control, value: value === NO_LAYER ? '' : value })}
        >
          <SelectTrigger className="h-7 min-w-0 flex-1 text-xs" aria-label={valueLabel}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NO_LAYER} className="text-xs">
              {t('expressions.controls.noLayer')}
            </SelectItem>
            {layers.map((layer) => (
              <SelectItem key={layer.id} value={layer.id} className="text-xs">
                {layer.label}
              </SelectItem>
            ))}
            {control.value !== '' && !layers.some((layer) => layer.id === control.value) ? (
              <SelectItem value={control.value} className="text-xs" disabled>
                {t('expressions.controls.missingLayer')}
              </SelectItem>
            ) : null}
          </SelectContent>
        </Select>
      )
  }
}

function ControlRow({
  control,
  layers,
  target,
}: {
  control: ExpressionControl
  layers: readonly TimelineItem[]
  target: ExpressionControlTarget
}) {
  const { t } = useTranslation()
  const save = (next: ExpressionControl) =>
    void runControlCommand(buildSetExpressionControlCommand(target, next), 'SET_EXPRESSION_CONTROL')
  return (
    <div
      className="flex flex-col gap-1 rounded border border-border/60 bg-background/40 p-1.5"
      data-testid="expression-control"
      data-control-id={control.id}
      data-control-kind={control.kind}
    >
      <div className="flex items-center gap-1">
        <ControlNameInput control={control} onRename={(name) => save({ ...control, name })} />
        <span className="shrink-0 text-[10px] text-muted-foreground">
          {t(`expressions.controls.kinds.${control.kind}`)}
        </span>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="h-6 w-6 shrink-0 text-muted-foreground hover:text-destructive"
          aria-label={t('expressions.controls.remove', { name: control.name })}
          onClick={() =>
            void runControlCommand(
              buildRemoveExpressionControlCommand(target, control.id),
              'REMOVE_EXPRESSION_CONTROL',
            )
          }
        >
          <Trash2 className="h-3 w-3" />
        </Button>
      </div>
      <PropertyRow
        label={t('expressions.controls.valueLabel')}
        layout={['point', 'point3d', 'color'].includes(control.kind) ? 'stacked' : 'field'}
      >
        <ControlValueEditor control={control} layers={layers} onChange={save} />
      </PropertyRow>
    </div>
  )
}

function ExpressionControlsPanel({ item }: { item: TimelineItem }) {
  const { t } = useTranslation()
  const controls = useKeyframesStore((state) => state.keyframesByItemId[item.id]?.controls) ?? EMPTY_CONTROLS
  const compositionId = useCompositionNavigationStore((state) => state.activeCompositionId)
  const items = useItemsStore((state) => state.items)
  const layers = items.filter((candidate) => candidate.id !== item.id)
  const [newKind, setNewKind] = useState<ExpressionControlKind>('slider')
  const target: ExpressionControlTarget = { compositionId, itemId: item.id }

  const addControl = () => {
    const control = createExpressionControl(controls, newKind, t(`expressions.controls.kinds.${newKind}`))
    void runControlCommand(buildSetExpressionControlCommand(target, control), 'ADD_EXPRESSION_CONTROL')
  }

  return (
    <div data-testid="expression-controls-inspector">
      <PropertySection title={t('expressions.controls.title')} icon={SlidersHorizontal} defaultOpen>
        <div className="flex flex-col gap-1.5">
          {controls.length === 0 ? (
            <p className="text-[11px] text-muted-foreground">{t('expressions.controls.empty')}</p>
          ) : (
            controls.map((control) => (
              <ControlRow key={control.id} control={control} layers={layers} target={target} />
            ))
          )}
          <div className="flex flex-col gap-1.5">
            <Select
              value={newKind}
              onValueChange={(value) => {
                if (isExpressionControlKind(value)) setNewKind(value)
              }}
            >
              <SelectTrigger
                className="h-7 w-full min-w-0 text-xs [&>span]:truncate"
                aria-label={t('expressions.controls.kindLabel')}
                data-testid="expression-controls-kind"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {EXPRESSION_CONTROL_KINDS.map((kind) => (
                  <SelectItem key={kind} value={kind} className="text-xs">
                    {t(`expressions.controls.kinds.${kind}`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 w-full gap-1 px-2 text-xs"
              onClick={addControl}
              data-testid="expression-controls-add"
            >
              <Plus className="h-3 w-3 shrink-0" />
              <span className="truncate">{t('expressions.controls.add')}</span>
            </Button>
          </div>
        </div>
      </PropertySection>
    </div>
  )
}

/** Expression Controls of the selected layer; shown only when exactly one layer is selected. */
export function ExpressionControlsInspector({ items }: { items: readonly TimelineItem[] }) {
  const item = items.length === 1 ? items[0] : undefined
  return item ? <ExpressionControlsPanel item={item} /> : null
}
