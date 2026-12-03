import type { TextStyleInput } from './text-style'
import { resolveSpanStyles, resolveTextStyle } from './text-style'
import type { TextMeasurer } from './text-measurer'

export interface LaidOutRun {
  text: string
  color: string
  underline: boolean
  offsetX: number
  width: number
}

export interface LaidOutLine {
  text: string
  cssFont: string
  fontSize: number
  color: string
  letterSpacing: number
  underline: boolean
  width: number
  top: number
  baselineY: number
  startX: number
  lineHeightPx: number
  runs?: LaidOutRun[]
}

export interface TextBlockBackground {
  x: number
  y: number
  width: number
  height: number
  radius: number
}

export interface TextBlockLayout {
  lines: LaidOutLine[]
  totalHeight: number
  background?: TextBlockBackground
}

function breakWord(
  word: string,
  cssFont: string,
  letterSpacing: number,
  maxWidth: number,
  measurer: TextMeasurer,
): string[] {
  const segments: string[] = []
  let current = ''
  for (const char of word) {
    const test = current + char
    if (measurer.measure(test, cssFont, letterSpacing) > maxWidth && current) {
      segments.push(current)
      current = char
    } else {
      current = test
    }
  }
  if (current) segments.push(current)
  return segments
}

function wrapText(
  text: string,
  cssFont: string,
  letterSpacing: number,
  maxWidth: number,
  measurer: TextMeasurer,
): string[] {
  const lines: string[] = []
  for (const paragraph of text.split('\n')) {
    if (paragraph === '') {
      lines.push('')
      continue
    }
    let currentLine = ''
    for (const word of paragraph.split(' ')) {
      const testLine = currentLine ? `${currentLine} ${word}` : word
      if (measurer.measure(testLine, cssFont, letterSpacing) > maxWidth && currentLine) {
        lines.push(currentLine)
        currentLine = word
        if (measurer.measure(word, cssFont, letterSpacing) > maxWidth) {
          const broken = breakWord(word, cssFont, letterSpacing, maxWidth, measurer)
          for (let i = 0; i < broken.length - 1; i++) lines.push(broken[i] ?? '')
          currentLine = broken[broken.length - 1] ?? ''
        }
      } else {
        currentLine = testLine
      }
    }
    if (currentLine) lines.push(currentLine)
  }
  return lines.length > 0 ? lines : ['']
}

interface InlineWord {
  text: string
  charStyles: number[]
  leading: string
  leadingStyles: number[]
}

function tokenizeInlineSpans(spans: ReturnType<typeof resolveSpanStyles>): InlineWord[][] {
  const paragraphs: InlineWord[][] = [[]]
  let currentWord: InlineWord | null = null
  let pendingSpaces = ''
  let pendingSpaceStyles: number[] = []

  const startWord = (): InlineWord => {
    const word: InlineWord = {
      text: '',
      charStyles: [],
      leading: pendingSpaces,
      leadingStyles: pendingSpaceStyles,
    }
    pendingSpaces = ''
    pendingSpaceStyles = []
    return word
  }
  const flushWord = () => {
    if (currentWord) paragraphs[paragraphs.length - 1]!.push(currentWord)
    currentWord = null
  }
  const flushDanglingSpaces = () => {
    if (pendingSpaces.length > 0) paragraphs[paragraphs.length - 1]!.push(startWord())
  }

  for (let spanIndex = 0; spanIndex < spans.length; spanIndex++) {
    for (const char of spans[spanIndex]!.text) {
      if (char === '\n') {
        flushWord()
        flushDanglingSpaces()
        paragraphs.push([])
      } else if (char === ' ') {
        flushWord()
        pendingSpaces += char
        pendingSpaceStyles.push(spanIndex)
      } else {
        if (!currentWord) currentWord = startWord()
        currentWord.text += char
        currentWord.charStyles.push(spanIndex)
      }
    }
  }
  flushWord()
  flushDanglingSpaces()
  return paragraphs
}

function buildLineRuns(
  text: string,
  charStyles: number[],
  spans: ReturnType<typeof resolveSpanStyles>,
  measure: (text: string) => number,
): LaidOutRun[] {
  const runs: LaidOutRun[] = []
  let runStart = 0
  for (let i = 1; i <= text.length; i++) {
    if (i !== text.length && charStyles[i] === charStyles[runStart]) continue
    const span = spans[charStyles[runStart] ?? 0] ?? spans[0]!
    const prefixWidth = runStart === 0 ? 0 : measure(text.slice(0, runStart))
    runs.push({
      text: text.slice(runStart, i),
      color: span.color,
      underline: span.underline,
      offsetX: prefixWidth,
      width: measure(text.slice(0, i)) - prefixWidth,
    })
    runStart = i
  }
  return runs
}

