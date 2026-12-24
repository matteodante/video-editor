import { useCallback, useMemo } from 'react'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TextItem, TextSpan, TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import { resolveAnimatedTextItem } from '@/features/editor/deps/keyframes'
import { FONT_CATALOG } from '@/shared/typography/fonts'
import { getTextItemSpans } from '@/shared/utils/text-item-spans'
import {
  EMPTY_TEXT_SHADOW,
  EMPTY_TEXT_STROKE,
  FONT_WEIGHT_OPTIONS,
  FONT_WEIGHT_VALUES,
  type FontWeightOption,
} from './text-section-constants'
import { areTextSpansEqual } from './text-section-utils'
import { getSharedTextValues, type TextSharedValues } from './text-section-shared-values'
import { useShownItems } from './use-shown-items'

export interface TextSectionSelection {
  textItems: TextItem[]
  itemIds: string[]
  sharedValues: TextSharedValues | null
  baseShadow: NonNullable<TextItem['textShadow']>
  baseStroke: NonNullable<TextItem['stroke']>
  sharedTextSpans: TextSpan[] | undefined
  activeEditorSpans: TextSpan[]
  firstTextItem: TextItem | undefined
  /** The titles as they are under the playhead. */
  shownItems: TextItem[]
  hasStructuredSpanEditor: boolean
  supportedFontWeightOptions: readonly FontWeightOption[]
}

export function useTextSectionSelection(
  items: TimelineItem[],
  canvas: CanvasSettings,
): TextSectionSelection {
  const textItems = useMemo(
    () => items.filter((item): item is TextItem => item.type === 'text'),
    [items],
  )

  const itemIds = useMemo(() => textItems.map((item) => item.id), [textItems])
  const resolveShown = useCallback(
    (item: TextItem, lanes: ItemKeyframes, frame: number) =>
      resolveAnimatedTextItem(item, lanes, frame, canvas),
    [canvas],
  )
  const shownItems = useShownItems(textItems, itemIds, resolveShown)
  const baseShadow = useMemo(
    () => ({ ...EMPTY_TEXT_SHADOW, ...(textItems[0]?.textShadow ?? {}) }),
    [textItems],
  )
  const baseStroke = useMemo(
    () => ({ ...EMPTY_TEXT_STROKE, ...(textItems[0]?.stroke ?? {}) }),
    [textItems],
  )
  const sharedTextSpans = useMemo(() => {
    if (textItems.length === 0) return undefined
    const first = getTextItemSpans(textItems[0]!)
    return textItems.every((item) => areTextSpansEqual(getTextItemSpans(item), first))
      ? first
      : undefined
  }, [textItems])
  const activeEditorSpans = useMemo(
    () => sharedTextSpans ?? (textItems[0] ? getTextItemSpans(textItems[0]) : []),
    [sharedTextSpans, textItems],
  )
  const firstTextItem = textItems[0]
  const hasStructuredSpanEditor = Boolean(firstTextItem?.textSpans?.length)

  const sharedValues = useMemo(() => getSharedTextValues(shownItems), [shownItems])

  const supportedFontWeightOptions = useMemo(() => {
    const selectedFontFamily = sharedValues?.fontFamily
    if (!selectedFontFamily) {
      return FONT_WEIGHT_OPTIONS
    }

    const selectedFont = FONT_CATALOG.find(
      (font) => font.family === selectedFontFamily || font.value === selectedFontFamily,
    )
    if (!selectedFont) {
      return FONT_WEIGHT_OPTIONS
    }

    const options = FONT_WEIGHT_OPTIONS.filter((weight) =>
      selectedFont.weights.includes(FONT_WEIGHT_VALUES[weight.value]),
    )

    return options.length > 0 ? options : FONT_WEIGHT_OPTIONS
  }, [sharedValues?.fontFamily])

  return {
    textItems,
    itemIds,
    sharedValues,
    baseShadow,
    baseStroke,
    sharedTextSpans,
    activeEditorSpans,
    firstTextItem,
    shownItems,
    hasStructuredSpanEditor,
    supportedFontWeightOptions,
  }
}
