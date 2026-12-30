import { useEffect, useRef, useMemo, useState } from 'react'
import { RotateCcw, SlidersHorizontal } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import type {
  CompositionControlDefinition,
  CompositionControlValue,
} from '@/types/composition-controls'
import type { CompositionItem, TimelineItem } from '@/types/timeline'
import {
  setCompositionControlOverride,
  useCompositionsStore,
} from '@/features/editor/deps/timeline-store'
import {
  getCompositionControlSourceValue,
  normalizeCompositionControlValue,
  sameCompositionControlValue,
} from '@/shared/utils/composition-controls'
import { ColorPicker, NumberInput, PropertyRow, PropertySection } from '../components'
import { CompositionControlKindIcon } from '../composition-control-labels'

const EMPTY_CONTROLS: CompositionControlDefinition[] = []
const AXES = ['x', 'y', 'z'] as const

function TextControlInput({
  value,
  onCommit,
  label,
  testId,
}: {
  value: string
  onCommit: (value: string) => void
  label: string
  testId: string
}) {
  const cancelingRef = useRef(false)
  const [draft, setDraft] = useState(value)
  useEffect(() => setDraft(value), [value])
  return (
    <Input
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => {
        if (!cancelingRef.current && draft !== value) onCommit(draft)
        cancelingRef.current = false
      }}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.currentTarget.blur()
        if (event.key === 'Escape') {
          event.stopPropagation()
          cancelingRef.current = true
          setDraft(value)
          event.currentTarget.blur()
        }
      }}
      className="h-7 text-xs"
      aria-label={label}
      data-testid={testId}
    />
  )
}

/** The input a control's kind takes; commits a value of that kind. */
function ControlValueInput({
  control,
  value,
  onCommit,
}: {
  control: CompositionControlDefinition
  value: CompositionControlValue
  onCommit: (value: CompositionControlValue) => void
}) {
  const { t } = useTranslation()
  const testId = `composition-control-input-${control.id}`
  switch (control.kind) {
    case 'text':
      return (
        <TextControlInput
          value={typeof value === 'string' ? value : ''}
          label={control.name}
          onCommit={onCommit}
          testId={testId}
        />
      )
    case 'color':
      return (
        <div data-testid={testId}>
          <ColorPicker
            color={typeof value === 'string' ? value : '#000000'}
            onChange={onCommit}
            ariaLabel={control.name}
          />
        </div>
      )
    case 'slider':
    case 'angle':
      return (
        <div data-testid={testId}>
          <NumberInput
            aria-label={control.name}
            className="min-w-0!"
            value={typeof value === 'number' ? value : 0}
            onChange={onCommit}
            unit={control.kind === 'angle' ? '°' : undefined}
            step={control.kind === 'angle' ? 1 : 0.1}
          />
        </div>
      )
    case 'checkbox':
      return (
        <Switch
          checked={value === true}
          onCheckedChange={(checked) => onCommit(checked)}
          aria-label={control.name}
          data-testid={testId}
        />
      )
    case 'point':
    case 'point3d': {
      const size = control.kind === 'point' ? 2 : 3
      const point = Array.isArray(value) && value.length === size ? value : new Array<number>(size).fill(0)
      return (
        <div className="flex min-w-0 flex-wrap gap-1" data-testid={testId}>
          {point.map((coordinate, index) => (
            <div key={AXES[index]} className="min-w-0 flex-1 basis-16" data-testid={`${testId}-${AXES[index]}`}>
              <NumberInput
                value={coordinate}
                className="min-w-0!"
                aria-label={`${control.name} ${t(`templates.controls.axes.${AXES[index]}`)}`}
                label={t(`templates.controls.axes.${AXES[index]}`)}
                onChange={(next) => onCommit(point.map((current, i) => (i === index ? next : current)))}
              />
            </div>
          ))}
        </div>
      )
    }
  }
}

function CompositionOverrideRow({
  control,
  value,
  isOverridden,
  onCommit,
  onReset,
}: {
  control: CompositionControlDefinition
  value: CompositionControlValue
  isOverridden: boolean
  onCommit: (value: CompositionControlValue) => void
  onReset: () => void
}) {
  const { t } = useTranslation()
  const resetLabel = t('templates.controls.reset', { name: control.name })
  // Inputs commit on close and blur too: only a changed value of the control's kind reaches the session.
  const commit = (next: CompositionControlValue) => {
    const normalized = normalizeCompositionControlValue(control.kind, next)
    if (normalized !== null && !sameCompositionControlValue(normalized, value)) onCommit(normalized)
  }

  return (
    <PropertyRow
      label={control.name}
      layout={['point', 'point3d', 'color'].includes(control.kind) ? 'stacked' : 'field'}
    >
      <div
        className="flex min-w-0 flex-1 items-center gap-1"
        data-testid={`composition-control-override-${control.id}`}
      >
        <span
          className={
            isOverridden ? 'h-1.5 w-1.5 shrink-0 rounded-full bg-primary' : 'h-1.5 w-1.5 shrink-0'
          }
          aria-label={isOverridden ? t('templates.controls.overridden', { name: control.name }) : undefined}
          aria-hidden={isOverridden ? undefined : true}
        />
        <CompositionControlKindIcon kind={control.kind} />
        <div className="min-w-0 flex-1">
          <ControlValueInput control={control} value={value} onCommit={commit} />
        </div>
        {isOverridden && (
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="h-7 w-7 shrink-0 text-muted-foreground"
            onClick={onReset}
            title={resetLabel}
            aria-label={resetLabel}
            data-testid={`composition-control-reset-${control.id}`}
          >
            <RotateCcw className="h-3.5 w-3.5" />
          </Button>
        )}
      </div>
    </PropertyRow>
  )
}

export function CompositionControlsSection({ items }: { items: TimelineItem[] }) {
  const { t } = useTranslation()
  const compositionItem =
    items.length === 1 && items[0]?.type === 'composition' ? (items[0] as CompositionItem) : null
  const composition = useCompositionsStore((state) =>
    compositionItem ? state.compositionById[compositionItem.compositionId] : undefined,
  )
  const controls = composition?.compositionControls?.controls ?? EMPTY_CONTROLS

  const sourceValueById = useMemo(
    () =>
      new Map(
        controls.map((control) => [
          control.id,
          getCompositionControlSourceValue(
            { items: composition?.items ?? [], keyframes: composition?.keyframes },
            control,
          ),
        ]),
      ),
    [composition?.items, composition?.keyframes, controls],
  )

  if (!compositionItem || controls.length === 0) return null
  const overrides = compositionItem.compositionControlOverrides ?? {}

  return (
    <PropertySection
      title={t('templates.controls.instanceTitle')}
      icon={SlidersHorizontal}
      defaultOpen
    >
      <div data-testid="composition-controls-instance">
        <p className="px-1 pb-2 text-[11px] leading-snug text-muted-foreground">
          {t('templates.controls.instanceHint')}
        </p>
        {controls.map((control) => {
          const sourceValue = sourceValueById.get(control.id) ?? control.defaultValue
          const isOverridden = Object.prototype.hasOwnProperty.call(overrides, control.id)
          const value =
            (isOverridden ? normalizeCompositionControlValue(control.kind, overrides[control.id]) : null) ??
            sourceValue
          return (
            <CompositionOverrideRow
              key={control.id}
              control={control}
              value={value}
              isOverridden={isOverridden}
              onCommit={(next) => void setCompositionControlOverride(compositionItem.id, control.id, next)}
              onReset={() => void setCompositionControlOverride(compositionItem.id, control.id, null)}
            />
          )
        })}
      </div>
    </PropertySection>
  )
}
