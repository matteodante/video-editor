import { memo, useCallback, useMemo, useState } from 'react'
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
import type { TextAnimator, TextAnimatorPropertyKey, TextPath } from '@/types/text-animator'
import { cn } from '@/shared/ui/cn'
import { PropertyGroupHeader, SliderInput, usePendingDraft } from '@/shared/ui/property-controls'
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
import { editInOneStep } from '@/features/editor/components/masks/edit-in-one-step'
import {
  ANIMATOR_PROPERTY_KEYS,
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
  updateSelectorInAnimator,
} from './text-animator-model'
import { SelectorCard } from './text-selector-card'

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
  const pathItemIds = items.filter((item) => item.textPath).map((item) => item.id)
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

  // A path edit goes to the texts that follow a path, each keeping its own points.
  const changeTextPaths = useCallback(
    (change: (own: TextPath) => TextPath) => {
      updateClipsTogether(
        'UPDATE_TEXT_PATH',
        items.flatMap((item) =>
          item.textPath ? [{ id: item.id, updates: { textPath: change(item.textPath) } }] : [],
        ),
      )
    },
    [items],
  )

  const handleAddAnimator = useCallback(() => {
    changeAnimators((own) => [
      ...own,
      createDefaultTextAnimator(own, t('textAnimator.defaultName', { index: own.length + 1 })),
    ])
  }, [changeAnimators, t])

  const handleRemoveAnimator = useCallback(
    (index: number) => {
      editInOneStep('REMOVE_TEXT_ANIMATOR', { itemIds, index }, () => {
        for (const item of items) {
          const own = item.textAnimators?.[index]
          if (!own) continue
          for (const prop of collectAnimatorKeyframeProperties(own)) {
            removeKeyframesForProperty(item.id, prop as AnimatableProperty)
          }
        }
        changeAnimators((own) => own.filter((_, i) => i !== index))
      })
    },
    [changeAnimators, itemIds, items],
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
    editInOneStep('TOGGLE_TEXT_PATH', { itemIds, enabled: !textPath }, () => {
      if (textPath) {
        for (const id of itemIds) {
          removeKeyframesForProperty(id, 'textPathFirstMargin')
          removeKeyframesForProperty(id, 'textPathLastMargin')
        }
      }
      updateClipsTogether(
        'TOGGLE_TEXT_PATH',
        items.map((item) => ({
          id: item.id,
          updates: { textPath: textPath ? undefined : (item.textPath ?? createDefaultTextPath()) },
        })),
      )
    })
  }, [itemIds, items, textPath])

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
                // A name being typed belongs to the clips it was typed for.
                key={`${itemIds.join()}:${animator.id}`}
                animator={animator}
                index={idx}
                total={animators.length}
                // A lane is named after the animator's id, so a key goes only to the texts that have it.
                items={items.filter((item) =>
                  item.textAnimators?.some((own) => own.id === animator.id),
                )}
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
                onClick={() => changeTextPaths((own) => insertTextPathMidpoint(own))}
                className="inline-flex items-center gap-1 rounded border border-border/60 px-1.5 py-0.5 text-[10px] text-foreground hover:bg-secondary/50"
              >
                <Plus className="h-2.5 w-2.5" />
                {t('textAnimator.path.addPoint')}
              </button>
              <button
                type="button"
                onClick={() => changeTextPaths(createDefaultTextPath)}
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
                    onChange={(e) => changeTextPaths((own) => ({ ...own, [field]: e.target.checked }))}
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
                onChange={(v) => changeTextPaths((own) => ({ ...own, firstMargin: v }))}
                className="flex-1 min-w-0"
              />
              <KeyframeToggle
                itemIds={pathItemIds}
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
                onChange={(v) => changeTextPaths((own) => ({ ...own, lastMargin: v }))}
                className="flex-1 min-w-0"
              />
              <KeyframeToggle
                itemIds={pathItemIds}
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

interface AnimatorNameFieldProps {
  name: string
  onRename: (name: string) => void
}

function AnimatorNameField({ name, onRename }: AnimatorNameFieldProps) {
  const { t } = useTranslation()
  const [text, setText] = useState(name)
  const typed = usePendingDraft(() => {
    if (text !== name) onRename(text)
  })
  return (
    <input
      type="text"
      aria-label={t('textAnimator.name')}
      value={text}
      onChange={(e) => {
        setText(e.target.value)
        typed.hold()
      }}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          typed.release()
          setText(name)
        }
        if (e.key === 'Enter' || e.key === 'Escape') e.currentTarget.blur()
      }}
      onBlur={typed.store}
      className="flex-1 min-w-0 rounded bg-transparent px-1 py-0.5 text-[11px] font-medium text-foreground focus:bg-background/60 focus:outline-none"
    />
  )
}

interface AnimatorCardProps {
  animator: TextAnimator
  index: number
  total: number
  /** The selected texts that have this animator. */
  items: TextItem[]
  onChange: (next: TextAnimator) => void
  onMove: (direction: -1 | 1) => void
  onRemove: () => void
}

const AnimatorCard = memo(function AnimatorCard({
  animator,
  index,
  total,
  items,
  onChange,
  onMove,
  onRemove,
}: AnimatorCardProps) {
  const { t } = useTranslation()
  const itemIds = items.map((item) => item.id)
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
        <AnimatorNameField
          key={animator.name}
          name={animator.name}
          onRename={(name) => onChange({ ...animator, name })}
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
            itemIds={items
              .filter((item) =>
                item.textAnimators?.some(
                  (own) => own.id === animator.id && own.selectors.some((s) => s.id === sel.id),
                ),
              )
              .map((item) => item.id)}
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
