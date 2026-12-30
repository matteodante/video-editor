import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowDown, ArrowUp, Plus, Trash2 } from 'lucide-react'
import { NumberSlider } from '../number-slider'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  MERGE_PATHS_MODES,
  OFFSET_LINE_JOINS,
  PATH_POINT_KINDS,
  REPEATER_COMPOSITE_ORDERS,
  SHAPE_MODIFIER_KINDS,
  addShapeModifier,
  moveShapeModifier,
  removeShapeModifier,
  toggleShapeModifier,
  updateShapeModifier,
  type ShapeModifierEntry,
  type ShapeModifierKind,
} from './types'

export interface ShapeModifierInspectorProps {
  readonly modifiers: readonly ShapeModifierEntry[]
  readonly onModifiersChange: (next: ShapeModifierEntry[], preview?: boolean) => void
  readonly disabled?: boolean
}

const formatDecimal = (value: number) => value.toFixed(1)

function SliderRow({
  label,
  value,
  min,
  max,
  step = 1,
  suffix = '',
  testId,
  disabled,
  onChange,
}: {
  readonly label: string
  readonly value: number
  readonly min: number
  readonly max: number
  readonly step?: number
  readonly suffix?: string
  readonly testId: string
  readonly disabled?: boolean
  readonly onChange: (value: number, preview?: boolean) => void
}) {
  return (
    <NumberSlider
      id={testId}
      railId={testId}
      label={label}
      value={value}
      min={min}
      max={max}
      step={step}
      unit={suffix}
      format={Number.isInteger(step) ? undefined : formatDecimal}
      disabled={disabled}
      onChange={onChange}
    />
  )
}

function SegmentedChoice<T extends string>({
  label,
  value,
  options,
  labelFor,
  testIdPrefix,
  disabled,
  onChange,
}: {
  readonly label: string
  readonly value: T
  readonly options: readonly T[]
  readonly labelFor: (option: T) => string
  readonly testIdPrefix: string
  readonly disabled?: boolean
  readonly onChange: (option: T) => void
}) {
  return (
    <div className="space-y-1">
      <Label className="text-[10px] text-muted-foreground">{label}</Label>
      <div className="flex flex-wrap gap-1">
        {options.map((option) => (
          <Button
            key={option}
            type="button"
            size="sm"
            variant={value === option ? 'secondary' : 'outline'}
            className="h-6 px-2 text-[10px]"
            data-testid={`${testIdPrefix}-${option}`}
            disabled={disabled}
            aria-pressed={value === option}
            onClick={() => onChange(option)}
          >
            {labelFor(option)}
          </Button>
        ))}
      </div>
    </div>
  )
}

