import { useCallback } from 'react'
import type { CanvasSettings } from '@/types/transform'
import type { TextItem, TextSpan } from '@/types/timeline'
import type { ItemPropertiesPreview } from '@/features/editor/deps/preview'
import type { AnimatableProperty } from '@/types/keyframe'
import {
  storeTypedValue,
  updateItems,
  useKeyframesStore,
} from '@/features/editor/deps/timeline-store'
import {
  applyTextStylePresetToItem,
  buildTextStylePresetTemplate,
  type TextStylePresetId,
} from './text-style-presets'
import { isTitleSize } from './text-lines'
import { EMPTY_TEXT_SHADOW, EMPTY_TEXT_STROKE, TEXT_EFFECT_PRESETS } from './text-section-constants'
import type { TextSharedValues } from './text-section-shared-values'
import {
  buildSpanLayout,
  cloneTextSpans,
  editTextLine,
  getSharedTextLine,
  fillPresetWithOwnText,
  getLayoutDraftKey,
  normalizeTextShadow,
  normalizeTextStroke,
} from './text-section-utils'
import { getTextItemSpans } from '@/shared/utils/text-item-spans'
import {
  buildTextSingleLayoutDraft,
  cloneTextLayoutDrafts,
  getTextItemLayoutMode,
} from '@/shared/utils/text-layout-drafts'

export interface TextSectionHandlerParams {
  textItems: TextItem[]
  itemIds: string[]
  sharedValues: TextSharedValues | null
  supportedFontWeightOptions: readonly { readonly value: TextItem['fontWeight'] }[]
  canvas: CanvasSettings
  setPropertiesPreviewNew: (previews: Record<string, ItemPropertiesPreview>) => void
  clearPreview: () => void
}

