import type { TFunction } from 'i18next'
import type { ItemKeyframes } from '@/types/keyframe'
import type { TextItem, TextSpan } from '@/types/timeline'
import {
  buildTextItemLabelFromText,
  getTextItemSpans,
} from '@/shared/utils/text-item-spans'
import type { TextLayoutMode } from '@/shared/utils/text-layout-drafts'
import { isTitleSize } from './text-lines'

export function normalizeTextShadow(
  shadow: NonNullable<TextItem['textShadow']>,
): TextItem['textShadow'] {
  if (shadow.offsetX === 0 && shadow.offsetY === 0 && shadow.blur === 0) {
    return undefined
  }

  return shadow
}

export function normalizeTextStroke(stroke: NonNullable<TextItem['stroke']>): TextItem['stroke'] {
  if (stroke.width <= 0) {
    return undefined
  }

  return stroke
}

export function areTextSpansEqual(left: TextSpan[], right: TextSpan[]): boolean {
  return JSON.stringify(left) === JSON.stringify(right)
}

export function cloneTextSpans(spans: TextSpan[]): TextSpan[] {
  return spans.map((span) => ({ ...span }))
}

export function getLayoutDraftKey(
  layout: Exclude<TextLayoutMode, 'single'>,
): 'twoSpans' | 'threeSpans' {
  return layout === 'two' ? 'twoSpans' : 'threeSpans'
}

/**
 * What one edit of the line at `index` changes in a title: its text and its other styles stay its
 * own. Null when the title has no such line or already looks like that.
 */
export function editTextLine(
  item: TextItem,
  index: number,
  patch: Partial<TextSpan>,
  itemKeyframes?: ItemKeyframes,
): Pick<Partial<TextItem>, 'text' | 'textSpans' | 'label' | 'fontSize'> | null {
  const lines = getTextItemSpans(item)
  const line = lines[index]
  if (!line) return null
  const { fontSize, ...rest } = patch
  const titleSize = isTitleSize(item, itemKeyframes) ? fontSize : undefined
  const shown = titleSize === undefined ? line : { ...line, fontSize: line.fontSize ?? item.fontSize }
  const isSame = Object.entries(patch).every(([key, value]) => shown[key as keyof TextSpan] === value)
  if (isSame) return null
  lines[index] =
    titleSize === undefined ? { ...line, ...patch } : { ...line, ...rest, fontSize: undefined }
  const text = lines.map((entry) => entry.text).join(item.spanLayout === 'inline' ? '' : '\n')
  return {
    text,
    textSpans: lines,
    ...(patch.text === undefined ? {} : { label: buildTextItemLabelFromText(text) }),
    ...(titleSize === undefined ? {} : { fontSize: titleSize }),
  }
}

/** A style preset with the words of the title in place of its sample text, line by line. */
export function fillPresetWithOwnText(item: TextItem, preset: Partial<TextItem>): Partial<TextItem> {
  const own = getTextItemSpans(item).map((line) => line.text)
  const lines = preset.textSpans
  if (!lines?.length) {
    const text = own.join('\n')
    return { ...preset, text, label: buildTextItemLabelFromText(text) }
  }
  // One line of text is the headline, which a preset of three lines has in the middle.
  const first = own.length === 1 && lines.length >= 3 ? 1 : 0
  const textSpans = lines.map((line, i) => ({ ...line, text: own[i - first] ?? line.text }))
  textSpans.push(...own.slice(lines.length).map((text) => ({ ...lines.at(-1), text })))
  const text = textSpans.map((line) => line.text).join('\n')
  return { ...preset, text, textSpans, label: buildTextItemLabelFromText(text) }
}

/** One line of the selected titles as the inspector shows it; undefined where they differ. */
export function getSharedTextLine(items: readonly TextItem[], index: number) {
  const lines = items.flatMap((item) => {
    const line = getTextItemSpans(item)[index]
    return line
      ? [{ text: line.text, ...getSpanEditorTypography(line, item), ...getSpanEditorEmphasis(line, item) }]
      : []
  })
  const shared = <T,>(read: (line: (typeof lines)[number]) => T): T | undefined => {
    const values = new Set(lines.map(read))
    return values.size === 1 ? [...values][0] : undefined
  }
  return {
    text: shared((line) => line.text),
    fontFamily: shared((line) => line.fontFamily),
    fontSize: shared((line) => line.fontSize),
    fontWeight: shared((line) => line.fontWeight),
    letterSpacing: shared((line) => line.letterSpacing),
    color: shared((line) => line.color),
    isItalic: shared((line) => line.isItalic),
    isUnderline: shared((line) => line.isUnderline),
  }
}

interface SpanEditorTypography {
  fontFamily: string | undefined
  fontSize: number
  fontWeight: NonNullable<TextSpan['fontWeight']>
  letterSpacing: number
}