export function ShapeModifierInspector({
  modifiers,
  onModifiersChange,
  disabled = false,
}: ShapeModifierInspectorProps) {
  const { t } = useTranslation()
  const [addMenuOpen, setAddMenuOpen] = useState(false)

  const handleAddModifier = (kind: ShapeModifierKind) => {
    const nextId = `${kind}-${modifiers.length + 1}-${Date.now()}`
    onModifiersChange(addShapeModifier(modifiers, kind, nextId))
    setAddMenuOpen(false)
  }

  return (
    <div className="space-y-3" data-testid="shape-modifier-inspector">
      <div className="space-y-2">
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="min-h-7 h-auto w-full gap-1 whitespace-normal px-2 text-[11px]"
          data-testid="add-shape-modifier-trigger"
          disabled={disabled}
          aria-expanded={addMenuOpen}
          onClick={() => setAddMenuOpen((open) => !open)}
        >
          <Plus className="h-3 w-3" />
          {t('shapes.modifiers.add')}
        </Button>
        {addMenuOpen && (
          <div
            className="grid grid-cols-1 gap-1 rounded-md border border-border/60 bg-background/80 p-1.5"
            data-testid="add-shape-modifier-menu"
          >
            {SHAPE_MODIFIER_KINDS.map((kind) => (
              <Button
                key={kind}
                type="button"
                size="sm"
                variant="ghost"
                className="h-auto min-h-7 justify-start whitespace-normal px-2 text-[11px]"
                data-testid={`add-modifier-${kind}`}
                disabled={disabled}
                onClick={() => handleAddModifier(kind)}
              >
                <Plus className="mr-1 h-2.5 w-2.5" />
                {t(`shapes.modifiers.kinds.${kind}`)}
              </Button>
            ))}
          </div>
        )}
      </div>

      {/* Modifier Stack Cards */}
      {modifiers.length === 0 ? (
        <div
          className="rounded-md border border-dashed border-border/60 px-3 py-4 text-center text-[11px] text-muted-foreground"
          data-testid="shape-modifiers-empty"
        >
          {t('shapes.modifiers.empty')}
        </div>
      ) : (
        <div className="space-y-2" data-testid="shape-modifiers-list">
          {modifiers.map((entry, index) => (
            <div
              key={entry.id}
              data-testid={`shape-modifier-card-${entry.kind}`}
              className="space-y-2 rounded-md border border-border/60 bg-background/50 p-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Switch
                    data-testid={`modifier-toggle-${entry.id}`}
                    checked={entry.enabled}
                    disabled={disabled}
                    aria-label={t('shapes.modifiers.toggle')}
                    onCheckedChange={(checked) =>
                      onModifiersChange(toggleShapeModifier(modifiers, entry.id, checked))
                    }
                  />
                  <span className="text-xs font-medium text-foreground">
                    {t(`shapes.modifiers.kinds.${entry.kind}`)}
                  </span>
                </div>
                <div className="flex items-center gap-0.5">
                  <Button
                    type="button"
                    size="icon"
                    variant="ghost"
                    className="h-6 w-6"
                    data-testid={`modifier-move-up-${entry.id}`}
                    aria-label={t('shapes.modifiers.moveUp')}
                    disabled={disabled || index === 0}
                    onClick={() => onModifiersChange(moveShapeModifier(modifiers, entry.id, 'up'))}
                  >
                    <ArrowUp className="h-3 w-3" />
                  </Button>
                  <Button
                    type="button"
                    size="icon"
                    variant="ghost"
                    className="h-6 w-6"
                    data-testid={`modifier-move-down-${entry.id}`}
                    aria-label={t('shapes.modifiers.moveDown')}
                    disabled={disabled || index === modifiers.length - 1}
                    onClick={() =>
                      onModifiersChange(moveShapeModifier(modifiers, entry.id, 'down'))
                    }
                  >
                    <ArrowDown className="h-3 w-3" />
                  </Button>
                  <Button
                    type="button"
                    size="icon"
                    variant="ghost"
                    className="h-6 w-6 text-destructive hover:text-destructive"
                    data-testid={`modifier-remove-${entry.id}`}
                    aria-label={t('shapes.modifiers.remove')}
                    disabled={disabled}
                    onClick={() => onModifiersChange(removeShapeModifier(modifiers, entry.id))}
                  >
                    <Trash2 className="h-3 w-3" />
                  </Button>
                </div>
              </div>

              {entry.kind === 'repeater' && (
                <div className="space-y-2 pt-1">
                  <SliderRow
                    label={t('shapes.repeater.copies')}
                    value={entry.copies}
                    min={1}
                    max={64}
                    step={1}
                    testId={`repeater-copies-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(copies, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, copies })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.repeater.offset')}
                    value={entry.offset}
                    min={-16}
                    max={16}
                    step={0.1}
                    testId={`repeater-offset-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(offset, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, offset })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.repeater.positionX')}
                    value={entry.position[0]}
                    min={-500}
                    max={500}
                    step={1}
                    suffix="px"
                    testId={`repeater-pos-x-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(x, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          position: [x, entry.position[1]],
                        })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.repeater.positionY')}
                    value={entry.position[1]}
                    min={-500}
                    max={500}
                    step={1}
                    suffix="px"
                    testId={`repeater-pos-y-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(y, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          position: [entry.position[0], y],
                        })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.repeater.scale')}
                    value={entry.scale[0]}
                    min={10}
                    max={200}
                    step={0.5}
                    suffix="%"
                    testId={`repeater-scale-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(s, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          scale: [s, s],
                        })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.repeater.rotation')}
                    value={entry.rotation}
                    min={-180}
                    max={180}
                    step={0.5}
                    suffix="°"
                    testId={`repeater-rotation-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(rotation, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, rotation })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.repeater.startOpacity')}
                    value={entry.startOpacity}
                    min={0}
                    max={100}
                    step={1}
                    suffix="%"
                    testId={`repeater-start-opacity-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(startOpacity, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          startOpacity,
                        })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.repeater.endOpacity')}
                    value={entry.endOpacity}
                    min={0}
                    max={100}
                    step={1}
                    suffix="%"
                    testId={`repeater-end-opacity-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(endOpacity, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, endOpacity })),
                        preview,
                      )
                    }
                  />
                  <SegmentedChoice
                    label={t('shapes.repeater.composite')}
                    value={entry.composite}
                    options={REPEATER_COMPOSITE_ORDERS}
                    labelFor={(opt) => t(`shapes.repeater.composites.${opt}`)}
                    testIdPrefix={`repeater-composite-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(composite) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, composite })),
                      )
                    }
                  />
                </div>
              )}

              {entry.kind === 'wigglePaths' && (
                <div className="space-y-2 pt-1">
                  <SliderRow
                    label={t('shapes.wigglePaths.size')}
                    value={entry.size}
                    min={0}
                    max={100}
                    step={0.5}
                    suffix="px"
                    testId={`wiggle-size-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(size, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, size })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.wigglePaths.detail')}
                    value={entry.detail}
                    min={0}
                    max={100}
                    step={1}
                    testId={`wiggle-detail-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(detail, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, detail })),
                        preview,
                      )
                    }
                  />
                  <SegmentedChoice
                    label={t('shapes.common.points')}
                    value={entry.points}
                    options={PATH_POINT_KINDS}
                    labelFor={(opt) => t(`shapes.common.pointKinds.${opt}`)}
                    testIdPrefix={`wiggle-points-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(points) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, points })),
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.wigglePaths.wigglesPerSecond')}
                    value={entry.wigglesPerSecond}
                    min={0}
                    max={30}
                    step={0.5}
                    suffix="Hz"
                    testId={`wiggle-freq-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(wigglesPerSecond, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          wigglesPerSecond,
                        })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.wigglePaths.correlation')}
                    value={entry.correlation}
                    min={0}
                    max={100}
                    step={1}
                    suffix="%"
                    testId={`wiggle-correlation-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(correlation, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, correlation })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.wigglePaths.temporalPhase')}
                    value={entry.temporalPhase}
                    min={-360}
                    max={360}
                    step={1}
                    suffix="°"
                    testId={`wiggle-temporal-phase-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(temporalPhase, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          temporalPhase,
                        })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.wigglePaths.spatialPhase')}
                    value={entry.spatialPhase}
                    min={-360}
                    max={360}
                    step={1}
                    suffix="°"
                    testId={`wiggle-spatial-phase-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(spatialPhase, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          spatialPhase,
                        })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.wigglePaths.seed')}
                    value={entry.seed}
                    min={0}
                    max={9999}
                    step={1}
                    testId={`wiggle-seed-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(seed, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, seed })),
                        preview,
                      )
                    }
                  />
                </div>
              )}

              {entry.kind === 'zigZag' && (
                <div className="space-y-2 pt-1">
                  <SliderRow
                    label={t('shapes.zigZag.size')}
                    value={entry.size}
                    min={0}
                    max={100}
                    step={0.5}
                    suffix="px"
                    testId={`zigzag-size-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(size, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, size })),
                        preview,
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.zigZag.ridgesPerSegment')}
                    value={entry.ridgesPerSegment}
                    min={0}
                    max={40}
                    step={1}
                    testId={`zigzag-ridges-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(ridgesPerSegment, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({
                          ...entry,
                          ridgesPerSegment,
                        })),
                        preview,
                      )
                    }
                  />
                  <SegmentedChoice
                    label={t('shapes.common.points')}
                    value={entry.points}
                    options={PATH_POINT_KINDS}
                    labelFor={(opt) => t(`shapes.common.pointKinds.${opt}`)}
                    testIdPrefix={`zigzag-points-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(points) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, points })),
                      )
                    }
                  />
                </div>
              )}

              {entry.kind === 'roundCorners' && (
                <div className="space-y-2 pt-1">
                  <SliderRow
                    label={t('shapes.roundCorners.radius')}
                    value={entry.radius}
                    min={0}
                    max={250}
                    step={0.5}
                    suffix="px"
                    testId={`round-corners-radius-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(radius, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, radius })),
                        preview,
                      )
                    }
                  />
                </div>
              )}

              {entry.kind === 'offsetPaths' && (
                <div className="space-y-2 pt-1">
                  <SliderRow
                    label={t('shapes.offsetPaths.amount')}
                    value={entry.amount}
                    min={-200}
                    max={200}
                    step={0.5}
                    suffix="px"
                    testId={`offset-amount-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(amount, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, amount })),
                        preview,
                      )
                    }
                  />
                  <SegmentedChoice
                    label={t('shapes.offsetPaths.lineJoin')}
                    value={entry.lineJoin}
                    options={OFFSET_LINE_JOINS}
                    labelFor={(opt) => t(`shapes.offsetPaths.joins.${opt}`)}
                    testIdPrefix={`offset-join-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(lineJoin) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, lineJoin })),
                      )
                    }
                  />
                  <SliderRow
                    label={t('shapes.offsetPaths.miterLimit')}
                    value={entry.miterLimit}
                    min={1}
                    max={20}
                    step={0.5}
                    testId={`offset-miter-limit-${entry.id}`}
                    disabled={disabled || !entry.enabled || entry.lineJoin !== 'miter'}
                    onChange={(miterLimit, preview) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, miterLimit })),
                        preview,
                      )
                    }
                  />
                </div>
              )}

              {entry.kind === 'mergePaths' && (
                <div className="space-y-2 pt-1">
                  <SegmentedChoice
                    label={t('shapes.mergePaths.mode')}
                    value={entry.mode}
                    options={MERGE_PATHS_MODES}
                    labelFor={(opt) => t(`shapes.mergePaths.modes.${opt}`)}
                    testIdPrefix={`merge-mode-${entry.id}`}
                    disabled={disabled || !entry.enabled}
                    onChange={(mode) =>
                      onModifiersChange(
                        updateShapeModifier(modifiers, entry.id, () => ({ ...entry, mode })),
                      )
                    }
                  />
                </div>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