export function useTextSectionHandlers({
  textItems,
  itemIds,
  sharedValues,
  supportedFontWeightOptions,
  canvas,
  setPropertiesPreviewNew,
  clearPreview,
}: TextSectionHandlerParams) {
  const updateTextItems = useCallback(
    (updates: Partial<TextItem>) => {
      updateItems(textItems.map(({ id }) => ({ id, updates })))
    },
    [textItems],
  )

  const setTextPropertiesPreview = useCallback(
    (properties: ItemPropertiesPreview) => {
      const previews: Record<string, ItemPropertiesPreview> = {}
      itemIds.forEach((id) => {
        previews[id] = properties
      })
      setPropertiesPreviewNew(previews)
    },
    [itemIds, setPropertiesPreviewNew],
  )

  const finalizePreviewChange = useCallback(() => {
    queueMicrotask(() => clearPreview())
  }, [clearPreview])

  const storeNumber = useCallback(
    (property: AnimatableProperty, value: number, updates: Partial<TextItem>) => {
      storeTypedValue(itemIds, property, value, (ids) =>
        updateItems(ids.map((id) => ({ id, updates }))),
      )
      finalizePreviewChange()
    },
    [finalizePreviewChange, itemIds],
  )

  // Every selected title keeps its own lines: an edit changes one field of the line at `index` in each.
  const previewLine = useCallback(
    (index: number, patch: Partial<TextSpan>) => {
      const { keyframesByItemId } = useKeyframesStore.getState()
      const previews: Record<string, ItemPropertiesPreview> = {}
      for (const item of textItems) {
        const changed = editTextLine(item, index, patch, keyframesByItemId[item.id])
        if (changed) previews[item.id] = changed
      }
      setPropertiesPreviewNew(previews)
    },
    [setPropertiesPreviewNew, textItems],
  )

  const storeLine = useCallback(
    (index: number, patch: Partial<TextSpan>) => {
      const store = (ids: readonly string[]) => {
        const { keyframesByItemId } = useKeyframesStore.getState()
        const entries = textItems.flatMap((item) => {
          if (!ids.includes(item.id)) return []
          const updates = editTextLine(item, index, patch, keyframesByItemId[item.id])
          return updates ? [{ id: item.id, updates }] : []
        })
        if (entries.length > 0) updateItems(entries)
      }
      // Only the first line can be as large as the title, which is what keys animate.
      if (patch.fontSize === undefined || index !== 0) store(itemIds)
      else {
        storeTypedValue(
          itemIds,
          'fontSize',
          patch.fontSize,
          store,
          (item, lanes) => item.type === 'text' && isTitleSize(item, lanes),
        )
      }
      finalizePreviewChange()
    },
    [finalizePreviewChange, itemIds, textItems],
  )

  const handleTextChange = useCallback(
    (text: string) => {
      // Left empty where the titles differ: each keeps its text.
      if (text !== (sharedValues?.text ?? '')) {
        updateTextItems({ text, textSpans: undefined })
      }
      finalizePreviewChange()
    },
    [finalizePreviewChange, sharedValues?.text, updateTextItems],
  )
  const handleTextLiveChange = useCallback(
    (text: string) => setTextPropertiesPreview({ text, textSpans: undefined }),
    [setTextPropertiesPreview],
  )

  const handleApplySpanLayout = useCallback(
    (layout: 'single' | 'two' | 'three') => {
      const entries = textItems.flatMap((item) => {
        const currentLayout = getTextItemLayoutMode(item)
        if (layout !== 'single' && layout === currentLayout) return []
        const nextDrafts = cloneTextLayoutDrafts(item.textLayoutDrafts) ?? {}

        if (currentLayout === 'single') {
          nextDrafts.single = buildTextSingleLayoutDraft(item)
        } else {
          nextDrafts[getLayoutDraftKey(currentLayout)] = cloneTextSpans(item.textSpans ?? [])
        }

        if (layout === 'single') {
          const singleDraft = nextDrafts.single ?? buildTextSingleLayoutDraft(item)
          const updates: Partial<TextItem> = {
            text: singleDraft.text,
            textSpans: undefined,
            fontSize: singleDraft.fontSize,
            fontFamily: singleDraft.fontFamily,
            fontWeight: singleDraft.fontWeight,
            fontStyle: singleDraft.fontStyle,
            underline: singleDraft.underline,
            color: singleDraft.color ?? item.color,
            letterSpacing: singleDraft.letterSpacing,
            textLayoutDrafts: nextDrafts,
          }
          return [{ id: item.id, updates }]
        }

        const draftKey = getLayoutDraftKey(layout)
        const nextSpans = buildSpanLayout(
          nextDrafts[draftKey] ?? getTextItemSpans(item),
          item,
          layout === 'two' ? 2 : 3,
        )
        const text = nextSpans.map((span) => span.text).join(item.spanLayout === 'inline' ? '' : '\n')
        const updates: Partial<TextItem> = {
          text,
          textSpans: nextSpans,
          textLayoutDrafts: nextDrafts,
        }
        return [{ id: item.id, updates }]
      })
      if (entries.length > 0) updateItems(entries)
    },
    [textItems],
  )

  const handleLineItalicToggle = useCallback(
    (index: number) => {
      const { isItalic } = getSharedTextLine(textItems, index)
      storeLine(index, { fontStyle: isItalic ? 'normal' : 'italic' })
    },
    [storeLine, textItems],
  )

  const handleLineUnderlineToggle = useCallback(
    (index: number) => {
      storeLine(index, { underline: !getSharedTextLine(textItems, index).isUnderline })
    },
    [storeLine, textItems],
  )

  const handleFontSizeLiveChange = useCallback(
    (value: number) => {
      setTextPropertiesPreview({ fontSize: value })
    },
    [setTextPropertiesPreview],
  )

  const handleFontSizeChange = useCallback(
    (value: number) => storeNumber('fontSize', value, { fontSize: value }),
    [storeNumber],
  )

  const handleFontFamilyChange = useCallback(
    (value: string) => {
      updateTextItems({ fontFamily: value })
    },
    [updateTextItems],
  )

  const handleFontWeightChange = useCallback(
    (value: string) => {
      if (!supportedFontWeightOptions.some((weight) => weight.value === value)) {
        return
      }
      updateTextItems({ fontWeight: value as TextItem['fontWeight'] })
    },
    [supportedFontWeightOptions, updateTextItems],
  )

  const handleBoldToggle = useCallback(() => {
    if (!supportedFontWeightOptions.some((weight) => weight.value === 'bold')) {
      return
    }
    const nextWeight: TextItem['fontWeight'] =
      sharedValues?.fontWeight === 'bold' ? 'normal' : 'bold'
    updateTextItems({ fontWeight: nextWeight })
  }, [sharedValues?.fontWeight, supportedFontWeightOptions, updateTextItems])

  const handleItalicToggle = useCallback(() => {
    const nextStyle: TextItem['fontStyle'] =
      sharedValues?.fontStyle === 'italic' ? 'normal' : 'italic'
    updateTextItems({ fontStyle: nextStyle })
  }, [sharedValues?.fontStyle, updateTextItems])

  const handleUnderlineToggle = useCallback(() => {
    updateTextItems({ underline: !(sharedValues?.underline ?? false) })
  }, [sharedValues?.underline, updateTextItems])

  const handleColorLiveChange = useCallback(
    (value: string) => {
      setTextPropertiesPreview({ color: value })
    },
    [setTextPropertiesPreview],
  )

  const handleColorChange = useCallback(
    (value: string) => {
      updateTextItems({ color: value })
      finalizePreviewChange()
    },
    [finalizePreviewChange, updateTextItems],
  )

  const handleBackgroundColorLiveChange = useCallback(
    (value: string) => {
      setTextPropertiesPreview({ backgroundColor: value })
    },
    [setTextPropertiesPreview],
  )

  const handleBackgroundColorChange = useCallback(
    (value: string) => {
      updateTextItems({ backgroundColor: value })
      finalizePreviewChange()
    },
    [finalizePreviewChange, updateTextItems],
  )

  const handleBackgroundColorClear = useCallback(() => {
    updateTextItems({ backgroundColor: undefined })
    finalizePreviewChange()
  }, [finalizePreviewChange, updateTextItems])

  const handleBackgroundRadiusLiveChange = useCallback(
    (value: number) => {
      setTextPropertiesPreview({ backgroundRadius: value })
    },
    [setTextPropertiesPreview],
  )

  const handleBackgroundRadiusChange = useCallback(
    (value: number) => storeNumber('backgroundRadius', value, { backgroundRadius: value }),
    [storeNumber],
  )

  const handleTextAlignChange = useCallback(
    (value: string) => {
      updateTextItems({ textAlign: value as TextItem['textAlign'] })
    },
    [updateTextItems],
  )

  const handleVerticalAlignChange = useCallback(
    (value: string) => {
      updateTextItems({ verticalAlign: value as TextItem['verticalAlign'] })
    },
    [updateTextItems],
  )

  const handleLetterSpacingLiveChange = useCallback(
    (value: number) => {
      setTextPropertiesPreview({ letterSpacing: value })
    },
    [setTextPropertiesPreview],
  )

  const handleLetterSpacingChange = useCallback(
    (value: number) => {
      updateTextItems({ letterSpacing: value })
      finalizePreviewChange()
    },
    [finalizePreviewChange, updateTextItems],
  )

  const handleLineHeightLiveChange = useCallback(
    (value: number) => {
      setTextPropertiesPreview({ lineHeight: value })
    },
    [setTextPropertiesPreview],
  )

  const handleLineHeightChange = useCallback(
    (value: number) => storeNumber('lineHeight', value, { lineHeight: value }),
    [storeNumber],
  )

  const handleTextPaddingLiveChange = useCallback(
    (value: number) => {
      setTextPropertiesPreview({ textPadding: value })
    },
    [setTextPropertiesPreview],
  )

  const handleTextPaddingChange = useCallback(
    (value: number) => storeNumber('textPadding', value, { textPadding: value }),
    [storeNumber],
  )

  // Preview and commit merge only the edited field into each title's own style.
  const changeEffect = useCallback(
    (
      patch: (item: TextItem) => Pick<TextItem, 'textShadow' | 'stroke'>,
      action: 'preview' | 'commit' | { property: AnimatableProperty; value: number },
    ) => {
      if (action === 'preview') {
        setPropertiesPreviewNew(Object.fromEntries(textItems.map((item) => [item.id, patch(item)])))
        return
      }
      const store = (ids: readonly string[]) => {
        const targets = new Set(ids)
        updateItems(textItems.filter((item) => targets.has(item.id)).map((item) => ({
          id: item.id,
          updates: patch(item),
        })))
      }
      if (action === 'commit') store(itemIds)
      else storeTypedValue(itemIds, action.property, action.value, store)
      finalizePreviewChange()
    },
    [finalizePreviewChange, itemIds, setPropertiesPreviewNew, textItems],
  )

  const handleShadowColorLiveChange = useCallback(
    (value: string) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, color: value }) }),
      'preview',
    ),
    [changeEffect],
  )

  const handleShadowColorChange = useCallback(
    (value: string) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, color: value }) }),
      'commit',
    ),
    [changeEffect],
  )

  const handleShadowOffsetXLiveChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, offsetX: value }) }),
      'preview',
    ),
    [changeEffect],
  )

  const handleShadowOffsetXChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, offsetX: value }) }),
      { property: 'textShadowOffsetX', value },
    ),
    [changeEffect],
  )

  const handleShadowOffsetYLiveChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, offsetY: value }) }),
      'preview',
    ),
    [changeEffect],
  )

  const handleShadowOffsetYChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, offsetY: value }) }),
      { property: 'textShadowOffsetY', value },
    ),
    [changeEffect],
  )

  const handleShadowBlurLiveChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, blur: value }) }),
      'preview',
    ),
    [changeEffect],
  )

  const handleShadowBlurChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ textShadow: normalizeTextShadow({ ...EMPTY_TEXT_SHADOW, ...item.textShadow, blur: value }) }),
      { property: 'textShadowBlur', value },
    ),
    [changeEffect],
  )

  const handleStrokeWidthLiveChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ stroke: normalizeTextStroke({ ...EMPTY_TEXT_STROKE, ...item.stroke, width: value }) }),
      'preview',
    ),
    [changeEffect],
  )

  const handleStrokeWidthChange = useCallback(
    (value: number) => changeEffect(
      (item) => ({ stroke: normalizeTextStroke({ ...EMPTY_TEXT_STROKE, ...item.stroke, width: value }) }),
      { property: 'strokeWidth', value },
    ),
    [changeEffect],
  )

  const handleStrokeColorLiveChange = useCallback(
    (value: string) => changeEffect(
      (item) => ({ stroke: normalizeTextStroke({ ...EMPTY_TEXT_STROKE, ...item.stroke, color: value }) }),
      'preview',
    ),
    [changeEffect],
  )

  const handleStrokeColorChange = useCallback(
    (value: string) => changeEffect(
      (item) => ({ stroke: normalizeTextStroke({ ...EMPTY_TEXT_STROKE, ...item.stroke, color: value }) }),
      'commit',
    ),
    [changeEffect],
  )

  const handleApplyTextEffectPreset = useCallback(
    (presetId: (typeof TEXT_EFFECT_PRESETS)[number]['id']) => {
      const preset = TEXT_EFFECT_PRESETS.find((entry) => entry.id === presetId)
      if (!preset) {
        return
      }

      const effectColor = sharedValues?.color ?? textItems[0]?.color ?? '#ffffff'
      updateTextItems(preset.getUpdates(effectColor))
      finalizePreviewChange()
    },
    [finalizePreviewChange, sharedValues?.color, textItems, updateTextItems],
  )

  const handleApplyTextStylePreset = useCallback(
    (presetId: TextStylePresetId) => {
      updateItems(
        textItems.map((item) => ({
          id: item.id,
          updates: fillPresetWithOwnText(item, buildTextStylePresetTemplate(presetId, canvas, 1)),
        })),
      )
      finalizePreviewChange()
    },
    [canvas, finalizePreviewChange, textItems],
  )

  const handleTextStyleScaleChange = useCallback(
    (value: number) => {
      const styled = textItems.filter((item) => item.textStylePresetId)
      const styledIds = styled.map((item) => item.id)
      storeTypedValue(styledIds, 'textStyleScale', value, (ids) =>
        updateItems(
          styled.flatMap((item) =>
            item.textStylePresetId && ids.includes(item.id)
              ? [{ id: item.id, updates: applyTextStylePresetToItem(item, item.textStylePresetId, canvas, value) }]
              : [],
          ),
        ),
      )
      finalizePreviewChange()
    },
    [canvas, finalizePreviewChange, textItems],
  )

  return {
    updateTextItems,
    setTextPropertiesPreview,
    finalizePreviewChange,
    handleTextChange,
    handleTextLiveChange,
    handleApplySpanLayout,
    previewLine,
    storeLine,
    handleLineItalicToggle,
    handleLineUnderlineToggle,
    handleFontSizeLiveChange,
    handleFontSizeChange,
    handleFontFamilyChange,
    handleFontWeightChange,
    handleBoldToggle,
    handleItalicToggle,
    handleUnderlineToggle,
    handleColorLiveChange,
    handleColorChange,
    handleBackgroundColorLiveChange,
    handleBackgroundColorChange,
    handleBackgroundColorClear,
    handleBackgroundRadiusLiveChange,
    handleBackgroundRadiusChange,
    handleTextAlignChange,
    handleVerticalAlignChange,
    handleLetterSpacingLiveChange,
    handleLetterSpacingChange,
    handleLineHeightLiveChange,
    handleLineHeightChange,
    handleTextPaddingLiveChange,
    handleTextPaddingChange,
    handleShadowColorLiveChange,
    handleShadowColorChange,
    handleShadowOffsetXLiveChange,
    handleShadowOffsetXChange,
    handleShadowOffsetYLiveChange,
    handleShadowOffsetYChange,
    handleShadowBlurLiveChange,
    handleShadowBlurChange,
    handleStrokeWidthLiveChange,
    handleStrokeWidthChange,
    handleStrokeColorLiveChange,
    handleStrokeColorChange,
    handleApplyTextEffectPreset,
    handleApplyTextStylePreset,
    handleTextStyleScaleChange,
  }
}