function getSpanEditorTypography(
  span: TextSpan,
  fallbackItem: TextItem,
): SpanEditorTypography {
  return {
    fontFamily: span.fontFamily ?? fallbackItem.fontFamily,
    fontSize: span.fontSize ?? fallbackItem.fontSize ?? 60,
    fontWeight: span.fontWeight ?? fallbackItem.fontWeight ?? 'normal',
    letterSpacing: span.letterSpacing ?? fallbackItem.letterSpacing ?? 0,
  }
}

interface SpanEditorEmphasis {
  color: string
  isItalic: boolean
  isUnderline: boolean
}

function getSpanEditorEmphasis(span: TextSpan, fallbackItem: TextItem): SpanEditorEmphasis {
  return {
    color: span.color ?? fallbackItem.color ?? '#ffffff',
    isItalic: (span.fontStyle ?? fallbackItem.fontStyle ?? 'normal') === 'italic',
    isUnderline: span.underline ?? fallbackItem.underline ?? false,
  }
}

interface SpanTemplate {
  fallbackText: string
  usesPrimaryText: boolean
  style?: {
    sizeFactor: number
    minSize: number
    fontWeight: NonNullable<TextSpan['fontWeight']>
    color: string
    letterSpacing: number
  }
}

const SPAN_TEMPLATES: Record<2 | 3, readonly SpanTemplate[]> = {
  2: [
    { fallbackText: 'Headline', usesPrimaryText: true },
    {
      fallbackText: 'Subtitle',
      usesPrimaryText: false,
      style: {
        sizeFactor: 0.48,
        minSize: 24,
        fontWeight: 'medium',
        color: '#cbd5e1',
        letterSpacing: 1,
      },
    },
  ],
  3: [
    {
      fallbackText: 'Tag',
      usesPrimaryText: false,
      style: {
        sizeFactor: 0.3,
        minSize: 18,
        fontWeight: 'semibold',
        color: '#cbd5e1',
        letterSpacing: 2,
      },
    },
    { fallbackText: 'Headline', usesPrimaryText: true },
    {
      fallbackText: 'Subtitle',
      usesPrimaryText: false,
      style: {
        sizeFactor: 0.42,
        minSize: 22,
        fontWeight: 'medium',
        color: '#cbd5e1',
        letterSpacing: 1,
      },
    },
  ],
}

function defaultSpan(template: SpanTemplate, baseSize: number): TextSpan {
  const style = template.style
  if (!style) return { text: template.fallbackText }

  return {
    text: template.fallbackText,
    fontSize: Math.max(style.minSize, Math.round(baseSize * style.sizeFactor)),
    fontWeight: style.fontWeight,
    color: style.color,
    letterSpacing: style.letterSpacing,
  }
}

/** The lines of a title laid out in two, or in three and more. A single line is the headline. */
export function buildSpanLayout(lines: readonly TextSpan[], item: TextItem, count: 2 | 3): TextSpan[] {
  const headline = lines.length === 1 ? lines[0] : undefined
  const laidOut = SPAN_TEMPLATES[count].map((template, index) => ({
    ...defaultSpan(template, item.fontSize ?? 60),
    ...(headline ? template.usesPrimaryText && headline : lines[index]),
  }))
  return count === 3 ? [...laidOut, ...cloneTextSpans(lines.slice(3))] : laidOut
}

export interface SpanEditorConfig {
  label: string
  placeholder: string
  rows: number
  allowItalic: boolean
}

export function getSpanEditorConfigs(
  spanCount: number,
  t: TFunction,
  isInline = false,
): SpanEditorConfig[] {
  if (isInline && spanCount >= 2) {
    return Array.from({ length: spanCount }, (_, index) => ({
      label: t('editor.textLines.partLabel', { count: index + 1 }),
      placeholder: t('editor.textLines.partPlaceholder', { count: index + 1 }),
      rows: 2,
      allowItalic: true,
    }))
  }
  if (spanCount > 3) {
    return Array.from({ length: spanCount }, (_, index) => ({
      label: t('editor.textSection.span', { count: index + 1 }),
      placeholder: t('editor.textSection.spanText', { count: index + 1 }),
      rows: 2,
      allowItalic: true,
    }))
  }

  if (spanCount === 3) {
    return [
      {
        label: t('editor.textSection.eyebrow'),
        placeholder: t('editor.textSection.eyebrowText'),
        rows: 1,
        allowItalic: false,
      },
      {
        label: t('editor.textSection.title'),
        placeholder: t('editor.textSection.titleText'),
        rows: 2,
        allowItalic: true,
      },
      {
        label: t('editor.textSection.subtitle'),
        placeholder: t('editor.textSection.subtitleText'),
        rows: 2,
        allowItalic: true,
      },
    ]
  }

  if (spanCount === 2) {
    return [
      {
        label: t('editor.textSection.title'),
        placeholder: t('editor.textSection.titleText'),
        rows: 2,
        allowItalic: true,
      },
      {
        label: t('editor.textSection.subtitle'),
        placeholder: t('editor.textSection.subtitleText'),
        rows: 2,
        allowItalic: true,
      },
    ]
  }

  return [
    {
      label: t('editor.textSection.text'),
      placeholder: t('editor.textSection.enterText'),
      rows: 3,
      allowItalic: true,
    },
  ]
}