function layoutInlineSpanLines(
  spans: ReturnType<typeof resolveSpanStyles>,
  lineHeightFactor: number,
  availableWidth: number,
  measurer: TextMeasurer,
): LaidOutLine[] {
  const base = spans[0]!
  const metrics = measurer.fontMetrics(base.cssFont)
  const lineHeightPx = base.fontSize * lineHeightFactor
  const halfLeading = (lineHeightPx - (metrics.ascent + metrics.descent)) / 2
  const baselineOffset = halfLeading + metrics.ascent

  const paragraphs = tokenizeInlineSpans(spans)

  const measure = (text: string) => measurer.measure(text, base.cssFont, base.letterSpacing)

  const lines: LaidOutLine[] = []
  const pushLine = (words: InlineWord[], isContinuation = false) => {
    let text = ''
    const charStyles: number[] = []
    for (const [wordIndex, word] of words.entries()) {
      if (wordIndex > 0 || !isContinuation) {
        text += word.leading
        charStyles.push(...word.leadingStyles)
      }
      text += word.text
      charStyles.push(...word.charStyles)
    }

    const runs = buildLineRuns(text, charStyles, spans, measure)

    lines.push({
      text,
      cssFont: base.cssFont,
      fontSize: base.fontSize,
      color: base.color,
      letterSpacing: base.letterSpacing,
      underline: false,
      width: measure(text),
      top: 0,
      baselineY: baselineOffset,
      startX: 0,
      lineHeightPx,
      runs,
    })
  }

  for (const words of paragraphs) {
    if (words.length === 0) {
      pushLine([])
      continue
    }
    let lineWords: InlineWord[] = []
    let lineText = ''
    let isContinuation = false
    for (const word of words) {
      const leading = lineWords.length > 0 || !isContinuation ? word.leading : ''
      const testText = lineText + leading + word.text
      if (measure(testText) > availableWidth && lineWords.length > 0) {
        pushLine(lineWords, isContinuation)
        isContinuation = true
        lineWords = [word]
        lineText = word.text
      } else {
        lineWords.push(word)
        lineText = testText
      }
    }
    if (lineWords.length > 0) pushLine(lineWords, isContinuation)
  }

  return lines
}

export function layoutTextBlock(
  item: TextStyleInput,
  boxWidth: number,
  boxHeight: number,
  measurer: TextMeasurer,
): TextBlockLayout {
  const style = resolveTextStyle(item)
  const spans = resolveSpanStyles(item)
  const padding = style.textPadding
  const availableWidth = Math.max(1, boxWidth - padding * 2)
  const availableHeight = boxHeight - padding * 2

  const inlineFlow =
    (item as { spanLayout?: 'stack' | 'inline' }).spanLayout === 'inline' && spans.length > 0

  const lines: LaidOutLine[] = inlineFlow
    ? layoutInlineSpanLines(spans, style.lineHeight, availableWidth, measurer)
    : []
  if (!inlineFlow) {
    for (const span of spans) {
      const metrics = measurer.fontMetrics(span.cssFont)
      const lineHeightPx = span.fontSize * style.lineHeight
      const halfLeading = (lineHeightPx - (metrics.ascent + metrics.descent)) / 2
      const baselineOffset = halfLeading + metrics.ascent
      for (const text of wrapText(
        span.text,
        span.cssFont,
        span.letterSpacing,
        availableWidth,
        measurer,
      )) {
        lines.push({
          text,
          cssFont: span.cssFont,
          fontSize: span.fontSize,
          color: span.color,
          letterSpacing: span.letterSpacing,
          underline: span.underline,
          width: measurer.measure(text, span.cssFont, span.letterSpacing),
          top: 0,
          baselineY: baselineOffset,
          startX: 0,
          lineHeightPx,
        })
      }
    }
  }

  const totalHeight = lines.reduce((sum, line) => sum + line.lineHeightPx, 0)
  const blockTop =
    style.verticalAlign === 'top'
      ? padding
      : style.verticalAlign === 'bottom'
        ? boxHeight - padding - totalHeight
        : padding + (availableHeight - totalHeight) / 2

  let cursorTop = blockTop
  for (const line of lines) {
    line.top = cursorTop
    line.baselineY = cursorTop + line.baselineY
    line.startX =
      style.textAlign === 'left'
        ? padding
        : style.textAlign === 'right'
          ? boxWidth - padding - line.width
          : (boxWidth - line.width) / 2
    cursorTop += line.lineHeightPx
  }

  let background: TextBlockBackground | undefined
  if (style.backgroundColor && lines.length > 0) {
    const maxLineWidth = Math.max(...lines.map((line) => line.width))
    const backgroundCenterX =
      style.textAlign === 'left'
        ? padding + maxLineWidth / 2
        : style.textAlign === 'right'
          ? boxWidth - padding - maxLineWidth / 2
          : boxWidth / 2
    const width = Math.min(boxWidth, maxLineWidth + padding * 2)
    const height = totalHeight + padding * 2
    background = {
      x: backgroundCenterX - width / 2,
      y: blockTop - padding,
      width,
      height,
      radius: Math.max(0, Math.min(style.backgroundRadius, width / 2, height / 2)),
    }
  }

  return { lines, totalHeight, background }
}

export function lineInkWidth(line: LaidOutLine): number {
  return Math.max(0, line.width - line.letterSpacing)
}
