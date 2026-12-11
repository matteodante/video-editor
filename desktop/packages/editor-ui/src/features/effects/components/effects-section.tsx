import { useCallback, useMemo, memo, useRef, useState, useEffect, type CSSProperties } from 'react'
import { useTranslation } from 'react-i18next'
import { createPortal } from 'react-dom'
import { Sparkles, Plus, Eye, EyeOff, Search, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import type { TimelineItem } from '@/types/timeline'
import type { ItemEffect, GpuEffect, VisualEffect } from '@/types/effects'
import { EFFECT_PRESETS } from '@/types/effects'
import {
  addEffect,
  addEffects,
  applyAutoKeyframeOperations,
  removeEffect,
  setItemEffects,
  toggleEffect,
  updateEffect,
  useItemsStore,
} from '@/features/effects/deps/timeline-contract'
import {
  useGizmoStore,
  usePowerWindowEditorStore,
  useSpatialEffectEditorStore,
  useThrottledFrame,
} from '@/features/effects/deps/preview-contract'
import { PropertySection } from '@/shared/ui/property-controls'
import {
  GpuEffectPanel,
  GpuWheelsPanel,
  GpuCurvesPanel,
  GpuHueCurvesPanel,
  GpuColorMatchPanel,
  GpuLutPanel,
  GpuGradientMapPanel,
  GpuPowerWindowPanel,
  GpuSecondaryQualifierPanel,
} from './panels'
import { ensureSecondaryColorEffectsRegistered } from '../utils/secondary-color-definitions'
import { getGpuEffect, getGpuEffectDefaultParams } from '@/infrastructure/gpu-effects'
import { useGpuEffectPreviewData } from '../hooks/use-gpu-effect-preview-data'
import { EffectThumbnail } from './effect-thumbnail'
import { getMappedSelectionEffectEntry } from '../utils/effect-selection'
import { useUserPresetsStore } from '../stores/user-presets-store'
import { getAutoKeyframeOperation } from '@/features/effects/deps/keyframes-contract'
import { buildEffectAnimatableProperty, type AnimatableProperty } from '@/types/keyframe'
import {
  getEffectCategoryLabel,
  getEffectDefinitionName,
} from '@/features/effects/utils/effect-i18n'
import {
  getGpuEffectKeyframeProperty,
  getGpuEffectKeyframeValue,
  getResolvedGpuEffectForFrame,
} from '@/features/effects/utils/effect-keyframes'
import { useKeyframesByItemId } from '../hooks/use-keyframes-by-item-id'
import { computeShotColorMatchWithHost } from '../utils/native-shot-color-match'
import type { WasmPluginDescriptorInfo } from '@editor/host-bridge'
import { OfxEffectsHost } from './ofx-effects-host'

interface EffectsSectionProps {
  items: TimelineItem[]
  hiddenGpuEffectTypes?: readonly string[]
  layout?: 'sidebar' | 'dock'
  onEditInColor?: () => void
}

const EMPTY_HIDDEN_GPU_EFFECT_TYPES: readonly string[] = []

export const EffectsSection = memo(function EffectsSection({
  items,
  hiddenGpuEffectTypes = EMPTY_HIDDEN_GPU_EFFECT_TYPES,
  layout = 'sidebar',
  onEditInColor,
}: EffectsSectionProps) {
  const { t } = useTranslation()
  const isDock = layout === 'dock'
  const gradePanelCollapsible = !isDock
  const setEffectsPreviewNew = useGizmoStore((s) => s.setEffectsPreviewNew)
  const clearPreview = useGizmoStore((s) => s.clearPreview)
  const startPowerWindowEditing = usePowerWindowEditorStore((s) => s.startEditing)
  const stopSpatialEffectEditing = useSpatialEffectEditorStore((s) => s.stopEditing)
  const currentFrame = useThrottledFrame({ updateDuringScrub: !isDock })

  const visualItems = items

  const itemIds = useMemo(() => visualItems.map((item) => item.id), [visualItems])
  const hiddenGpuEffectTypeSet = useMemo(
    () => new Set(hiddenGpuEffectTypes),
    [hiddenGpuEffectTypes],
  )
  const isHiddenEffectEntry = useCallback(
    (entry: ItemEffect): boolean =>
      entry.effect.type === 'gpu-effect' && hiddenGpuEffectTypeSet.has(entry.effect.gpuEffectType),
    [hiddenGpuEffectTypeSet],
  )
  const hasHiddenGpuEffect = useCallback(
    (presetEffects: readonly VisualEffect[]): boolean =>
      presetEffects.some((effect) => hiddenGpuEffectTypeSet.has(effect.gpuEffectType)),
    [hiddenGpuEffectTypeSet],
  )

  const effects = useMemo<ItemEffect[]>(
    () => (visualItems[0]?.effects ?? []).filter((entry) => !isHiddenEffectEntry(entry)),
    [isHiddenEffectEntry, visualItems],
  )
  const displayItem = visualItems[0] ?? null
  const keyframesByItemId = useKeyframesByItemId(itemIds)

  const getMappedEffectEntry = useCallback(
    (item: TimelineItem, displayEffectId: string): ItemEffect | null => {
      return getMappedSelectionEffectEntry(
        effects,
        item.effects?.filter((entry) => !isHiddenEffectEntry(entry)),
        displayEffectId,
      )
    },
    [effects, isHiddenEffectEntry],
  )

  const getKeyframeProperty = useCallback(
    (effectId: string, paramKey: string): AnimatableProperty | null => {
      const effect = effects.find((entry) => entry.id === effectId)
      return effect ? getGpuEffectKeyframeProperty(effect, paramKey) : null
    },
    [effects],
  )

  const getResolvedDisplayGpuEffect = useCallback(
    (effectEntry: ItemEffect): GpuEffect => {
      const itemKeyframeState = displayItem
        ? (keyframesByItemId.get(displayItem.id) ?? undefined)
        : undefined
      return getResolvedGpuEffectForFrame(effectEntry, displayItem, itemKeyframeState, currentFrame)
    },
    [currentFrame, displayItem, keyframesByItemId],
  )

  const handleAddGpuEffect = useCallback(
    (gpuEffectId: string) => {
      const defaults = getGpuEffectDefaultParams(gpuEffectId)
      itemIds.forEach((id) => {
        addEffect(id, {
          type: 'gpu-effect',
          gpuEffectType: gpuEffectId,
          params: defaults,
        } as GpuEffect)
      })

      if (gpuEffectId === 'gpu-power-window' && itemIds.length === 1) {
        const itemId = itemIds[0]!
        const item = useItemsStore.getState().items.find((candidate) => candidate.id === itemId)
        const addedEffect = item?.effects?.at(-1)
        if (
          addedEffect?.effect.type === 'gpu-effect' &&
          addedEffect.effect.gpuEffectType === 'gpu-power-window'
        ) {
          stopSpatialEffectEditing()
          startPowerWindowEditing(itemId, addedEffect.id)
        }
      }
    },
    [itemIds, startPowerWindowEditing, stopSpatialEffectEditing],
  )

  const { gpuCategories, triggerPreviews } = useGpuEffectPreviewData()
  const [hoveredPickerKey, setHoveredPickerKey] = useState<string | null>(null)

  const handleGpuParamChange = useCallback(
    (effectId: string, paramKey: string, value: number | boolean | string) => {
      const effect = effects.find((e) => e.id === effectId)
      if (!effect || effect.effect.type !== 'gpu-effect') return

      const displayKeyframeValue = getGpuEffectKeyframeValue(effect, paramKey, value)
      const autoOperations =
        displayKeyframeValue !== null
          ? visualItems.flatMap((item) => {
              const targetEffect = getMappedEffectEntry(item, effectId)
              if (!targetEffect || targetEffect.effect.type !== 'gpu-effect') {
                return []
              }

              const keyframeValue = getGpuEffectKeyframeValue(targetEffect, paramKey, value)
              const property = getGpuEffectKeyframeProperty(targetEffect, paramKey)
              if (keyframeValue === null || !property) {
                return []
              }

              const itemKeyframeState = keyframesByItemId.get(item.id) ?? undefined
              const operation = getAutoKeyframeOperation(
                item,
                itemKeyframeState ?? undefined,
                property,
                keyframeValue,
                currentFrame,
              )
              return operation ? [operation] : []
            })
          : []

      if (autoOperations.length > 0) {
        applyAutoKeyframeOperations(autoOperations)
      }

      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (!targetEffect || targetEffect.effect.type !== 'gpu-effect') {
          return
        }

        const property = buildEffectAnimatableProperty(
          targetEffect.effect.gpuEffectType,
          targetEffect.id,
          paramKey,
        )
        const autoHandled =
          displayKeyframeValue !== null &&
          autoOperations.some(
            (operation) => operation.itemId === item.id && operation.property === property,
          )
        if (autoHandled) {
          return
        }

        updateEffect(item.id, targetEffect.id, {
          effect: {
            ...targetEffect.effect,
            params: { ...targetEffect.effect.params, [paramKey]: value },
          },
        })
      })
      queueMicrotask(() => clearPreview())
    },
    [
      clearPreview,
      currentFrame,
      effects,
      getMappedEffectEntry,
      keyframesByItemId,
      visualItems,
    ],
  )

  const handleGpuParamsBatchChange = useCallback(
    (effectId: string, updates: Record<string, number | boolean | string>) => {
      const effect = effects.find((e) => e.id === effectId)
      if (!effect || effect.effect.type !== 'gpu-effect') return

      const autoOperations = visualItems.flatMap((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (!targetEffect || targetEffect.effect.type !== 'gpu-effect') {
          return []
        }

        const itemKeyframeState = keyframesByItemId.get(item.id) ?? undefined

        return Object.entries(updates).flatMap(([paramKey, paramValue]) => {
          const keyframeValue = getGpuEffectKeyframeValue(targetEffect, paramKey, paramValue)
          const property = getGpuEffectKeyframeProperty(targetEffect, paramKey)
          if (keyframeValue === null || !property) {
            return []
          }

          const operation = getAutoKeyframeOperation(
            item,
            itemKeyframeState ?? undefined,
            property,
            keyframeValue,
            currentFrame,
          )
          return operation ? [operation] : []
        })
      })

      if (autoOperations.length > 0) {
        applyAutoKeyframeOperations(autoOperations)
      }

      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (!targetEffect || targetEffect.effect.type !== 'gpu-effect') {
          return
        }

        const fallbackUpdates = { ...updates }
        for (const [paramKey, paramValue] of Object.entries(updates)) {
          const property = buildEffectAnimatableProperty(
            targetEffect.effect.gpuEffectType,
            targetEffect.id,
            paramKey,
          )
          const autoHandled =
            getGpuEffectKeyframeValue(targetEffect, paramKey, paramValue) !== null &&
            autoOperations.some(
              (operation) => operation.itemId === item.id && operation.property === property,
            )
          if (autoHandled) {
            delete fallbackUpdates[paramKey]
          }
        }

        if (Object.keys(fallbackUpdates).length === 0) {
          return
        }

        updateEffect(item.id, targetEffect.id, {
          effect: {
            ...targetEffect.effect,
            params: { ...targetEffect.effect.params, ...fallbackUpdates },
          },
        })
      })
      queueMicrotask(() => clearPreview())
    },
    [
      clearPreview,
      currentFrame,
      effects,
      getMappedEffectEntry,
      keyframesByItemId,
      visualItems,
    ],
  )

  const handleGpuParamLiveChange = useCallback(
    (effectId: string, paramKey: string, value: number | boolean | string) => {
      const previews: Record<string, ItemEffect[]> = {}
      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (!targetEffect) return
        previews[item.id] = (item.effects ?? []).map((entry) => {
          if (entry.id !== targetEffect.id || entry.effect.type !== 'gpu-effect') return entry
          const entryGpu = entry.effect as GpuEffect
          return {
            ...entry,
            effect: {
              ...entryGpu,
              params: { ...entryGpu.params, [paramKey]: value },
            },
          }
        })
      })
      setEffectsPreviewNew(previews)
    },
    [getMappedEffectEntry, setEffectsPreviewNew, visualItems],
  )

  const handleGpuParamsBatchLiveChange = useCallback(
    (effectId: string, updates: Record<string, number | boolean | string>) => {
      const previews: Record<string, ItemEffect[]> = {}
      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (!targetEffect) return
        previews[item.id] = (item.effects ?? []).map((entry) => {
          if (entry.id !== targetEffect.id || entry.effect.type !== 'gpu-effect') return entry
          const entryGpu = entry.effect as GpuEffect
          return {
            ...entry,
            effect: {
              ...entryGpu,
              params: { ...entryGpu.params, ...updates },
            },
          }
        })
      })
      setEffectsPreviewNew(previews)
    },
    [getMappedEffectEntry, setEffectsPreviewNew, visualItems],
  )

  const handleResetGpuEffect = useCallback(
    (effectId: string) => {
      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (!targetEffect || targetEffect.effect.type !== 'gpu-effect') {
          return
        }

        const defaults = getGpuEffectDefaultParams(targetEffect.effect.gpuEffectType)
        updateEffect(item.id, targetEffect.id, {
          effect: { ...targetEffect.effect, params: defaults },
        })
      })
    },
    [getMappedEffectEntry, visualItems],
  )

  const handleApplyPreset = useCallback(
    (presetId: string) => {
      const preset = EFFECT_PRESETS.find((p) => p.id === presetId)
      if (!preset) return

      const updates = itemIds.map((id) => ({
        itemId: id,
        effects: preset.effects,
      }))
      addEffects(updates)
    },
    [itemIds],
  )

  const handleToggle = useCallback(
    (effectId: string) => {
      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (targetEffect) {
          toggleEffect(item.id, targetEffect.id)
        }
      })
    },
    [getMappedEffectEntry, visualItems],
  )

  const allEffectsEnabled = useMemo(
    () => effects.length > 0 && effects.every((e) => e.enabled),
    [effects],
  )

  const handleToggleAll = useCallback(() => {
    const newEnabled = !allEffectsEnabled
    visualItems.forEach((item) => {
      effects.forEach((effect) => {
        const targetEffect = getMappedEffectEntry(item, effect.id)
        if (targetEffect && targetEffect.enabled !== newEnabled) {
          toggleEffect(item.id, targetEffect.id)
        }
      })
    })
  }, [allEffectsEnabled, effects, getMappedEffectEntry, visualItems])

  const handleMoveEffect = useCallback(
    (effectId: string, direction: -1 | 1) => {
      const updates: Array<{ itemId: string; effects: ItemEffect[] }> = []
      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (!targetEffect) return
        const itemEffects = item.effects ?? []
        const visibleItemEffects = itemEffects.filter((entry) => !isHiddenEffectEntry(entry))
        const visibleIndex = visibleItemEffects.findIndex((entry) => entry.id === targetEffect.id)
        const swapTarget = visibleItemEffects[visibleIndex + direction]
        if (visibleIndex < 0 || !swapTarget) return

        const index = itemEffects.findIndex((entry) => entry.id === targetEffect.id)
        const swapIndex = itemEffects.findIndex((entry) => entry.id === swapTarget.id)
        if (index < 0 || swapIndex < 0) return

        const reordered = [...itemEffects]
        const moved = reordered[index]!
        reordered[index] = reordered[swapIndex]!
        reordered[swapIndex] = moved
        updates.push({ itemId: item.id, effects: reordered })
      })
      if (updates.length > 0) {
        setItemEffects(updates)
      }
    },
    [getMappedEffectEntry, isHiddenEffectEntry, visualItems],
  )

  const handleRemove = useCallback(
    (effectId: string) => {
      visualItems.forEach((item) => {
        const targetEffect = getMappedEffectEntry(item, effectId)
        if (targetEffect) {
          removeEffect(item.id, targetEffect.id)
        }
      })
    },
    [getMappedEffectEntry, visualItems],
  )

  const [pickerOpen, setPickerOpen] = useState(false)
  const [searchQuery, setSearchQuery] = useState('')
  const triggerRef = useRef<HTMLButtonElement>(null)
  const panelRef = useRef<HTMLDivElement>(null)
  const searchInputRef = useRef<HTMLInputElement>(null)

  const [panelStyle, setPanelStyle] = useState<CSSProperties>({})

  const userPresets = useUserPresetsStore((s) => s.presets)
  const loadUserPresets = useUserPresetsStore((s) => s.loadPresets)
  const removeUserPreset = useUserPresetsStore((s) => s.removePreset)

  const handleApplyUserPreset = useCallback(
    (presetId: string) => {
      const preset = useUserPresetsStore.getState().presets.find((p) => p.id === presetId)
      if (!preset) return
      addEffects(itemIds.map((id) => ({ itemId: id, effects: preset.effects })))
    },
    [itemIds],
  )

  const openPicker = useCallback(() => {
    triggerPreviews()
    void loadUserPresets()
    setSearchQuery('')
    if (triggerRef.current) {
      const rect = triggerRef.current.getBoundingClientRect()
      setPanelStyle({
        position: 'fixed',
        top: `${rect.bottom + 4}px`,
        left: `${rect.left}px`,
        width: `${rect.width}px`,
      })
    }
    setPickerOpen(true)
  }, [loadUserPresets, triggerPreviews])

  const closePicker = useCallback(() => {
    setPickerOpen(false)
    setSearchQuery('')
    triggerRef.current?.blur()
  }, [])

  useEffect(() => {
    if (!pickerOpen) return
    requestAnimationFrame(() => searchInputRef.current?.focus())
  }, [pickerOpen])

  useEffect(() => {
    if (!pickerOpen) return
    const handlePointerDown = (e: PointerEvent) => {
      if (
        panelRef.current?.contains(e.target as Node) ||
        triggerRef.current?.contains(e.target as Node)
      )
        return
      closePicker()
    }
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closePicker()
    }
    document.addEventListener('pointerdown', handlePointerDown)
    document.addEventListener('keydown', handleKeyDown)
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown)
      document.removeEventListener('keydown', handleKeyDown)
    }
  }, [pickerOpen, closePicker])

  const filteredCategories = useMemo(() => {
    const visibleCategories =
      hiddenGpuEffectTypeSet.size === 0
        ? gpuCategories
        : gpuCategories
            .map(({ category, effects: catEffects }) => ({
              category,
              effects: catEffects.filter((def) => !hiddenGpuEffectTypeSet.has(def.id)),
            }))
            .filter(({ effects: catEffects }) => catEffects.length > 0)

    if (!searchQuery.trim()) return visibleCategories
    const q = searchQuery.toLowerCase()
    return visibleCategories
      .map(({ category, effects: catEffects }) => ({
        category,
        effects: catEffects.filter((def) => getEffectDefinitionName(t, def).toLowerCase().includes(q)),
      }))
      .filter(({ effects: catEffects }) => catEffects.length > 0)
  }, [gpuCategories, hiddenGpuEffectTypeSet, searchQuery, t])

  const filteredPresets = useMemo(() => {
    const visiblePresets =
      hiddenGpuEffectTypeSet.size === 0
        ? EFFECT_PRESETS
        : EFFECT_PRESETS.filter((preset) => !hasHiddenGpuEffect(preset.effects))
    if (!searchQuery.trim()) return visiblePresets
    const q = searchQuery.toLowerCase()
    return visiblePresets.filter((p) => p.name.toLowerCase().includes(q))
  }, [hasHiddenGpuEffect, hiddenGpuEffectTypeSet, searchQuery])

  const filteredUserPresets = useMemo(() => {
    const visibleUserPresets =
      hiddenGpuEffectTypeSet.size === 0
        ? userPresets
        : userPresets.filter((preset) => !hasHiddenGpuEffect(preset.effects))
    if (!searchQuery.trim()) return visibleUserPresets
    const q = searchQuery.toLowerCase()
    return visibleUserPresets.filter((p) => p.name.toLowerCase().includes(q))
  }, [hasHiddenGpuEffect, hiddenGpuEffectTypeSet, searchQuery, userPresets])

  const hasResults =
    filteredCategories.length > 0 || filteredPresets.length > 0 || filteredUserPresets.length > 0

  const addEffectControls = (
    <div className={isDock ? 'flex min-w-0 flex-1 gap-1' : 'px-2 pb-2 flex gap-1'}>
      <Button
        ref={triggerRef}
        variant="outline"
        size="sm"
        className="flex-1 h-7 min-w-0 text-xs"
        onClick={() => (pickerOpen ? closePicker() : openPicker())}
      >
        <Plus className="w-3 h-3 mr-1" />
        <span className="truncate">{t('effects.section.addEffect')}</span>
      </Button>
      {pickerOpen &&
        createPortal(
          <div
            ref={panelRef}
            style={panelStyle}
            className="z-50 rounded-md border bg-popover text-popover-foreground shadow-md animate-in fade-in-0 zoom-in-95 slide-in-from-top-2"
          >
            {/* Search input */}
            <div className="p-1.5 border-b">
              <div className="relative">
                <Search className="absolute left-2 top-1/2 -translate-y-1/2 w-3.5 h-3.5 text-muted-foreground pointer-events-none" />
                <input
                  ref={searchInputRef}
                  type="text"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  placeholder={t('effects.section.searchEffects')}
                  className="w-full h-7 pl-7 pr-2 text-xs bg-transparent rounded-sm border border-input placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
                />
              </div>
            </div>

            {/* Scrollable effect list */}
            <div className="max-h-[420px] overflow-y-auto overflow-x-hidden p-1">
              {/* GPU Shader Effects */}
              {filteredCategories.map(({ category, effects: catEffects }, index) => (
                <div key={category}>
                  {index > 0 && <div className="-mx-1 my-1 h-px bg-muted" />}
                  <div className="px-2 py-1 text-xs font-medium text-muted-foreground">
                    {getEffectCategoryLabel(t, category)}
                  </div>
                  {catEffects.map((def) => (
                    <button
                      key={def.id}
                      type="button"
                      className="relative flex w-full cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 text-xs outline-none hover:bg-accent hover:text-accent-foreground"
                      onMouseEnter={() => setHoveredPickerKey(def.id)}
                      onMouseLeave={() => setHoveredPickerKey((k) => (k === def.id ? null : k))}
                      onClick={() => {
                        handleAddGpuEffect(def.id)
                        closePicker()
                      }}
                    >
                      <EffectThumbnail
                        effectId={def.id}
                        active={hoveredPickerKey === def.id}
                        className="w-8 h-[18px] rounded-sm flex-shrink-0"
                      />
                      {getEffectDefinitionName(t, def)}
                    </button>
                  ))}
                </div>
              ))}

              {filteredPresets.length > 0 && (
                <>
                  {filteredCategories.length > 0 && <div className="-mx-1 my-1 h-px bg-muted" />}
                  <div className="px-2 py-1 text-xs font-medium text-muted-foreground">
                    {t('effects.section.presets')}
                  </div>
                  {filteredPresets.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      className="relative flex w-full cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 text-xs outline-none hover:bg-accent hover:text-accent-foreground"
                      onMouseEnter={() => setHoveredPickerKey(`preset:${preset.id}`)}
                      onMouseLeave={() =>
                        setHoveredPickerKey((k) => (k === `preset:${preset.id}` ? null : k))
                      }
                      onClick={() => {
                        handleApplyPreset(preset.id)
                        closePicker()
                      }}
                    >
                      <EffectThumbnail
                        effects={preset.effects}
                        active={hoveredPickerKey === `preset:${preset.id}`}
                        className="w-8 h-[18px] rounded-sm flex-shrink-0"
                      />
                      {preset.name}
                    </button>
                  ))}
                </>
              )}

              {filteredUserPresets.length > 0 && (
                <>
                  {(filteredCategories.length > 0 || filteredPresets.length > 0) && (
                    <div className="-mx-1 my-1 h-px bg-muted" />
                  )}
                  <div className="px-2 py-1 text-xs font-medium text-muted-foreground">
                    {t('effects.section.myPresets')}
                  </div>
                  {filteredUserPresets.map((preset) => (
                    <div key={preset.id} className="group relative flex items-center">
                      <button
                        type="button"
                        className="relative flex w-full cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 pr-7 text-xs outline-none hover:bg-accent hover:text-accent-foreground"
                        onClick={() => {
                          handleApplyUserPreset(preset.id)
                          closePicker()
                        }}
                      >
                        <span className="w-8 h-[18px] rounded-sm bg-muted flex-shrink-0" />
                        <span className="truncate">{preset.name}</span>
                      </button>
                      <button
                        type="button"
                        className="absolute right-1.5 hidden h-4 w-4 items-center justify-center rounded-sm text-muted-foreground hover:text-destructive group-hover:flex"
                        onClick={(event) => {
                          event.stopPropagation()
                          void removeUserPreset(preset.id)
                        }}
                        title={t('effects.section.deletePreset')}
                      >
                        <X className="h-3 w-3" />
                      </button>
                    </div>
                  ))}
                </>
              )}

              {/* No results */}
              {!hasResults && (
                <div className="px-2 py-4 text-xs text-muted-foreground text-center">
                  {t('effects.section.noEffectsFound')}
                </div>
              )}
            </div>
          </div>,
          document.body,
        )}
      {effects.length > 0 && (
        <Button
          variant="outline"
          size="sm"
          className="h-7 px-2"
          onClick={handleToggleAll}
          title={
            allEffectsEnabled ? t('effects.section.disableAll') : t('effects.section.enableAll')
          }
        >
          {allEffectsEnabled ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
        </Button>
      )}
    </div>
  )

  const handleApplyWasmPlugin = useCallback(
    (plugin: WasmPluginDescriptorInfo) => {
      const params: Record<string, number | boolean | string> = {
        pluginId: plugin.id,
        pluginName: plugin.name,
      }
      for (const param of plugin.parameters) {
        if (!param.defaultJson) continue
        try {
          const parsed: unknown = JSON.parse(param.defaultJson)
          if (typeof parsed === 'number' || typeof parsed === 'boolean' || typeof parsed === 'string') {
            params[param.name] = parsed
          } else if (Array.isArray(parsed)) {
            params[param.name] = JSON.stringify(parsed)
          }
        } catch {
          // Ignore malformed default JSON.
        }
      }
      itemIds.forEach((id) => {
        addEffect(id, {
          type: 'gpu-effect',
          gpuEffectType: `wasm.${plugin.id}`,
          params,
        } as GpuEffect)
      })
    },
    [itemIds],
  )

  const effectList = (
    <div className="space-y-0">
      {items[0] && (
        <OfxEffectsHost
          itemId={items[0].id}
          effects={effects}
          onParamChange={handleGpuParamChange}
          onToggleEnabled={handleToggle}
          onApplyWasmPlugin={handleApplyWasmPlugin}
        />
      )}
      {effects.map((effect, effectIndex) => {
        if (effect.effect.type === 'gpu-effect') {
          ensureSecondaryColorEffectsRegistered()
          const gpuEff = effect.effect as GpuEffect
          const def = getGpuEffect(gpuEff.gpuEffectType)
          if (!def) return null
          const displayGpuEffect = getResolvedDisplayGpuEffect(effect)

          if (gpuEff.gpuEffectType === 'gpu-hue-curves') {
            return (
              <GpuHueCurvesPanel
                key={effect.id}
                itemIds={itemIds}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                collapsible={gradePanelCollapsible}
                onEditInColor={onEditInColor}
                getKeyframeProperty={getKeyframeProperty}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onParamsBatchChange={handleGpuParamsBatchChange}
                onParamsBatchLiveChange={handleGpuParamsBatchLiveChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
              />
            )
          }

          if (gpuEff.gpuEffectType === 'gpu-color-match') {
            return (
              <GpuColorMatchPanel
                key={effect.id}
                itemIds={itemIds}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                collapsible={gradePanelCollapsible}
                onEditInColor={onEditInColor}
                getKeyframeProperty={getKeyframeProperty}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onParamsBatchChange={handleGpuParamsBatchChange}
                onParamsBatchLiveChange={handleGpuParamsBatchLiveChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
                onComputeMatch={computeShotColorMatchWithHost}
              />
            )
          }

          if (gpuEff.gpuEffectType === 'gpu-curves') {
            return (
              <GpuCurvesPanel
                key={effect.id}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                collapsible={gradePanelCollapsible}
                onEditInColor={onEditInColor}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onParamsBatchChange={handleGpuParamsBatchChange}
                onParamsBatchLiveChange={handleGpuParamsBatchLiveChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
              />
            )
          }

          if (gpuEff.gpuEffectType === 'gpu-lut') {
            return (
              <GpuLutPanel
                key={effect.id}
                itemIds={itemIds}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                getKeyframeProperty={getKeyframeProperty}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onParamsBatchChange={handleGpuParamsBatchChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
              />
            )
          }

          if (gpuEff.gpuEffectType === 'gpu-color-wheels') {
            return (
              <GpuWheelsPanel
                key={effect.id}
                itemIds={itemIds}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                collapsible={gradePanelCollapsible}
                onEditInColor={onEditInColor}
                getKeyframeProperty={getKeyframeProperty}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onParamsBatchChange={handleGpuParamsBatchChange}
                onParamsBatchLiveChange={handleGpuParamsBatchLiveChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
              />
            )
          }

          if (gpuEff.gpuEffectType === 'gpu-gradient-map') {
            return (
              <GpuGradientMapPanel
                key={effect.id}
                itemIds={itemIds}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                getKeyframeProperty={getKeyframeProperty}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
              />
            )
          }

          if (gpuEff.gpuEffectType === 'gpu-secondary-qualifier') {
            return (
              <GpuSecondaryQualifierPanel
                key={effect.id}
                itemIds={itemIds}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                getKeyframeProperty={getKeyframeProperty}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
              />
            )
          }

          if (gpuEff.gpuEffectType === 'gpu-power-window') {
            return (
              <GpuPowerWindowPanel
                key={effect.id}
                itemIds={itemIds}
                effect={effect}
                gpuEffect={displayGpuEffect}
                definition={def}
                getKeyframeProperty={getKeyframeProperty}
                onParamChange={handleGpuParamChange}
                onParamLiveChange={handleGpuParamLiveChange}
                onReset={handleResetGpuEffect}
                onToggle={handleToggle}
                onRemove={handleRemove}
                onMove={handleMoveEffect}
                canMoveUp={effectIndex > 0}
                canMoveDown={effectIndex < effects.length - 1}
              />
            )
          }

          return (
            <GpuEffectPanel
              key={effect.id}
              itemIds={itemIds}
              effect={effect}
              gpuEffect={displayGpuEffect}
              definition={def}
              getKeyframeProperty={getKeyframeProperty}
              onParamChange={handleGpuParamChange}
              onParamLiveChange={handleGpuParamLiveChange}
              onReset={handleResetGpuEffect}
              onToggle={handleToggle}
              onRemove={handleRemove}
              onMove={handleMoveEffect}
              canMoveUp={effectIndex > 0}
              canMoveDown={effectIndex < effects.length - 1}
            />
          )
        }

        return null
      })}
    </div>
  )

  const emptyState = effects.length === 0 && (
    <div className="px-2 py-3 text-xs text-muted-foreground text-center">
      {t('effects.section.emptyState')}
    </div>
  )

  if (visualItems.length === 0) return null

  if (isDock) {
    return (
      <section
        className="flex h-full min-h-0 flex-col overflow-hidden"
        data-testid="effects-section-dock"
      >
        <div className="flex h-8 shrink-0 items-center gap-2 border-b border-border/70 px-2">
          <Sparkles className="h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
          <h3 className="min-w-[4rem] truncate text-[11px] font-semibold text-muted-foreground">
            {t('effects.section.title')}
          </h3>
          {addEffectControls}
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden py-1">
          {effectList}
          {emptyState}
        </div>
      </section>
    )
  }

  return (
    <PropertySection title={t('effects.section.title')} icon={Sparkles} defaultOpen={true}>
      {/* Add Effect Picker + Toggle All */}
      {addEffectControls}

      {/* Active Effects List - wrapped to prevent space-y-3 from PropertySection */}
      {effectList}

      {/* Empty state */}
      {emptyState}
    </PropertySection>
  )
})
