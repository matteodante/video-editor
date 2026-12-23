import { memo, useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import {
  ArrowDown,
  ArrowUp,
  Eye,
  EyeOff,
  Plus,
  RotateCcw,
  Spline,
  Trash2,
  X,
} from 'lucide-react'
import type { AnimatableProperty } from '@/types/keyframe'
import type { TextItem } from '@/types/timeline'
import type {
  TextAnimator,
  TextAnimatorPropertyKey,
  TextPath,
  TextRangeSelector,
  TextRangeShape,
  TextRangeUnits,
  TextSelector,
  TextSelectorBasis,
  TextSelectorMode,
  TextWigglySelector,
} from '@/types/text-animator'
import { cn } from '@/shared/ui/cn'
import { PropertyGroupHeader, SliderInput } from '@/shared/ui/property-controls'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { KeyframeToggle } from '@/features/editor/deps/keyframes'
import { removeKeyframesForProperty } from '@/features/editor/deps/timeline-store'
import { updateClipsTogether } from '@/studio/presets/batch-update'
import {
  ANIMATOR_PROPERTY_KEYS,
  RANGE_SHAPES,
  RANGE_UNITS,
  SELECTOR_BASES,
  SELECTOR_MODES,
  addAnimatorProperty,
  applyChangedFields,
  collectAnimatorKeyframeProperties,
  createDefaultRangeSelector,
  createDefaultTextAnimator,
  createDefaultTextPath,
  createDefaultWigglySelector,
  insertTextPathMidpoint,
  moveAnimatorInList,
  removeAnimatorProperty,
  textAnimatorPropertyKey,
  textSelectorParamKey,
  updateSelectorInAnimator,
} from './text-animator-model'

interface TextAnimatorPanelProps {
  items: TextItem[]
}

export const TextAnimatorPanel = memo(function TextAnimatorPanel({
  items,
}: TextAnimatorPanelProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const itemIds = useMemo(() => items.map((item) => item.id), [items])
  const animators = primary?.textAnimators ?? []
  const textPath = primary?.textPath

  // Every selected text keeps its own animators: a change made on the first one's card is applied
  // to the animator in the same place of each of the others.
  const changeAnimators = useCallback(
    (change: (own: TextAnimator[]) => TextAnimator[]) => {
      updateClipsTogether(
        'UPDATE_TEXT_ANIMATORS',
        items.map((item) => {
          const next = change(item.textAnimators ?? [])
          return { id: item.id, updates: { textAnimators: next.length > 0 ? next : undefined } }
        }),
      )
    },
    [items],
  )

  const commitTextPath = useCallback(
    (next: TextPath | undefined) => {
      updateClipsTogether(
        'UPDATE_TEXT_PATH',
        items.map((item) => ({
          id: item.id,
          updates: {
            textPath:
              next && textPath && item.textPath
                ? applyChangedFields(item.textPath, textPath, next)
                : next,
          },
        })),
      )
    },
    [items, textPath],
  )

  const handleAddAnimator = useCallback(() => {
    changeAnimators((own) => [
      ...own,
      createDefaultTextAnimator(own, t('textAnimator.defaultName', { index: own.length + 1 })),
    ])
  }, [changeAnimators, t])

  const handleRemoveAnimator = useCallback(
    (index: number) => {
      for (const item of items) {
        const own = item.textAnimators?.[index]
        if (!own) continue
        for (const prop of collectAnimatorKeyframeProperties(own)) {
          removeKeyframesForProperty(item.id, prop as AnimatableProperty)
        }
      }
      changeAnimators((own) => own.filter((_, i) => i !== index))
    },
    [changeAnimators, items],
  )

  const handleMoveAnimator = useCallback(
    (index: number, dir: -1 | 1) => {
      changeAnimators((own) => moveAnimatorInList(own, index, dir))
    },
    [changeAnimators],
  )

  const handleReplaceAnimator = useCallback(
    (index: number, before: TextAnimator, updated: TextAnimator) => {
      changeAnimators((own) =>
        own.map((a, i) => (i === index ? applyChangedFields(a, before, updated) : a)),
      )
    },
    [changeAnimators],
  )

  const handleTogglePath = useCallback(() => {
    if (textPath) {
      for (const id of itemIds) {
        removeKeyframesForProperty(id, 'textPathFirstMargin')
        removeKeyframesForProperty(id, 'textPathLastMargin')
      }
      commitTextPath(undefined)
    } else {
      commitTextPath(createDefaultTextPath())
    }
  }, [commitTextPath, itemIds, textPath])

  if (!primary) return null

  return (
    <div className="flex flex-col gap-3 pt-2 border-t border-border/50">
      {/* Stackable Text Animators */}
      <div className="flex flex-col gap-1.5">
        <div className="flex items-center justify-between gap-2">
          <PropertyGroupHeader>{t('textAnimator.sectionTitle')}</PropertyGroupHeader>
          <button
            type="button"
            onClick={handleAddAnimator}
            className="inline-flex items-center gap-1 rounded-md border border-border/70 bg-secondary/40 px-2 py-0.5 text-[10px] font-medium text-foreground hover:bg-secondary/70"
          >
            <Plus className="h-3 w-3" />
            {t('textAnimator.addAnimator')}
          </button>
        </div>
        <p className="text-[10px] leading-snug text-muted-foreground/75">
          {t('textAnimator.hint')}
        </p>

        {animators.length === 0 ? (
          <div className="rounded-md border border-dashed border-border/60 px-2.5 py-2 text-[10px] text-muted-foreground">
            {t('textAnimator.empty')}
          </div>
        ) : (
          <div className="flex flex-col gap-2">
            {animators.map((animator, idx) => (
              <AnimatorCard
                key={animator.id}
                animator={animator}
                index={idx}
                total={animators.length}
                itemIds={itemIds}
                onChange={(updated) => handleReplaceAnimator(idx, animator, updated)}
                onMove={(dir) => handleMoveAnimator(idx, dir)}
                onRemove={() => handleRemoveAnimator(idx)}
              />
            ))}
          </div>
        )}
      </div>

      {/* Text on Path */}
      <div className="flex flex-col gap-1.5 pt-2 border-t border-border/50">
        <div className="flex items-center justify-between gap-2">
          <PropertyGroupHeader>{t('textAnimator.path.sectionTitle')}</PropertyGroupHeader>
          <button
            type="button"
            onClick={handleTogglePath}
            aria-pressed={Boolean(textPath)}
            className={cn(
              'inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-[10px] font-medium',
              textPath
                ? 'border-primary/60 bg-primary/15 text-foreground'
                : 'border-border/70 bg-secondary/40 text-muted-foreground hover:text-foreground',
            )}
          >
            <Spline className="h-3 w-3" />
            {textPath ? t('textAnimator.path.disable') : t('textAnimator.path.enable')}
          </button>
        </div>

        {textPath && (
          <div className="flex flex-col gap-2 rounded-md border border-border/60 bg-secondary/20 p-2">
            <p className="text-[10px] leading-snug text-muted-foreground/80">
              {t('textAnimator.path.hint')}
            </p>
            <div className="flex flex-wrap gap-1">
              <button
                type="button"
                onClick={() => commitTextPath(insertTextPathMidpoint(textPath))}
                className="inline-flex items-center gap-1 rounded border border-border/60 px-1.5 py-0.5 text-[10px] text-foreground hover:bg-secondary/50"
              >
                <Plus className="h-2.5 w-2.5" />
                {t('textAnimator.path.addPoint')}
              </button>
              <button
                type="button"
                onClick={() => commitTextPath(createDefaultTextPath())}
                className="inline-flex items-center gap-1 rounded border border-border/60 px-1.5 py-0.5 text-[10px] text-muted-foreground hover:bg-secondary/50 hover:text-foreground"
              >
                <RotateCcw className="h-2.5 w-2.5" />
                {t('textAnimator.path.reset')}
              </button>
            </div>

            <div className="grid grid-cols-2 gap-1.5">
              {(
                [
                  ['perpendicular', 'textAnimator.path.perpendicular'],
                  ['reversed', 'textAnimator.path.reversed'],
                  ['forceAlignment', 'textAnimator.path.forceAlignment'],
                  ['closed', 'textAnimator.path.closed'],
                ] as const
              ).map(([field, labelKey]) => (
                <label
                  key={field}
                  className="flex items-center gap-1.5 text-[10px] text-foreground cursor-pointer select-none"
                >
                  <input
                    type="checkbox"
                    checked={textPath[field]}
                    onChange={(e) => commitTextPath({ ...textPath, [field]: e.target.checked })}
                    className="h-3 w-3 rounded border-border accent-primary"
                  />
                  <span className="truncate">{t(labelKey)}</span>
                </label>
              ))}
            </div>

            <div className="flex items-center gap-1">
              <SliderInput
                label={t('textAnimator.path.firstMargin')}
                value={textPath.firstMargin}
                min={-400}
                max={800}
                step={1}
                unit="px"
                onChange={(v) => commitTextPath({ ...textPath, firstMargin: v })}
                className="flex-1 min-w-0"
              />
              <KeyframeToggle
                itemIds={itemIds}
                property="textPathFirstMargin"
                currentValue={textPath.firstMargin}
              />
            </div>

            <div className="flex items-center gap-1">
              <SliderInput
                label={t('textAnimator.path.lastMargin')}
                value={textPath.lastMargin}
                min={-400}
                max={800}
                step={1}
                unit="px"
                onChange={(v) => commitTextPath({ ...textPath, lastMargin: v })}
                className="flex-1 min-w-0"
              />
              <KeyframeToggle
                itemIds={itemIds}
                property="textPathLastMargin"
                currentValue={textPath.lastMargin}
              />
            </div>
          </div>
        )}
      </div>
    </div>
  )
})

interface AnimatorCardProps {
  animator: TextAnimator
  index: number
  total: number
  itemIds: string[]
  onChange: (next: TextAnimator) => void
  onMove: (direction: -1 | 1) => void
  onRemove: () => void
}

const AnimatorCard = memo(function AnimatorCard({
  animator,
  index,
  total,
  itemIds,
  onChange,
  onMove,
  onRemove,
}: AnimatorCardProps) {
  const { t } = useTranslation()
  const missingProps = ANIMATOR_PROPERTY_KEYS.filter(
    (key) => animator.properties[key] === undefined,
  )
  const activeProps = ANIMATOR_PROPERTY_KEYS.filter(
    (key) => animator.properties[key] !== undefined,
  )

  const handleAddSelector = (kind: 'range' | 'wiggly') => {
    const existingIds = animator.selectors.map((s) => s.id)
    const nextSel =
      kind === 'range'
        ? createDefaultRangeSelector(existingIds)
        : createDefaultWigglySelector(existingIds)
    onChange({
      ...animator,
      selectors: [...animator.selectors, nextSel],
    })
  }

  const handleRemoveSelector = (selectorId: string) => {
    onChange({
      ...animator,
      selectors: animator.selectors.filter((s) => s.id !== selectorId),
    })
  }

  return (
    <div
      className={cn(
        'flex flex-col gap-2 rounded-md border border-border/60 bg-secondary/20 p-2',
        !animator.enabled && 'opacity-60',
      )}
    >
      {/* Header */}
      <div className="flex items-center gap-1">
        <button
          type="button"
          onClick={() => onChange({ ...animator, enabled: !animator.enabled })}
          aria-label={animator.enabled ? t('textAnimator.disable') : t('textAnimator.enable')}
          className="rounded p-0.5 text-muted-foreground hover:bg-secondary/60 hover:text-foreground"
        >
          {animator.enabled ? <Eye className="h-3.5 w-3.5" /> : <EyeOff className="h-3.5 w-3.5" />}
        </button>
        <input
          type="text"
          value={animator.name}
          onChange={(e) => onChange({ ...animator, name: e.target.value })}
          className="flex-1 min-w-0 rounded bg-transparent px-1 py-0.5 text-[11px] font-medium text-foreground focus:bg-background/60 focus:outline-none"
        />
        <button
          type="button"
          disabled={index === 0}
          onClick={() => onMove(-1)}
          aria-label={t('textAnimator.moveUp')}
          className="rounded p-0.5 text-muted-foreground hover:bg-secondary/60 hover:text-foreground disabled:opacity-30"
        >
          <ArrowUp className="h-3 w-3" />
        </button>
        <button
          type="button"
          disabled={index === total - 1}
          onClick={() => onMove(1)}
          aria-label={t('textAnimator.moveDown')}
          className="rounded p-0.5 text-muted-foreground hover:bg-secondary/60 hover:text-foreground disabled:opacity-30"
        >
          <ArrowDown className="h-3 w-3" />
        </button>
        <button
          type="button"
          onClick={onRemove}
          aria-label={t('textAnimator.removeAnimator')}
          className="rounded p-0.5 text-muted-foreground hover:bg-destructive/20 hover:text-destructive"
        >
          <Trash2 className="h-3 w-3" />
        </button>
      </div>

      {/* Properties */}
      <div className="flex flex-col gap-1.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
            {t('textAnimator.propertiesHeading')}
          </span>
          {missingProps.length > 0 && (
            <Select
              value=""
              onValueChange={(val) =>
                onChange(addAnimatorProperty(animator, val as TextAnimatorPropertyKey))
              }
            >
              <SelectTrigger className="h-5 w-auto gap-1 px-1.5 text-[10px]">
                <SelectValue placeholder={`+ ${t('textAnimator.addProperty')}`} />
              </SelectTrigger>
              <SelectContent>
                {missingProps.map((prop) => (
                  <SelectItem key={prop} value={prop} className="text-[11px]">
                    {t(`textAnimator.properties.${prop}`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
        </div>

        {activeProps.map((propKey) => (
          <AnimatorPropertyControl
            key={propKey}
            animator={animator}
            propKey={propKey}
            itemIds={itemIds}
            onChange={onChange}
            onRemove={() => onChange(removeAnimatorProperty(animator, propKey))}
          />
        ))}
      </div>

      {/* Selectors */}
      <div className="flex flex-col gap-1.5 pt-1 border-t border-border/40">
        <div className="flex items-center justify-between gap-1">
          <span className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
            {t('textAnimator.selectorsHeading')}
          </span>
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => handleAddSelector('range')}
              className="rounded border border-border/60 px-1.5 py-0.5 text-[9px] text-foreground hover:bg-secondary/60"
            >
              + {t('textAnimator.addRangeSelector')}
            </button>
            <button
              type="button"
              onClick={() => handleAddSelector('wiggly')}
              className="rounded border border-border/60 px-1.5 py-0.5 text-[9px] text-foreground hover:bg-secondary/60"
            >
              + {t('textAnimator.addWigglySelector')}
            </button>
          </div>
        </div>

        {animator.selectors.map((sel, selIdx) => (
          <SelectorCard
            key={sel.id}
            animatorId={animator.id}
            selector={sel}
            index={selIdx}
            itemIds={itemIds}
            onChange={(updatedSel) =>
              onChange(updateSelectorInAnimator(animator, sel.id, () => updatedSel))
            }
            onRemove={() => handleRemoveSelector(sel.id)}
          />
        ))}
      </div>
    </div>
  )
})

interface AnimatorPropertyControlProps {
  animator: TextAnimator
  propKey: TextAnimatorPropertyKey
  itemIds: string[]
  onChange: (next: TextAnimator) => void
  onRemove: () => void
}

function AnimatorPropertyControl({
  animator,
  propKey,
  itemIds,
  onChange,
  onRemove,
}: AnimatorPropertyControlProps) {
  const { t } = useTranslation()
  const props = animator.properties

  const setProp = <K extends TextAnimatorPropertyKey>(
    key: K,
    value: NonNullable<TextAnimator['properties'][K]>,
  ) => {
    onChange({
      ...animator,
      properties: { ...props, [key]: value },
    })
  }

  const removeButton = (
    <button
      type="button"
      onClick={onRemove}
      aria-label={t('textAnimator.removeProperty')}
      className="rounded p-0.5 text-muted-foreground hover:bg-secondary/60 hover:text-foreground"
    >
      <X className="h-2.5 w-2.5" />
    </button>
  )

  if (propKey === 'position' && props.position) {
    const [px, py] = props.position
    return (
      <div className="flex flex-col gap-1">
        <div className="flex items-center gap-1">
          <SliderInput
            label={t('textAnimator.properties.positionX')}
            value={px}
            min={-400}
            max={400}
            step={1}
            unit="px"
            onChange={(v) => setProp('position', [v, py])}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textAnimatorPropertyKey(animator.id, 'positionX')}
            currentValue={px}
          />
          {removeButton}
        </div>
        <div className="flex items-center gap-1">
          <SliderInput
            label={t('textAnimator.properties.positionY')}
            value={py}
            min={-400}
            max={400}
            step={1}
            unit="px"
            onChange={(v) => setProp('position', [px, v])}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textAnimatorPropertyKey(animator.id, 'positionY')}
            currentValue={py}
          />
        </div>
      </div>
    )
  }

  if (propKey === 'scale' && props.scale) {
    const [sx, sy] = props.scale
    return (
      <div className="flex flex-col gap-1">
        <div className="flex items-center gap-1">
          <SliderInput
            label={t('textAnimator.properties.scaleX')}
            value={sx}
            min={0}
            max={400}
            step={1}
            unit="%"
            onChange={(v) => setProp('scale', [v, sy])}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textAnimatorPropertyKey(animator.id, 'scaleX')}
            currentValue={sx}
          />
          {removeButton}
        </div>
        <div className="flex items-center gap-1">
          <SliderInput
            label={t('textAnimator.properties.scaleY')}
            value={sy}
            min={0}
            max={400}
            step={1}
            unit="%"
            onChange={(v) => setProp('scale', [sx, v])}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textAnimatorPropertyKey(animator.id, 'scaleY')}
            currentValue={sy}
          />
        </div>
      </div>
    )
  }

  if ((propKey === 'fillColor' || propKey === 'strokeColor') && typeof props[propKey] === 'string') {
    const colorVal = props[propKey]
    return (
      <div className="flex items-center justify-between gap-2">
        <span className="text-[10px] text-muted-foreground">
          {t(`textAnimator.properties.${propKey}`)}
        </span>
        <div className="flex items-center gap-1">
          <input
            type="color"
            value={colorVal}
            onChange={(e) => setProp(propKey, e.target.value)}
            className="h-5 w-7 cursor-pointer rounded border border-border/60 bg-transparent"
          />
          {removeButton}
        </div>
      </div>
    )
  }

  const scalarConfig: Record<
    string,
    { min: number; max: number; step: number; unit: string } | undefined
  > = {
    rotation: { min: -360, max: 360, step: 1, unit: '°' },
    skew: { min: -85, max: 85, step: 1, unit: '°' },
    skewAxis: { min: -180, max: 180, step: 1, unit: '°' },
    tracking: { min: -100, max: 200, step: 0.5, unit: 'px' },
    opacity: { min: 0, max: 100, step: 1, unit: '%' },
    blur: { min: 0, max: 80, step: 0.5, unit: 'px' },
  }
  const cfg = scalarConfig[propKey]
  const rawVal = props[propKey]
  if (!cfg || typeof rawVal !== 'number') return null

  return (
    <div className="flex items-center gap-1">
      <SliderInput
        label={t(`textAnimator.properties.${propKey}`)}
        value={rawVal}
        min={cfg.min}
        max={cfg.max}
        step={cfg.step}
        unit={cfg.unit}
        onChange={(v) => setProp(propKey as 'rotation', v)}
        className="flex-1 min-w-0"
      />
      <KeyframeToggle
        itemIds={itemIds}
        property={textAnimatorPropertyKey(animator.id, propKey)}
        currentValue={rawVal}
      />
      {removeButton}
    </div>
  )
}

interface SelectorCardProps {
  animatorId: string
  selector: TextSelector
  index: number
  itemIds: string[]
  onChange: (next: TextSelector) => void
  onRemove: () => void
}

function SelectorCard({
  animatorId,
  selector,
  index,
  itemIds,
  onChange,
  onRemove,
}: SelectorCardProps) {
  const { t } = useTranslation()
  const title =
    selector.type === 'range'
      ? t('textAnimator.rangeSelectorTitle', { index: index + 1 })
      : t('textAnimator.wigglySelectorTitle', { index: index + 1 })

  return (
    <div className="flex flex-col gap-1.5 rounded border border-border/50 bg-background/40 p-1.5">
      <div className="flex items-center justify-between gap-1">
        <span className="text-[10px] font-medium text-foreground">{title}</span>
        <button
          type="button"
          onClick={onRemove}
          aria-label={t('textAnimator.removeSelector')}
          className="rounded p-0.5 text-muted-foreground hover:bg-secondary/60 hover:text-foreground"
        >
          <X className="h-2.5 w-2.5" />
        </button>
      </div>

      {/* Mode & Based On */}
      <div className="grid grid-cols-2 gap-1.5">
        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">{t('textAnimator.selector.mode')}</span>
          <Select
            value={selector.mode}
            onValueChange={(v) => onChange({ ...selector, mode: v as TextSelectorMode })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SELECTOR_MODES.map((m) => (
                <SelectItem key={m} value={m} className="text-[11px]">
                  {t(`textAnimator.modes.${m}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">
            {t('textAnimator.selector.basedOn')}
          </span>
          <Select
            value={selector.basedOn}
            onValueChange={(v) => onChange({ ...selector, basedOn: v as TextSelectorBasis })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SELECTOR_BASES.map((b) => (
                <SelectItem key={b} value={b} className="text-[11px]">
                  {t(`textAnimator.basis.${b}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>

      {selector.type === 'range' ? (
        <RangeSelectorFields
          animatorId={animatorId}
          selector={selector}
          itemIds={itemIds}
          onChange={onChange}
        />
      ) : (
        <WigglySelectorFields
          animatorId={animatorId}
          selector={selector}
          itemIds={itemIds}
          onChange={onChange}
        />
      )}
    </div>
  )
}

function RangeSelectorFields({
  animatorId,
  selector,
  itemIds,
  onChange,
}: {
  animatorId: string
  selector: TextRangeSelector
  itemIds: string[]
  onChange: (next: TextRangeSelector) => void
}) {
  const { t } = useTranslation()
  const isPct = selector.units === 'percent'
  const unitSuffix = isPct ? '%' : ''
  const rangeMax = isPct ? 100 : 200

  return (
    <div className="flex flex-col gap-1.5">
      <div className="grid grid-cols-2 gap-1.5">
        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">
            {t('textAnimator.selector.units')}
          </span>
          <Select
            value={selector.units}
            onValueChange={(v) => onChange({ ...selector, units: v as TextRangeUnits })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {RANGE_UNITS.map((u) => (
                <SelectItem key={u} value={u} className="text-[11px]">
                  {t(`textAnimator.units.${u}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex flex-col gap-0.5">
          <span className="text-[9px] text-muted-foreground">
            {t('textAnimator.selector.shape')}
          </span>
          <Select
            value={selector.shape}
            onValueChange={(v) => onChange({ ...selector, shape: v as TextRangeShape })}
          >
            <SelectTrigger className="h-6 text-[10px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {RANGE_SHAPES.map((s) => (
                <SelectItem key={s} value={s} className="text-[11px]">
                  {t(`textAnimator.shapes.${s}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>

      {(
        [
          ['start', 0, rangeMax, isPct ? 1 : 0.5, unitSuffix],
          ['end', 0, rangeMax, isPct ? 1 : 0.5, unitSuffix],
          ['offset', -rangeMax, rangeMax, isPct ? 1 : 0.5, unitSuffix],
          ['amount', -100, 100, 1, '%'],
          ['smoothness', 0, 100, 1, '%'],
          ['easeHigh', -100, 100, 1, '%'],
          ['easeLow', -100, 100, 1, '%'],
        ] as const
      ).map(([param, min, max, step, unit]) => (
        <div key={param} className="flex items-center gap-1">
          <SliderInput
            label={t(`textAnimator.selector.${param}`)}
            value={selector[param]}
            min={min}
            max={max}
            step={step}
            unit={unit}
            onChange={(v) => onChange({ ...selector, [param]: v })}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textSelectorParamKey(animatorId, selector.id, param)}
            currentValue={selector[param]}
          />
        </div>
      ))}

      <div className="flex items-center justify-between gap-2 pt-0.5">
        <label className="flex items-center gap-1.5 text-[10px] text-foreground cursor-pointer select-none">
          <input
            type="checkbox"
            checked={selector.randomizeOrder}
            onChange={(e) => onChange({ ...selector, randomizeOrder: e.target.checked })}
            className="h-3 w-3 rounded border-border accent-primary"
          />
          <span>{t('textAnimator.selector.randomizeOrder')}</span>
        </label>
        {selector.randomizeOrder && (
          <SliderInput
            label={t('textAnimator.selector.randomSeed')}
            value={selector.randomSeed}
            min={0}
            max={999}
            step={1}
            onChange={(v) => onChange({ ...selector, randomSeed: Math.round(v) })}
            className="w-28"
          />
        )}
      </div>
    </div>
  )
}

function WigglySelectorFields({
  animatorId,
  selector,
  itemIds,
  onChange,
}: {
  animatorId: string
  selector: TextWigglySelector
  itemIds: string[]
  onChange: (next: TextWigglySelector) => void
}) {
  const { t } = useTranslation()

  return (
    <div className="flex flex-col gap-1.5">
      {(
        [
          ['maxAmount', -100, 100, 1, '%'],
          ['minAmount', -100, 100, 1, '%'],
          ['wigglesPerSecond', 0, 20, 0.1, ''],
          ['correlation', 0, 100, 1, '%'],
          ['temporalPhase', -360, 360, 1, '°'],
          ['spatialPhase', -360, 360, 1, '°'],
        ] as const
      ).map(([param, min, max, step, unit]) => (
        <div key={param} className="flex items-center gap-1">
          <SliderInput
            label={t(`textAnimator.selector.${param}`)}
            value={selector[param]}
            min={min}
            max={max}
            step={step}
            unit={unit}
            onChange={(v) => onChange({ ...selector, [param]: v })}
            className="flex-1 min-w-0"
          />
          <KeyframeToggle
            itemIds={itemIds}
            property={textSelectorParamKey(animatorId, selector.id, param)}
            currentValue={selector[param]}
          />
        </div>
      ))}

      <div className="flex items-center justify-between gap-2 pt-0.5">
        <label className="flex items-center gap-1.5 text-[10px] text-foreground cursor-pointer select-none">
          <input
            type="checkbox"
            checked={selector.lockDimensions}
            onChange={(e) => onChange({ ...selector, lockDimensions: e.target.checked })}
            className="h-3 w-3 rounded border-border accent-primary"
          />
          <span>{t('textAnimator.selector.lockDimensions')}</span>
        </label>
        <SliderInput
          label={t('textAnimator.selector.randomSeed')}
          value={selector.randomSeed}
          min={0}
          max={999}
          step={1}
          onChange={(v) => onChange({ ...selector, randomSeed: Math.round(v) })}
          className="w-28"
        />
      </div>
    </div>
  )
}
