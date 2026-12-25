import type { ItemKeyframes } from '@/types/keyframe'
import type { TextItem, TextSpan } from '@/types/timeline'
import { useItemsStore, updateItems } from '@/features/editor/deps/timeline-store'
import {
  buildTextItemLabelFromText,
  getTextItemPlainText,
  getTextItemSpans,
} from '@/shared/utils/text-item-spans'
import { isPropertyDriven } from './driven-property'

type LineUpdates = Pick<Partial<TextItem>, 'text' | 'textSpans' | 'label' | 'spanLayout'>

function joinSpansText(lines: readonly TextSpan[], spanLayout?: TextItem['spanLayout']): string {
  return lines.map((line) => line.text).join(spanLayout === 'inline' ? '' : '\n')
}

function withLines(
  item: TextItem,
  lines: TextSpan[],
  spanLayout: TextItem['spanLayout'] = item.spanLayout,
): LineUpdates {
  const text = joinSpansText(lines, spanLayout)
  const label = buildTextItemLabelFromText(text)
  const keepsName = label === buildTextItemLabelFromText(getTextItemPlainText(item))
  return {
    text,
    textSpans: lines,
    ...(spanLayout !== item.spanLayout ? { spanLayout } : {}),
    ...(keepsName ? {} : { label }),
  }
}

/** Switches how structured spans flow: stacked lines or inline on one line. */
export function setTextSpanLayout(
  item: TextItem,
  spanLayout: 'stack' | 'inline',
): LineUpdates | null {
  const current = item.spanLayout ?? 'stack'
  if (current === spanLayout) return null
  const lines = getTextItemSpans(item)
  if (lines.length < 2) return null
  return withLines(item, lines, spanLayout)
}

/** A new last line that looks like the one above it. */
export function addTextLine(item: TextItem, text: string): LineUpdates {
  const lines = getTextItemSpans(item)
  return withLines(item, [...lines, { ...lines.at(-1), text }])
}

/** Null when the title has no such line, or no other line. */
export function removeTextLine(item: TextItem, index: number): LineUpdates | null {
  const lines = getTextItemSpans(item)
  return lines.length > 1 && lines[index] ? withLines(item, lines.toSpliced(index, 1)) : null
}

/** The line at `from` goes to `to` with its style. Null when one of the two places is missing. */
export function moveTextLine(item: TextItem, from: number, to: number): LineUpdates | null {
  const lines = getTextItemSpans(item)
  const line = lines[from]
  if (!line || !lines[to] || from === to) return null
  return withLines(item, lines.toSpliced(from, 1).toSpliced(to, 0, line))
}

/**
 * Changes the lines of every selected title in one undo step. It reads the titles again: leaving
 * a text field to press a button stores the typed text first.
 */
export function changeTextLines(
  itemIds: readonly string[],
  change: (item: TextItem) => LineUpdates | null,
): void {
  const { itemById } = useItemsStore.getState()
  const entries = itemIds.flatMap((id) => {
    const item = itemById[id]
    const updates = item?.type === 'text' ? change(item) : null
    return updates ? [{ id, updates }] : []
  })
  if (entries.length > 0) updateItems(entries)
}

/**
 * Whether the size of the only line of a title is the size of the title, which keyframes can
 * animate. Not when the line has a size of its own that hides that animation.
 */
export function isTitleSize(item: TextItem, itemKeyframes: ItemKeyframes | null | undefined): boolean {
  const lines = getTextItemSpans(item)
  if (lines.length !== 1) return false
  return lines[0]?.fontSize === undefined || !isPropertyDriven(itemKeyframes, 'fontSize')
}

/**
 * How a line stands to a title whose size is animated: it follows the animation, or its own size
 * hides it. Null when no selected title animates its size, and for the only line of a title, whose
 * size is the size of the title.
 */
export function getLineSizeState(
  items: readonly TextItem[],
  index: number,
  keyframesByItemId: ReadonlyMap<string, ItemKeyframes | null>,
): 'follows' | 'fixed' | null {
  const states = items.flatMap((item) => {
    const lines = getTextItemSpans(item)
    if (!lines[index] || !isPropertyDriven(keyframesByItemId.get(item.id), 'fontSize')) return []
    if (lines[index].fontSize !== undefined) return ['fixed' as const]
    return lines.length > 1 ? ['follows' as const] : []
  })
  return states.includes('fixed') ? 'fixed' : (states[0] ?? null)
}
