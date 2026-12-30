import { useEffect, useRef, useMemo, useState } from 'react'
import { Plus, SlidersHorizontal, Trash2 } from 'lucide-react'
import type { TFunction } from 'i18next'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import type { CompositionControlDefinition } from '@/types/composition-controls'
import {
  addCompositionControl,
  removeCompositionControl,
  renameCompositionControl,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
} from '@/features/editor/deps/timeline-store'
import {
  getCompositionControlCandidates,
  type CompositionControlCandidate,
} from '@/shared/utils/composition-controls'
import { PropertySection } from '../components'
import { CompositionControlKindIcon, compositionControlPropertyLabel } from '../composition-control-labels'

const EMPTY_CONTROLS: CompositionControlDefinition[] = []

function defaultControlName(candidate: CompositionControlCandidate, t: TFunction): string {
  if (candidate.controlName) return candidate.controlName
  if (candidate.property === 'text.text') return candidate.targetLabel
  return `${candidate.targetLabel} ${compositionControlPropertyLabel(candidate.property, t)}`
}

function ControlNameInput({
  compositionId,
  control,
}: {
  compositionId: string
  control: CompositionControlDefinition
}) {
  const { t } = useTranslation()
  const cancelingRef = useRef(false)
  const [draft, setDraft] = useState(control.name)
  useEffect(() => setDraft(control.name), [control.name])

  const commit = () => {
    const trimmed = draft.trim()
    if (!trimmed) setDraft(control.name)
    else if (trimmed !== control.name) void renameCompositionControl(compositionId, control.id, trimmed)
  }

  const handleKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'Enter') {
      event.currentTarget.blur()
      return
    }
    if (event.key === 'Escape') {
      event.stopPropagation()
      cancelingRef.current = true
      setDraft(control.name)
      event.currentTarget.blur()
    }
  }

  return (
    <Input
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => {
        if (!cancelingRef.current) commit()
        cancelingRef.current = false
      }}
      onKeyDown={handleKeyDown}
      className="h-7 min-w-0 flex-1 text-xs"
      aria-label={t('templates.controls.rename', { name: control.name })}
      data-testid={`composition-control-name-${control.id}`}
    />
  )
}

export function CompositionControlsAuthoringSection({
  defaultOpen = true,
}: {
  defaultOpen?: boolean
}) {
  const { t } = useTranslation()
  const [addOpen, setAddOpen] = useState(false)
  const activeCompositionId = useCompositionNavigationStore((state) => state.activeCompositionId)
  const composition = useCompositionsStore((state) =>
    activeCompositionId ? state.compositionById[activeCompositionId] : undefined,
  )
  const items = useItemsStore((state) => state.items)
  const keyframes = useKeyframesStore((state) => state.keyframes)
  const controls = composition?.compositionControls?.controls ?? EMPTY_CONTROLS
  const existingTargets = useMemo(
    () => new Set(controls.map((control) => `${control.targetItemId}:${control.property}`)),
    [controls],
  )
  const availableCandidates = useMemo(
    () =>
      getCompositionControlCandidates({ items, keyframes }).filter(
        (candidate) => !existingTargets.has(`${candidate.targetItemId}:${candidate.property}`),
      ),
    [existingTargets, items, keyframes],
  )
  const itemLabelById = useMemo(() => new Map(items.map((item) => [item.id, item.label])), [items])

  if (!activeCompositionId || composition?.editorKind !== 'composite-2d') return null

  return (
    <div data-testid="composition-controls-authoring-section">
      <PropertySection
        title={t('templates.controls.authoringTitle', { count: controls.length })}
        icon={SlidersHorizontal}
        defaultOpen={defaultOpen}
      >
        <div data-testid="composition-controls-authoring">
          <p className="px-1 pb-2 text-[11px] leading-snug text-muted-foreground">
            {t('templates.controls.authoringHint')}
          </p>

          {controls.map((control) => (
            <div
              key={control.id}
              className="group flex items-center gap-1.5 rounded-md py-1"
              data-testid={`composition-control-definition-${control.id}`}
            >
              <CompositionControlKindIcon kind={control.kind} />
              <div className="min-w-0 flex-1">
                <ControlNameInput compositionId={activeCompositionId} control={control} />
                <div className="truncate px-2 pt-0.5 text-[10px] text-muted-foreground/70">
                  {itemLabelById.get(control.targetItemId) ?? control.targetItemId} ·{' '}
                  {compositionControlPropertyLabel(control.property, t)}
                </div>
              </div>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="h-7 w-7 shrink-0 text-muted-foreground hover:text-destructive"
                onClick={() => void removeCompositionControl(activeCompositionId, control.id)}
                aria-label={t('templates.controls.remove', { name: control.name })}
                data-testid={`composition-control-remove-${control.id}`}
              >
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            </div>
          ))}

          <Popover open={addOpen} onOpenChange={setAddOpen}>
            <PopoverTrigger asChild>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className={
                  controls.length > 0 ? 'mt-2 h-7 w-full gap-1.5 text-xs' : 'h-8 w-full gap-1.5 text-xs'
                }
                disabled={availableCandidates.length === 0}
                data-testid="composition-control-add"
              >
                <Plus className="h-3.5 w-3.5" />
                {controls.length > 0 ? t('templates.controls.addAnother') : t('templates.controls.add')}
              </Button>
            </PopoverTrigger>
            <PopoverContent align="start" side="left" className="w-64 p-1.5">
              <div className="max-h-72 overflow-y-auto" data-testid="composition-control-candidates">
                {availableCandidates.map((candidate) => (
                  <button
                    type="button"
                    key={`${candidate.targetItemId}:${candidate.property}`}
                    className="flex w-full items-center gap-2 rounded px-2 py-2 text-left hover:bg-secondary/60"
                    data-testid={`composition-control-candidate-${candidate.targetItemId}-${candidate.property}`}
                    onClick={() => {
                      void addCompositionControl(activeCompositionId, {
                        name: defaultControlName(candidate, t),
                        targetItemId: candidate.targetItemId,
                        property: candidate.property,
                      })
                      setAddOpen(false)
                    }}
                  >
                    <CompositionControlKindIcon kind={candidate.kind} />
                    <span className="min-w-0">
                      <span className="block truncate text-xs">{candidate.targetLabel}</span>
                      <span className="block truncate text-[10px] text-muted-foreground">
                        {candidate.controlName
                          ? `${candidate.controlName} · ${compositionControlPropertyLabel(candidate.property, t)}`
                          : compositionControlPropertyLabel(candidate.property, t)}
                      </span>
                    </span>
                  </button>
                ))}
              </div>
            </PopoverContent>
          </Popover>
          {availableCandidates.length === 0 && (
            <p className="px-1 pt-2 text-[10px] leading-snug text-muted-foreground/80">
              {controls.length > 0
                ? t('templates.controls.allExposed')
                : t('templates.controls.noCandidates')}
            </p>
          )}
        </div>
      </PropertySection>
    </div>
  )
}
